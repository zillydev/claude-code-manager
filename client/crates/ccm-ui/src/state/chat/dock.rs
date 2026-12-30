//! What the dock draws for the shown session, read from the app-wide fold and this window's box: the one button and
//! what a press on it does, the placeholder, the model chip, the context figure, the activity row, the notice over the
//! box, the queue tray's rows and the start screen's facts. The words are `crate::chat`'s; this joins them to the state.

use ccm_domain::backend::chat::{HostExit, PromptId, PromptStage, SendMode, TurnFailure};
use ccm_domain::backend::projects::{Place, WorkspaceRecord};
use ccm_domain::machines::queue::{Capabilities, ComposerTurn};
use ccm_domain::{MachineId, SessionId};
use rune::{FileDialogOptions, Tx};

use crate::chat::activity::{RowLine, row_line, steered};
use crate::chat::attach::EXTENSIONS;
use crate::chat::button::{self, Button, Role, placeholder};
use crate::chat::card::{Answering, answering};
use crate::chat::notice::{Notice, exit_notice, turn_notice};
use crate::list::filter::last_turn_ms;
use crate::list::paths::abbreviate;
use crate::list::registry::Label;
use crate::list::time::ago;
use crate::state::catalog::Link;
use crate::state::transcript::Thumb;
use crate::state::{State, display_name};
use crate::tokens::Theme;
use crate::tokens::chat::RECENT_SESSIONS;

/// A queue tray's row: the prompt, its text, whether it is on its way, whether it is a steer the CLI holds until its
/// next model step (never given back on request), and whether a window asked for it back (Edit, Withdraw or ↑) and
/// waits for the host's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Queued {
    pub prompt: PromptId,
    pub text: String,
    pub sending: bool,
    pub steering: bool,
    pub taking: bool,
}

/// What a new session's start screen says over and under its box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub project: Label,
    /// The folder, `~` for its machine's home.
    pub folder: String,
    /// A remote's name; This Mac's start screen names none.
    pub machine: Option<String>,
    pub branch: Option<String>,
    /// The folder's latest sessions: id, name, and how long ago they last moved.
    pub recent: Vec<(SessionId, String, String)>,
}

impl State {
    /// The session's CLI takes a steer into the running turn: every one but Agy before 1.5.
    pub fn chat_steers(&self) -> bool {
        let Some(provider) = self.chat_provider() else { return false };
        let caps = self.chat_info().filter(|i| i.provider == provider).map_or(Capabilities::for_provider(provider, None), Capabilities::of);
        caps.steers
    }

    /// The waiting card's words for the box, while one waits.
    pub fn chat_answering(&self) -> Option<Answering> {
        let (card, state) = self.chat()?.lock.head()?;
        Some(answering(card, state, &self.chat.draft.text))
    }

    pub(super) fn composer_turn(&self) -> ComposerTurn {
        self.chat().map(|chat| chat.composer_turn()).unwrap_or_default()
    }

    /// The box's primary button as it draws now.
    pub fn chat_button(&self) -> Button {
        let has_text = self.box_has_content();
        let answering = self.chat_answering();
        let running = self.composer_turn() == ComposerTurn::Foreground;
        let shown = button::button(button::role(running, has_text, self.chat_steers(), answering.as_ref()), has_text, answering.as_ref());
        let archived = shown.role.mode().is_some_and(|mode| self.starts_in_archived(mode));
        Button { enabled: shown.enabled && self.reaches_active() && !self.lazy_busy() && !archived, ..shown }
    }

    /// Whether a prompt sent in `mode` runs as a turn of its own in an archived workspace: any but one that joins the
    /// running turn.
    pub(super) fn starts_in_archived(&self, mode: SendMode) -> bool {
        let turn = self.composer_turn();
        let joins = turn != ComposerTurn::Idle && turn.send_mode(mode) == SendMode::Steer && self.chat_steers();
        !joins && self.archived_here().is_some()
    }

