//! The in-session find bar (⌘F, `FindBar.tsx`): its query, the match-number field, the toggles (case, whole word,
//! regex, tool calls), and what drives the search over the open transcript. Typing searches once the typing pauses;
//! Enter or ⌘G before then searches at once instead of stepping; a query and toggles no different from the last search's
//! keep the active match. Each step scrolls the active match to the middle of the transcript (and of the box it sits
//! in). A global-find hit opens the bar on the query's free text, at the hit's turn. The toggles live with the window,
//! not across sessions or launches.

use std::time::Duration;

use ccm_domain::SessionId;
use ccm_domain::appearance::{Height, SCROLL_PX};
use ccm_domain::find::matcher::{FindOpts, Matcher, seed_query};
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::State;
use super::sidebar::Tab;
use super::transcript::{FoldKey, FoundLine, Part, Query, SCROLL, Search, open_diffs};
use crate::tokens::size;
use crate::tokens::transcript::{delay, diff_h, middle, scroll_box};
use crate::transcript::cards::Field as CardField;
use crate::transcript::find::Field;

/// A toggle on the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Case,
    Word,
    Regex,
    Tools,
}

#[derive(Default)]
pub struct FindBar {
    open: bool,
    pub query: TextEdit,
    /// The match-number field's draft while it has focus.
    pub index: TextEdit,
    pub opts: FindOpts,
    pub tools: bool,
    /// The compiled query, or why it does not compile, and what it was compiled from.
    matcher: Option<Result<Matcher, String>>,
    compiled: Option<(String, FindOpts, bool)>,
    rev: u64,
    /// A global-find hit to open the bar at once its session's transcript draws.
    handoff: Option<Handoff>,
    /// The hit's message, which the next search starts at.
    start: Option<String>,
    /// Typed since the last search: the search waits for this deadline, which the next poll sets.
    typed: Option<Option<f64>>,
    /// The active match moved: the next poll scrolls to it.
    scroll: bool,
    /// The active match's key and where it centres in its box that scrolls, for the poll after the box's row mounts.
    in_box: Option<(String, f32)>,
    /// The key of what had keyboard focus as the bar opened, which closing the bar hands focus back to.
    before: Option<String>,
}

impl FindBar {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Why the query does not compile, in regex mode.
    pub fn error(&self) -> Option<&str> {
        match &self.matcher {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    pub fn is_on(&self, t: Toggle) -> bool {
        match t {
            Toggle::Case => self.opts.case_sensitive,
            Toggle::Word => self.opts.whole_word,
            Toggle::Regex => self.opts.regex,
            Toggle::Tools => self.tools,
        }
    }

    /// What the transcript searches while the bar is open.
    pub(super) fn query(&self) -> Option<Query<'_>> {
        let matcher = self.matcher.as_ref()?.as_ref().ok()?;
        self.open.then_some(Query { matcher, tools: self.tools, rev: self.rev, start: self.start.as_deref() })
    }
}

/// A global-find hit's session and message, and the query's free text.
struct Handoff {
    session: SessionId,
    message: String,
    term: String,
}

impl State {
    /// ⌘F: opens the bar on the field with its text selected, or takes focus back to it; a one-line selection in the
    /// transcript becomes the query and searches at once. False with no transcript showing.
    pub fn open_find(&mut self, tx: &mut Tx) -> bool {
        if self.transcript.transcript().is_none() {
            return false;
        }
        let seed = tx
            .text_selection()
            .filter(|sel| sel.texts().first().is_some_and(|t| t.path().contains(SCROLL)))
            .map(|sel| sel.text().trim().to_owned());
        let seed = seed.filter(|s| !s.is_empty() && !s.contains('\n'));
        let opening = !self.find_bar.open;
        self.find_bar.open = true;
        let bar = &mut self.find_bar;
        if opening {
            // An unkeyed element reads as `#n`, which no `Tx::focus` finds.
            bar.before = tx.focused().filter(|key| !key.starts_with('#')).map(str::to_owned);
        }
        if let Some(seed) = &seed {
            bar.query.replace_text(seed.clone());
        }
        bar.query.focused = true;
        bar.query.set_selection(0, bar.query.text.len());
        if opening || seed.is_some() {
            self.search_now(false);
        }
        true
    }

    /// A global-find hit opened `message` of `session` for `term` (the query's free text): once the transcript draws,
    /// the bar opens holding the term (escaped under the regex toggle) on the hit's turn's first match.
    pub(super) fn find_from_hit(&mut self, session: SessionId, message: String, term: String) {
        self.find_bar.handoff = (!term.trim().is_empty()).then_some(Handoff { session, message, term });
        self.take_handoff();
    }

    /// Opens the bar for the waiting hit when its session's transcript draws here; a session switch drops it.
    pub(super) fn take_handoff(&mut self) {
        let Some(h) = self.find_bar.handoff.take() else { return };
        if self.transcript.session() != Some(&h.session) {
            return;
        }
        if self.transcript.transcript().is_none() {
            self.find_bar.handoff = Some(h);
            return;
        }
        let bar = &mut self.find_bar;
        bar.open = true;
        bar.query.replace_text(seed_query(&h.term, bar.opts));
        bar.query.focused = true;
        bar.query.set_selection(0, bar.query.text.len());
        bar.start = Some(h.message);
        self.search_now(true);
        self.find_bar.start = None;
    }

