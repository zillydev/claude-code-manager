//! The Find tab's global find: the query field, what was asked and the pages that came back (appended by Load more),
//! a refused query's errors, the operator legend, and the popup at the caret (operator and value suggestions, or the
//! MiniCalendar for a `before:`/`after:` value with its optional time). A query whose operators do not parse is refused
//! here before it is sent, with the same errors the backend would give. Return searches, unless the list offers values
//! for the operator being typed or ↑/↓ moved its highlight: then it takes the highlighted suggestion.

use ccm_domain::SessionRow;
use ccm_domain::backend::find::{FindHit, FindPage};
use ccm_domain::backend::projects::Place;
use ccm_domain::find::query::{LocalDateTime, SearchQuery};
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::State;
use super::names::display_name;
use super::sidebar::Tab;
use crate::search::calendar::{self, Day, Month};
use crate::search::complete::{self, Popup, Sources, Span};

/// One row of the results list: a session's header before the first of its consecutive hits, or a hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultRow {
    Session(usize),
    Hit(usize),
}

#[derive(Clone, Debug, Default)]
pub struct FindState {
    pub query: TextEdit,
    /// The query the hits answer.
    submitted: Option<String>,
    hits: Vec<FindHit>,
    rows: Vec<ResultRow>,
    /// The last page in, and whether more lie past it.
    page: u32,
    truncated: bool,
    /// The page asked for and not yet in.
    pending: Option<u32>,
    errors: Vec<String>,
    /// Return ran the query and nothing was typed since, so the results have the room the legend would take.
    ran: bool,
    /// The highlighted suggestion.
    pub cursor: usize,
    /// ↑/↓ moved the highlight since the last edit, so Return takes it.
    cursor_moved: bool,
    /// Escape closed the popup; the next edit opens it again.
    dismissed: bool,
    /// The month the calendar was moved to, else its value's or today's.
    month: Option<Month>,
    /// The calendar's optional `hh:mm`, added to the day picked.
    pub time: TextEdit,
    focused: bool,
    version: u64,
}

impl FindState {
    pub fn hits(&self) -> &[FindHit] {
        &self.hits
    }