    /// The shown session's workspace while it is archived, being archived or being brought back, when its checkouts are
    /// gone or may go at any moment.
    pub fn archived_here(&self) -> Option<&WorkspaceRecord> {
        let id = self.active.as_ref()?;
        let place = match (self.data.row(id), self.fresh_session()) {
            (Some(row), _) => self.place_of(row),
            (None, Some(cwd)) if self.active_machine() == MachineId::Local => self.data.projects.place(cwd),
            _ => return None,
        };
        match place {
            Place::Workspace(w) if w.archived_at_ms.is_some() || self.moving(&w.id).is_some() => Some(w),
            _ => None,
        }
    }

    /// How the shown session's machine reads; This Mac, or no session, is always up.
    pub fn active_link(&self) -> Link {
        self.active.as_ref().map_or(Link::Up, |id| self.link_of(&self.data.machine_of(id)))
    }

    /// The shown session's machine answers this moment (no display grace): only then do sends and card answers go
    /// out. The box stays typable.
    pub fn reaches_active(&self) -> bool {
        self.active.as_ref().is_none_or(|id| self.data.connected(&self.data.machine_of(id)))
    }

    /// The shown remote session's machine name, while it reads as out of reach.
    pub fn unreached_machine(&self) -> Option<String> {
        let id = self.active.as_ref()?;
        (self.active_link() != Link::Up).then(|| self.data.label_of(&self.data.machine_of(id)))
    }

    /// The offline notice's Retry: reconnect the shown session's machine now.
    pub fn retry_machine(&mut self) {
        if let Some(id) = &self.active {
            self.shared.backend().retry_machine(&self.data.machine_of(id));
        }
    }

    /// The buttons beside the primary one as they draw now: Interrupt and Queue beside Steer, glyphs alone if `compact`.
    pub fn chat_side_buttons(&self, compact: bool) -> Vec<Button> {
        let sends = |b: &Button| b.role.mode().is_none_or(|mode| !self.starts_in_archived(mode));
        button::beside(self.chat_button().role, compact).into_iter().map(|b| Button { enabled: sends(&b), ..b }).collect()
    }

    /// A press on the button that drew as `role`: the role it showed when pressed is the one that acts.
    pub fn press_chat_button(&mut self, role: Role) {
        self.chat.draft.focused = true;
        match role.mode() {
            Some(mode) => drop(self.submit_as(mode, false)),
            None if role == Role::Stop => drop(self.stop()),
            None => drop(self.card_submit()),
        }
    }

    /// The box's placeholder: a waiting card's words, else what a message does to an attached worker, else who answers.
    pub fn chat_placeholder(&self) -> String {
        let Some(provider) = self.chat_provider() else { return String::new() };
        if self.chat_answering().is_none() && self.viewing_worker().is_some() {
            return "Message this worker (sending keeps it in sidebar)…".to_owned();
        }
        placeholder(provider, self.chat_answering().as_ref())
    }

    /// The activity row's line now, by the backend's clock.
    pub fn chat_row_line(&self) -> Option<RowLine> {
        let (chat, provider) = (self.chat()?, self.chat_provider()?);
        row_line(chat.activity.as_ref(), chat.phase, chat.run, provider, self.shared.now_ms())
    }

    /// How many prompts a steer took into the running turn, while it runs.
    pub fn chat_steered(&self) -> Option<String> {
        let chat = self.chat().filter(|c| c.busy())?;
        steered(chat.live.prompts().iter().filter(|p| p.is_taken() && p.stage == PromptStage::Steered).count())
    }