    /// ✕ or Escape in the field: the query stays for next time; its matches and what they held open go.
    /// Escape or ✕: shuts the bar and hands keyboard focus back to what had it as the bar opened, or to nothing, so
    /// Rune's focus rescue never puts it on a control near the field.
    pub fn close_find(&mut self, tx: &mut Tx) -> bool {
        if !self.shut_find() {
            return false;
        }
        match self.find_bar.before.take() {
            Some(key) => tx.focus(key, false),
            None => tx.blur(),
        }
        true
    }

    /// Shuts the bar and drops its matches and highlights.
    pub(super) fn shut_find(&mut self) -> bool {
        if !self.find_bar.open {
            return false;
        }
        let bar = &mut self.find_bar;
        bar.open = false;
        (bar.matcher, bar.compiled, bar.typed, bar.scroll) = (None, None, None, false);
        self.focus_moved(KeyFocus::FindField, false);
        self.rebuild_rows();
        true
    }

    /// The query changed: it searches when the typing pauses, or at once when emptied.
    pub fn bar_edited(&mut self) {
        if self.find_bar.query.text.is_empty() {
            self.search_now(false);
        } else {
            self.find_bar.typed = Some(None);
            self.shared.wake(&self.key);
        }
    }

    /// Enter, ⌘G (`forward`), ⇧Enter, ⌘⇧G: the next or previous match, wrapping; a query still waiting on the typing
    /// pause searches instead. False while the bar is shut.
    pub fn find_step(&mut self, forward: bool) -> bool {
        if !self.find_bar.open {
            return false;
        }
        if self.find_bar.typed.is_some() && self.search_now(false) {
            return true;
        }
        self.move_find(|s| s.step(forward));
        true
    }

    /// Match number `n` (1-based, clamped), from the match-number field.
    pub fn find_go(&mut self, n: usize) {
        self.move_find(|s| s.go(n.saturating_sub(1)));
    }

    /// The active match is the first one in the row at `row` (a ruler mark's press).
    pub fn find_row(&mut self, row: usize) {
        let Some(turn) = self.transcript.row(row).map(|r| r.turn) else { return };
        let Some(at) = self.transcript.search().hits().iter().position(|h| h.turn == turn) else { return };
        self.move_find(|s| s.go(at));
    }

    pub fn find_toggle(&mut self, t: Toggle) {
        let bar = &mut self.find_bar;
        match t {
            Toggle::Case => bar.opts.case_sensitive ^= true,
            Toggle::Word => bar.opts.whole_word ^= true,
            Toggle::Regex => bar.opts.regex ^= true,
            Toggle::Tools => bar.tools ^= true,
        }
        self.search_now(false);
    }

    /// ↗: the sidebar's Find tab, its field focused and holding `session:<id> <query>`, not yet run.
    pub fn find_everywhere(&mut self) {
        let Some(id) = self.transcript.session().cloned() else { return };
        let says = format!("session:{id} {}", self.find_bar.query.text);
        self.show_tab(Tab::Find);
        let field = &mut self.find.query;
        field.replace_text(says);
        field.set_selection(field.text.len(), field.text.len());
        field.focused = true;
        self.find_edited();
    }

    /// The match-number field's keys: Enter goes to the number typed and back to the query, Escape drops it.
    pub fn on_index_key(&mut self, ev: &KeyEvent, _tx: &mut Tx) -> bool {
        match &ev.key {
            Key::Enter => {
                if let Ok(n) = self.find_bar.index.text.trim().parse::<usize>() {
                    self.find_go(n);
                }
                self.find_bar.index.clear();
                self.find_bar.query.focused = true;
                true
            }
            Key::Escape => {
                self.find_bar.index.clear();
                self.find_bar.query.focused = true;
                true
            }
            _ => false,
        }
    }

    /// The match-number field takes focus empty under the active number (its placeholder), keeps digits only, and goes
    /// to the number typed on blur.
    pub fn index_focus(&mut self, focused: bool) {
        self.focus_moved(KeyFocus::EscLocal, focused);
        let field = &mut self.find_bar.index;
        let typed = field.text.trim().parse::<usize>();
        field.clear();
        if let (false, Ok(n)) = (focused, typed) {
            self.find_go(n);
        }
    }

    pub fn index_edited(&mut self) {
        let field = &mut self.find_bar.index;
        let digits: String = field.text.chars().filter(char::is_ascii_digit).collect();
        if digits != field.text {
            field.replace_text(digits);
        }
    }