    pub fn rows(&self) -> &[ResultRow] {
        &self.rows
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn submitted(&self) -> Option<&str> {
        self.submitted.as_deref()
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn pending(&self) -> Option<u32> {
        self.pending
    }

    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// Whether the query field has focus, so its box draws in the accent.
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// Whether the legend shows: while the field has focus, between words (mid-word the popup at
    /// the caret offers the operators), until Return runs the query.
    pub fn shows_legend(&self) -> bool {
        self.focused && !self.ran && self.query.text.chars().last().is_none_or(char::is_whitespace)
    }

    fn set_hits(&mut self, hits: Vec<FindHit>) {
        self.rows = hits.iter().enumerate().fold(Vec::new(), |mut rows, (at, hit)| {
            if at == 0 || hits[at - 1].session != hit.session {
                rows.push(ResultRow::Session(at));
            }
            rows.push(ResultRow::Hit(at));
            rows
        });
        self.hits = hits;
        self.version += 1;
    }

    /// The query changed by hand: the popup opens again on its first suggestion.
    fn edited(&mut self) {
        self.ran = false;
        self.cursor = 0;
        self.cursor_moved = false;
        self.dismissed = false;
        self.month = None;
    }

    /// Whether the field or the calendar's time field has focus, so the popup stays up.
    fn focus_within(&self) -> bool {
        self.focused || self.time.focused
    }
}

impl State {
    /// Enter: runs the query from its first page, or shows its errors and sends nothing.
    pub fn submit_find(&mut self) {
        let raw = self.find.query.text.trim().to_owned();
        let parsed = SearchQuery::parse(&raw, 0);
        self.find.errors = parsed.errors.clone();
        self.find.pending = None;
        self.find.ran = true;
        if !parsed.errors.is_empty() || !parsed.is_runnable() {
            self.find.submitted = None;
            self.find.truncated = false;
            self.find.set_hits(Vec::new());
            return;
        }
        self.find.submitted = Some(raw.clone());
        self.find.dismissed = true;
        self.ask_find(raw, 0);
    }

    /// The field's ✕: no query, no hits, no errors, and a page still in flight is dropped when it lands.
    pub fn clear_find(&mut self) {
        self.find.query.clear();
        self.find.query.focused = true;
        self.find.edited();
        (self.find.submitted, self.find.pending, self.find.truncated) = (None, None, false);
        self.find.errors.clear();
        self.find.set_hits(Vec::new());
    }

    /// Load more: the page after the last one in.
    pub fn load_more(&mut self) {
        let Some(query) = self.find.submitted.clone().filter(|_| self.find.truncated && self.find.pending.is_none()) else { return };
        self.ask_find(query, self.find.page + 1);
    }

    fn ask_find(&mut self, query: String, page: u32) {
        self.find.pending = Some(page);
        self.shared.global_find(&self.key, query, page);
    }

    /// A page of this window's find: the first replaces the hits, a later one appends; one for an older query is dropped.
    pub(super) fn found(&mut self, page: FindPage) {
        if self.find.submitted.as_deref() != Some(page.query.as_str()) || self.find.pending != Some(page.page) {
            return;
        }
        let mut hits = if page.page == 0 { Vec::new() } else { std::mem::take(&mut self.find.hits) };
        hits.extend(page.hits);
        (self.find.page, self.find.truncated, self.find.pending) = (page.page, page.truncated, None);
        self.find.set_hits(hits);
    }

    pub(super) fn find_refused(&mut self, errors: Vec<String>) {
        self.find.pending = None;
        self.find.errors = errors;
    }

    /// Opens a hit's session in this window at its message, the pane staying on Find; the find bar opens there on the
    /// query's free text.
    pub fn open_hit(&mut self, at: usize) {
        let Some(hit) = self.find.hits.get(at) else { return };
        let (session, message) = (hit.session.clone(), hit.message_uuid.clone());
        self.shared.locate(&ccm_domain::SessionKey { machine: hit.machine.clone(), id: session.clone() });
        let term = self.find.submitted.as_deref().map(|q| SearchQuery::parse(q, 0).text).unwrap_or_default();
        self.open_at(&session, message.clone());
        self.find_from_hit(session, message, term);
    }

    /// The popup at the caret, while the field has focus on the Find tab and Escape has not closed it.
    pub fn find_popup(&self) -> Option<(Popup, Span)> {
        if self.sidebar.tab != Tab::Find || !self.find.focus_within() || self.find.dismissed {
            return None;
        }
        complete::popup(&self.find.query.text, self.find.query.focus, &self.find_sources())
    }

    /// What the value suggestions draw from: non-archived tags, projects, listed sessions by name, and every tool the
    /// sessions called, most used first.
    fn find_sources(&self) -> Sources {
        let meta = &self.data.meta;
        // A workspace is offered by its name and its repos', never by its folder, which is an id.
        let doc = &self.data.projects;
        let named = |r: &SessionRow| match self.data.place_of(r) {
            Place::Workspace(w) => std::iter::once(w.shown_name()).chain(doc.repos_of(w).map(|r| r.name.clone())).collect(),
            Place::Stray => vec![r.project.clone()],
            Place::Hidden => r.cwd.as_deref().and_then(|cwd| doc.repo_at(cwd)).map(|r| r.name.clone()).into_iter().collect(),
        };
        let mut projects: Vec<String> = self.data.rows.iter().flat_map(named).filter(|p| !p.is_empty()).collect();
        projects.sort_unstable();
        projects.dedup();
        Sources {
            tags: meta.tags.iter().filter(|t| !t.archived).map(|t| t.name.clone()).collect(),
            projects,
            sessions: self.data.rows.iter().map(|r| (r.id.to_string(), display_name(r, meta.sessions.get(r.id.as_str())).0)).collect(),
            tools: self.data.tools.iter().map(|(name, _)| name.clone()).collect(),
            machines: if self.data.has_remotes() {
                std::iter::once(crate::state::catalog::THIS_MAC.to_owned()).chain(self.data.remotes().map(|m| m.label.clone())).collect()
            } else {
                Vec::new()
            },
        }
    }

    pub fn find_edited(&mut self) {
        self.find.edited();
    }

    pub fn find_focus(&mut self, focused: bool) {
        self.find.focused = focused;
    }

    /// Escape's layer for the popup.
    pub(super) fn find_popup_open(&self) -> bool {
        self.find_popup().is_some()
    }

    pub(super) fn dismiss_find_popup(&mut self) -> bool {
        self.find.dismissed = true;
        true
    }

    /// Takes the popup's `at`th suggestion into the query.
    pub fn take_suggestion(&mut self, at: usize) {
        let Some((Popup::List(list), span)) = self.find_popup() else { return };
        let Some(pick) = list.get(at) else { return };
        let (text, caret) = complete::accept(&self.find.query.text, span, &pick.insert);
        self.set_find_text(text, caret);
    }

    /// The legend's operator, added after the query.
    pub fn insert_operator(&mut self, key: &str) {
        let (text, caret) = complete::append_operator(&self.find.query.text, key);
        self.set_find_text(text, caret);
    }

    fn set_find_text(&mut self, text: String, caret: usize) {
        self.find.query.replace_text(text);
        self.find.query.set_caret(caret);
        self.find.query.focused = true;
        self.find.edited();
    }

    /// Today in the local zone, by the backend's clock.
    pub fn today(&self) -> Option<Day> {
        let now = self.shared.now_ms();
        Day::at(now, self.shared.backend().utc_offset_min(now))
    }

    /// The local minute of `at_ms`, at the zone's offset then.
    pub fn local_time(&self, at_ms: i64) -> Option<LocalDateTime> {
        LocalDateTime::from_epoch_secs(at_ms.div_euclid(1000), self.shared.backend().utc_offset_min(at_ms))
    }

    /// The month the calendar shows: where it was moved, else its typed value's, else today's.
    pub fn calendar_month(&self) -> Option<Month> {
        let typed = match self.find_popup() {
            Some((Popup::Calendar { value, .. }, _)) => Day::parse(&value),
            _ => None,
        };
        self.find.month.or_else(|| typed.or_else(|| self.today()).map(Month::of))
    }

    /// The calendar's ‹ and ›: one month back or on; `None` goes back to today's.
    pub fn step_calendar(&mut self, by: Option<bool>) {
        let shown = self.calendar_month();
        self.find.month = match by {
            Some(forward) => shown.map(|m| if forward { m.next() } else { m.prev() }),
            None => self.today().map(Month::of),
        };
    }

    /// A day picked in the calendar becomes the operator's value, at the time field's `hh:mm` when it holds one, else
    /// at the time already typed.
    pub fn pick_day(&mut self, day: Day) {
        let Some((Popup::Calendar { key, value }, span)) = self.find_popup() else { return };
        let time = calendar::time(&self.find.time.text).or_else(|| calendar::typed_time(&value));
        let at = time.map_or_else(|| day.iso(), |hm| format!("{}T{hm}", day.iso()));
        let (text, caret) = complete::accept(&self.find.query.text, span, &format!("{key}:{at}"));
        self.find.time.clear();
        self.set_find_text(text, caret);
    }

    /// Return in the time field: the typed day (else today) at that time, when it reads as `hh:mm`.
    pub fn take_calendar_time(&mut self) {
        let Some((Popup::Calendar { value, .. }, _)) = self.find_popup() else { return };
        if calendar::time(&self.find.time.text).is_none() {
            return;
        }
        if let Some(day) = Day::parse(&value).or_else(|| self.today()) {
            self.pick_day(day);
        }
    }
}

/// The find field's keys while suggestions show: ↑/↓ move the highlight and Tab takes it. Return takes it only from a
/// value list or once ↑/↓ moved it; over a bare word's operators it searches, so `how to` runs rather than becoming
/// `how tool:`.
pub fn on_find_key(s: &mut State, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if s.find.query.is_composing() || ev.mods.cmd || ev.mods.alt || ev.mods.ctrl || ev.mods.shift {
        return false;
    }
    let Some((Popup::List(list), span)) = s.find_popup() else { return false };
    let last = list.len().saturating_sub(1);
    let values = s.find.query.text.get(span.start..span.end).is_some_and(|token| token.contains(':'));
    match &ev.key {
        Key::Down => s.find.cursor = (s.find.cursor + 1).min(last),
        Key::Up => s.find.cursor = s.find.cursor.saturating_sub(1),
        Key::Enter if !values && !s.find.cursor_moved => return false,
        Key::Tab | Key::Enter => {
            s.take_suggestion(s.find.cursor.min(last));
            return true;
        }
        _ => return false,
    }
    s.find.cursor_moved = true;
    true
}