    /// The notice over the box: the last turn's failure, else how the CLI ended; none once dismissed here.
    pub fn chat_notice(&self) -> Option<Notice> {
        let (chat, provider) = (self.chat()?, self.chat_provider()?);
        if self.notice_dismissed() {
            return None;
        }
        let backend = self.shared.backend();
        let zone = |ms: i64| backend.utc_offset_min(ms);
        match (&chat.failure, &chat.exit) {
            // The CLI took no session and ends, for which the failure is the reason: there is no reply to retry.
            (Some(f), exit) if f.kind == TurnFailure::SESSION_START => {
                let exit = HostExit { stderr_tail: vec![f.message.clone()], ..exit.clone()? };
                exit_notice(&exit, chat.returned, provider)
            }
            (Some(f), _) => {
                let machine = self.active.as_ref().map(|id| self.data.machine_of(id)).unwrap_or_default();
                let ssh = self.data.ssh_target(&machine).filter(|_| machine != ccm_domain::MachineId::Local);
                Some(turn_notice(f, provider, self.shared.now_ms(), &zone, ssh))
            }
            (None, Some(exit)) => exit_notice(exit, chat.returned, provider),
            (None, None) => None,
        }
    }

    /// The queue tray's rows, oldest first.
    pub fn chat_queued(&self) -> Vec<Queued> {
        let Some(chat) = self.chat() else { return Vec::new() };
        chat.queued()
            .map(|p| Queued {
                prompt: p.prompt.clone(),
                text: p.text.clone(),
                sending: p.stage == PromptStage::Sending,
                steering: p.stage == PromptStage::Steering,
                taking: chat.taking.contains(&p.prompt),
            })
            .collect()
    }

    /// The start screen's facts while the shown session waits for its first prompt.
    pub fn chat_start(&self) -> Option<Start> {
        if !self.chat.start_screen() {
            return None;
        }
        let cwd = self.fresh_session()?;
        let branch = self.active.as_ref().and_then(|id| self.data.created.get(id)?.branch.clone());
        let now = self.shared.now_ms();
        let machine = self.active.as_ref().map(|id| self.data.machine_of(id)).unwrap_or_default();
        let mut here: Vec<_> = self.data.rows.iter().filter(|r| r.machine == machine && r.cwd.as_deref() == Some(cwd)).collect();
        here.sort_by_key(|r| std::cmp::Reverse(last_turn_ms(r)));
        let recent = here
            .into_iter()
            .take(RECENT_SESSIONS)
            .map(|r| (r.id.clone(), display_name(r, self.data.meta.sessions.get(r.id.as_str())).0, ago(now, last_turn_ms(r))))
            .collect();
        let project = self.folder_label(&machine, cwd);
        let folder = abbreviate(cwd, self.data.home_of(&machine));
        let machine = (machine != ccm_domain::MachineId::Local).then(|| self.data.label_of(&machine));
        Some(Start { project, folder, machine, branch, recent })
    }

    /// A recent session on the start screen opens here.
    pub fn open_recent(&mut self, session: &SessionId) {
        self.select(session);
    }

    /// The paperclip: the open panel for images, each attached once read.
    pub fn pick_images(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions { title: "Attach images".into(), ..FileDialogOptions::default() }.filter("Images", &EXTENSIONS);
        tx.open_files(options, |shell: &mut crate::WindowShell, picked, _tx: &mut Tx| {
            let s = shell.session_mut();
            if let Ok(Some(paths)) = picked {
                s.attach_files(paths);
            }
        });
    }

    /// An attachment's thumbnail as its chip draws it.
    pub fn attachment_thumb(&self, at: usize) -> Option<Thumb> {
        self.chat.attachments.get(at).map(|a| self.transcript.images.thumb(a.thumb))
    }

    /// Image files dragged over the dock, or no longer.
    pub fn chat_drop_hover(&mut self, over: bool) {
        self.chat.drop_hover = over;
    }

    /// The size of the pane below the header as laid out; the view runs again only when the dock's caps, narrowness or
    /// labelled actions change with it.
    pub fn chat_pane_laid(&mut self, rect: [f32; 4], t: &Theme, tx: &mut Tx) {
        let caps =
            |[_, _, w, h]: [f32; 4]| (t.chat_narrow(w), t.chat_compact_actions(w), t.composer_max_h(h).round(), t.dock_max_h(h).round());
        if caps(rect) == caps(self.chat.pane) {
            tx.live_only();
        }
        self.chat.pane = rect;
    }
}