    /// The typing pause: a deadline once the first poll after a keystroke sees it, then the search. True when what
    /// draws changed.
    pub(super) fn flush_find(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        match self.find_bar.typed {
            Some(None) => {
                self.find_bar.typed = Some(Some(now + delay::FIND_TYPING.as_secs_f64()));
                tx.wake_after(delay::FIND_TYPING);
            }
            Some(Some(due)) if now >= due => {
                changed = self.search_now(false);
            }
            Some(Some(due)) => tx.wake_after(Duration::from_secs_f64(due - now)),
            None => {}
        }
        if let Some((mark, at)) = self.find_bar.in_box.take() {
            tx.scroll_key_center_at(mark, at);
            changed = true;
        }
        if std::mem::take(&mut self.find_bar.scroll) {
            self.scroll_to_match(tx);
            changed = true;
        }
        changed
    }

    /// Compiles the query and searches from its first match (or the hand-off's start); a query and toggles the last
    /// search ran keep its matches and active one unless `fresh`. True when it searched.
    fn search_now(&mut self, fresh: bool) -> bool {
        let bar = &mut self.find_bar;
        bar.typed = None;
        let key = (bar.query.text.clone(), bar.opts, bar.tools);
        if !fresh && bar.compiled.as_ref() == Some(&key) {
            return false;
        }
        bar.matcher = Some(Matcher::compile(&key.0, key.1));
        bar.compiled = Some(key);
        bar.rev += 1;
        self.rebuild_rows();
        self.find_moved_quietly();
        true
    }

    fn move_find(&mut self, step: impl FnOnce(&mut Search) -> bool) {
        if self.transcript.move_find(self.mode, step) {
            self.find_moved_quietly();
        }
    }

    fn find_moved_quietly(&mut self) {
        self.find_bar.scroll = self.transcript.search().active().is_some();
        self.shared.wake(&self.key);
    }

    /// The active match to the middle of the transcript; in a box that scrolls, the box to the middle of the transcript,
    /// then on the next poll the match to the middle of the box: a row the list has not mounted takes a key inside it
    /// to the list's own scroller, not the box's.
    fn scroll_to_match(&mut self, tx: &mut Tx) {
        let tv = &self.transcript;
        let (Some(hit), Some(h)) = (tv.search().active_hit(), tv.scroll.viewport().map(|v| v[3])) else { return };
        if let Some(found) = tv.found_line() {
            return self.scroll_to_line(&found, h, tx);
        }
        let Some(row) = tv.rows().iter().find(|r| r.turn == hit.turn) else { return };
        let mark = format!("{}/{}", row.key, FIND_ACTIVE);
        let seg = tv.search().seg(hit).map(|seg| seg.id);
        match seg.and_then(|id| Some((id.block, boxed(id.field, self.mode)?))) {
            Some((block, (px, part))) => {
                tx.scroll_key_center_at(format!("{}/{}", row.key, FoldKey::new(&row.id, block, part).frame()), middle(h));
                self.find_bar.in_box = Some((mark, middle(scroll_box(px))));
                self.shared.wake(&self.key);
            }
            None => tx.scroll_key_center_at(mark, middle(h)),
        }
    }
}

impl State {
    /// Find's line in a diff to the middle of the transcript, placed by the rows above it in the diff's box; in a box
    /// that scrolls, to the middle of the box, and the box to the middle of the transcript.
    fn scroll_to_line(&self, found: &FoundLine, h: f32, tx: &mut Tx) {
        let lh = crate::tokens::theme(self.config(), false).font.t.mono_body.line_height;
        let mid = diff_h(1, found.lines_above, found.gaps_above, lh) + middle(lh);
        let frame = format!("{}/{}-box", found.row, found.key);
        let tv = &self.transcript;
        let hunks = tv.rows().iter().find(|r| r.key == found.row).and_then(|r| open_diffs(r).into_iter().find(|(k, _)| *k == found.key));
        let whole = hunks.map_or(size::ZERO, |(_, d)| diff_h(1, d.lines.len(), d.gaps.len(), lh));
        let shown = scroll_box(SCROLL_PX.diffs);
        if self.mode.diffs.height == Height::Scroll && whole > shown {
            // A request names its viewport by every keyed element down to it: the view's own scroll area.
            tx.scroll_to_y(format!("{}/scroll-scroll-area/scroll", found.key), mid - middle(shown));
            tx.scroll_key_center_at(frame, middle(h));
        } else {
            tx.scroll_key_to(frame, middle(h) - mid);
        }
    }
}

/// The key the active match's highlight carries.
pub const FIND_ACTIVE: &str = "find-active";

/// The fixed box a piece's body scrolls in under `mode`, when it does, and the part whose frame holds it.
fn boxed(field: Field, mode: &ccm_domain::appearance::Mode) -> Option<(u32, Part)> {
    let (height, px, part) = match field {
        Field::Card(CardField::Input) => (mode.tool_input.height, SCROLL_PX.tool_input, Part::Input),
        Field::Card(CardField::Result) => (mode.tool_output.height, SCROLL_PX.tool_output, Part::Output),
        Field::TaskResult => (mode.task_notifications.height, SCROLL_PX.task_notifications, Part::Body),
        Field::Output => (mode.shell_output, SCROLL_PX.shell_output, Part::Body),
        _ => return None,
    };
    (height == Height::Scroll).then_some((px, part))
}
