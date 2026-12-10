//! The title Claude makes for an untitled Codex session ccm runs. `codex app-server` names no thread itself (0.175.0),
//! so the host asks a hostless Claude (`claude::title_for`) quietly and sets the answer as the thread's own name
//! (`thread/name/set`, which Codex keeps in `session_index.jsonl`): as soon as a typed prompt long enough to name
//! starts a turn, so the name comes while Codex still works, and else once a turn ends, from the rollout's
//! conversation. A resumed session's first ask reads its rollout too. A fork is never asked: ccm titles it from its
//! own turns (`Command::RegenerateTitle`), and a name the user or another Codex client gave it meanwhile stands: another
//! client's `thread/name/set` reaches only its own connection, so `session_index.jsonl` is read again once Claude
//! answers. Nothing it says ever shows as an error.

use std::path::Path;

use ccm_domain::backend::TitleFailure;
use ccm_domain::naming::{SLICE_MAX, SLICE_MIN};
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::codex as codex_store;

use crate::claude::titles_opted_out;
use crate::driver::{DriverSpec, TitleAsk, TitleAsker, TitleFrom, Titled};
use crate::store::SessionFile;

/// Asks before ccm stops asking for this host: each answer without a title (a conversation too short to name, a
/// failed call) uses one.
const TRIES: u8 = 3;

/// Whether `session` under Codex home `home` is one to title: a new one, or a resumed one that has no name in
/// `session_index.jsonl` and is no fork. A rollout not yet written (a session just minted) is new.
pub fn untitled(home: &Path, session: &SessionId, resume: bool) -> bool {
    if !resume {
        return true;
    }
    if codex_store::titles(home).contains_key(session.as_str()) {
        return false;
    }
    let rollout = codex_store::index(home).get(session.as_str()).map(|r| r.path.clone());
    !rollout.and_then(|path| codex_store::head_meta(&path)).is_some_and(|meta| meta.forked_from.is_some())
}

/// What an ask names the session by: a typed prompt, or the rollout's conversation so far.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Source {
    Prompt(String),
    Rollout,
}

#[derive(Debug)]
pub(super) struct Title {
    /// Who to ask, while the session is to be titled.
    asker: Option<TitleAsker>,
    asking: bool,
    tries: u8,
    /// Its first ask reads the rollout, which holds turns from before this host.
    resumed: bool,
    /// The id the host started under (this client's, for a new session): an alias may be kept under it.
    started_as: SessionId,
}

impl Title {
    /// A title to ask for when `spec` carries an asker whose environment leaves Claude's titling on; else none.
    pub(super) fn new(spec: &DriverSpec) -> Title {
        let asker = spec.title.as_ref().and_then(|t| t.asker.as_deref()).filter(|a| !titles_opted_out(&a.claude));
        Title { asker: asker.cloned(), asking: false, tries: 0, resumed: spec.resume, started_as: spec.session.clone() }
    }

    /// A typed prompt started a turn: what to ask with now, while untitled and no ask is out. A prompt too short to
    /// name waits for its turn's end.
    pub(super) fn prompt(&self, text: &str) -> Option<Source> {
        if self.asker.is_none() || self.asking {
            return None;
        }
        if self.resumed {
            return Some(Source::Rollout);
        }
        let text = text.trim();
        (text.chars().count() >= SLICE_MIN).then(|| Source::Prompt(text.chars().take(SLICE_MAX).collect()))
    }

    /// The session's own turn ended (completed, failed or stopped): its rollout is asked with, while untitled and no
    /// ask is out.
    pub(super) fn turn_ended(&self) -> Option<Source> {
        (self.asker.is_some() && !self.asking).then_some(Source::Rollout)
    }

    /// The ask from `source` on `thread`, whose rollout is at `rollout`; `None` when the rollout it would read is
    /// unknown.
    pub(super) fn ask(&mut self, source: Source, thread: &str, rollout: Option<&Path>) -> Option<TitleAsk> {
        let asker = self.asker.clone()?;
        let own = SessionId::new(thread).ok();
        let from = match source {
            Source::Prompt(text) => TitleFrom::Prompt(text),
            Source::Rollout => {
                let path = rollout?.to_path_buf();
                TitleFrom::File(SessionFile { id: own.clone()?, provider: Provider::Codex, path, project: String::new() })
            }
        };
        (self.asking, self.resumed) = (true, false);
        self.tries += 1;
        let sessions = std::iter::once(self.started_as.clone()).chain(own).collect();
        Some(TitleAsk { asker, sessions, from })
    }

    /// What the ask came to: the name to set, while the session is still untitled. A rename, an opt-out, a missing or
    /// signed-out Claude and the last of `TRIES` answers end the asking; anything else waits for the next turn's end.
    pub(super) fn answered(&mut self, titled: Titled) -> Option<String> {
        self.asking = false;
        self.asker.as_ref()?;
        let again = match titled {
            Titled::Name(name) => {
                self.asker = None;
                return Some(name);
            }
            Titled::Aliased | Titled::Held | Titled::Failed(TitleFailure::OptedOut | TitleFailure::Missing | TitleFailure::SignedOut) => {
                false
            }
            Titled::Failed(failure) => {
                if failure != TitleFailure::TooShort {
                    eprintln!("ccm-core: no title for a Codex session: {}", failure.why());
                }
                self.tries < TRIES
            }
        };
        if !again {
            self.asker = None;
        }
        None
    }

    /// Codex named the thread (this host's `thread/name/set`, or a name another client set as it ran).
    pub(super) fn named(&mut self) {
        self.asker = None;
    }
}
