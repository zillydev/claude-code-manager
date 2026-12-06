//! What the dock draws for the shown session, read from the app-wide fold and this window's box: the one button and
//! what a press on it does, the placeholder, the model chip, the context figure, the activity row, the notice over the
//! box, the queue tray's rows and the start screen's facts. The words are `crate::chat`'s; this joins them to the state.

use ccm_domain::backend::chat::{PromptId, PromptStage};
use ccm_domain::machines::queue::Capabilities;
use ccm_domain::{Provider, SessionId};
use rune::{FileDialogOptions, Tx};

use crate::chat::activity::{RowLine, row_line, steered};
use crate::chat::attach::EXTENSIONS;
use crate::chat::button::{self, Button, Role, placeholder};
use crate::chat::card::{Answering, answering};
use crate::chat::model::chip_text;
use crate::chat::notice::{Notice, exit_notice, turn_notice};
use crate::list::filter::last_turn_ms;
use crate::list::paths::abbreviate;
use crate::list::time::ago;
use crate::state::transcript::Thumb;
use crate::state::{State, display_name};
use crate::tokens::Theme;
use crate::tokens::chat::RECENT_SESSIONS;

/// A queue tray's row: the prompt, its text, whether the CLI is taking it now, and whether a window asked for it back
/// (Edit, Withdraw or ↑) and waits for the host's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Queued {
    pub prompt: PromptId,
    pub text: String,
    pub sending: bool,
    pub taking: bool,
}

/// What a new session's start screen says over and under its box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub project: String,
    /// The folder, `~` for home.
    pub folder: String,
    pub branch: Option<String>,
    /// The folder's latest sessions: id, name, and how long ago they last moved.
    pub recent: Vec<(SessionId, String, String)>,
}

impl State {
    /// An Agy from 1.5 takes a mid-turn prompt into the running turn.
    pub fn chat_steers(&self) -> bool {
        let version = self.chat().and_then(|c| c.info.as_ref()).and_then(|i| i.version.as_deref());
        self.chat_provider() == Some(Provider::Agy) && Capabilities::for_provider(Provider::Agy, version).writes_mid_turn
    }

    /// The waiting card's words for the box, while one waits.
    pub fn chat_answering(&self) -> Option<Answering> {
        let (card, state) = self.chat()?.lock.head()?;
        Some(answering(card, state, &self.chat.draft.text))
    }

    /// The box's one button as it draws now.
    pub fn chat_button(&self) -> Button {
        let has_text = !self.chat.draft.text.trim().is_empty() || !self.chat.attachments.is_empty();
        let answering = self.chat_answering();
        let running = self.chat().is_some_and(|c| c.busy());
        let role = button::role(running, has_text, answering.as_ref(), self.chat_steers());
        button::button(role, has_text, answering.as_ref())
    }

    /// A press on the button that drew as `role`: the role it showed when pressed is the one that acts.
    pub fn press_chat_button(&mut self, role: Role) {
        self.chat.draft.focused = true;
        match role {
            Role::Stop => drop(self.stop()),
            Role::Answer => drop(self.card_submit()),
            Role::Send | Role::Queue | Role::Steer => drop(self.submit(false)),
        }
    }

    /// The box's placeholder: a waiting card's words, else what a send would do now.
    pub fn chat_placeholder(&self) -> String {
        let Some(provider) = self.chat_provider() else { return String::new() };
        let running = self.chat().is_some_and(|c| c.busy());
        placeholder(provider, running, self.chat_steers(), self.chat_answering().as_ref())
    }

    /// The model chip's words; `narrow` keeps only the model.
    pub fn chat_chip(&self, narrow: bool) -> String {
        let Some(provider) = self.chat_provider() else { return String::new() };
        chip_text(provider, &self.model_shown(), narrow)
    }

    /// The tokens of context the session's last reply read (`stats.context_tokens`), none before any reply did: every
    /// reply reads its input, so zero means nothing was read yet.
    pub fn chat_context(&self) -> Option<u64> {
        let active = self.active.as_ref()?;
        self.transcript().filter(|tr| tr.session == *active).map(|tr| tr.stats.context_tokens).filter(|&n| n > 0)
    }

    /// The activity row's line now, by the backend's clock.
    pub fn chat_row_line(&self) -> Option<RowLine> {
        let (chat, provider) = (self.chat()?, self.chat_provider()?);
        row_line(chat.activity.as_ref(), chat.phase, chat.run, provider, self.shared.now_ms())
    }

    /// How many prompts an Agy steer took into the running turn, while it runs.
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
            (Some(f), _) => Some(turn_notice(f, provider, self.shared.now_ms(), &zone)),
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
                taking: chat.taking.contains(&p.prompt),
            })
            .collect()
    }

    /// The start screen's facts while the shown session waits for its first prompt.
    pub fn chat_start(&self) -> Option<Start> {
        if !self.chat.start_screen() {
            return None;
        }
        let (_, cwd) = self.fresh_session()?;
        let branch = self.active.as_ref().and_then(|id| self.data.created.get(id)?.branch.clone());
        let project = cwd.trim_end_matches('/').rsplit('/').next().unwrap_or(cwd).to_owned();
        let now = self.shared.now_ms();
        let mut here: Vec<_> = self.data.rows.iter().filter(|r| r.cwd.as_deref() == Some(cwd)).collect();
        here.sort_by_key(|r| std::cmp::Reverse(last_turn_ms(r)));
        let recent = here
            .into_iter()
            .take(RECENT_SESSIONS)
            .map(|r| (r.id.clone(), display_name(r, self.data.meta.sessions.get(r.id.as_str())).0, ago(now, last_turn_ms(r))))
            .collect();
        Some(Start { project, folder: abbreviate(cwd, self.shared.home()), branch, recent })
    }

    /// A recent session on the start screen opens here.
    pub fn open_recent(&mut self, session: &SessionId) {
        self.select(session);
    }

    /// The paperclip: the open panel for images, each attached once read.
    pub fn pick_images(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions { title: "Attach images".into(), ..FileDialogOptions::default() }.filter("Images", &EXTENSIONS);
        tx.open_files(options, |s: &mut State, picked, _tx: &mut Tx| {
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

    /// The size of the pane below the header as laid out; the view runs again only when the dock's caps or narrowness
    /// change with it.
    pub fn chat_pane_laid(&mut self, rect: [f32; 4], t: &Theme, tx: &mut Tx) {
        let caps = |[_, _, w, h]: [f32; 4]| (t.chat_narrow(w), t.composer_max_h(h).round(), t.dock_max_h(h).round());
        if caps(rect) == caps(self.chat.pane) {
            tx.live_only();
        }
        self.chat.pane = rect;
    }
}
