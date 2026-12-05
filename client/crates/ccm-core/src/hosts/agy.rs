//! What only the hosts layer can do for Agy, since it alone sees both the wire and the session's database: name each
//! prompt by its user step, on the wire's reads or a view tail's, and settle live blocks on the answering steps as agy
//! writes them (its file holds neither a prompt's id nor an API message id), classify a turn once it ends (agy reports
//! upstream errors as `end_turn`, and a `refusal`'s reset time is only in its error step), and follow the session to
//! the id agy's `session/new` minted.

use std::collections::VecDeque;

use ccm_domain::Event;
use ccm_domain::backend::chat::{AgyStep, ChatEvent, PromptId, PromptStage, TurnFailure};
use ccm_domain::machines::focus::RouterInput;
use ccm_domain::machines::host::classify_agy_turn;
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::agy::agy_step_uuid;

use super::session::Session;
use super::step::Step;
use crate::agy::steps;
use crate::util::now_ms;

/// An Agy host's reading of its session's steps, for the host's life: agy writes them as it works, so each is matched
/// to what the wire showed as soon as it is read.
#[derive(Clone, Debug, Default)]
pub(super) struct AgySteps {
    /// `read` is taken: the host's first prompt took it just before it was written.
    begun: bool,
    /// The newest step read (`None`: no step before the host's first prompt).
    read: Option<i64>,
    /// Prompts the CLI took that no user step names yet, oldest first.
    unnamed: VecDeque<PromptId>,
    /// User steps no prompt took yet, `(idx, uuid)`, oldest first.
    users: VecDeque<(i64, String)>,
    /// The turn the CLI runs, from its first prompt's `Started` to its `TurnEnded`.
    turn: Option<AgyTurn>,
    /// The newest answering step since the running turn or detached stretch began.
    answer: Option<String>,
    /// The failure the CLI reported for the running turn, which its steps may say more about.
    failure: Option<TurnFailure>,
}

#[derive(Clone, Debug)]
struct AgyTurn {
    /// The newest step before the turn's first prompt was written.
    baseline: Option<i64>,
    prompts: Vec<PromptId>,
    /// The newest user step a prompt of this turn took: a steer agy folded into it shares it.
    last_user: Option<String>,
}

/// What an event asks of the steps: nothing, a read, a read that ends the turn or stretch (every block settles), or a
/// view's tail read the database (only prompts are named).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    No,
    Some,
    Ending,
    Names,
}

impl Step<'_> {
    /// A prompt is about to be written: the host's first takes the step baseline, so every later step is this host's.
    pub(super) fn agy_written(&mut self, session: &SessionId) {
        let db = self.st.launch.agy_db(session);
        let Some(s) = agy_session(&mut self.st.sessions, session).filter(|s| !s.agy.begun) else { return };
        // A fresh conversation has no database yet: every step it gets is this host's.
        match if db.is_file() { steps::baseline(&db) } else { Ok(None) } {
            Ok(read) => (s.agy.begun, s.agy.read) = (true, read),
            Err(err) => eprintln!("ccm-core: reading agy's step baseline for {session}: {err}"),
        }
    }

    /// An Agy driver's event. Before it reaches a window, the steps agy wrote so far name the prompts and settle the
    /// blocks they hold, so neither draws twice once the file shows them; a turn's failure waits for its steps.
    pub(super) fn agy_event(&mut self, session: &SessionId, host: u64, event: ChatEvent) {
        let Some(s) = agy_session(&mut self.st.sessions, session) else { return self.observe(session, host, event) };
        let a = &mut s.agy;
        let read = match &event {
            ChatEvent::Prompt { prompt, stage: stage @ (PromptStage::Started | PromptStage::Steered) } => {
                if *stage == PromptStage::Started || a.turn.is_none() {
                    let baseline = a.users.front().map(|(idx, _)| idx - 1).or(a.read);
                    a.turn = Some(AgyTurn { baseline, prompts: Vec::new(), last_user: None });
                    (a.answer, a.failure) = (None, None);
                }
                a.turn.iter_mut().for_each(|t| t.prompts.push(prompt.clone()));
                a.unnamed.push_back(prompt.clone());
                Read::Some
            }
            ChatEvent::Failure { failure } if a.turn.is_some() => {
                a.failure = Some(failure.clone());
                return;
            }
            ChatEvent::Detached { active: true } => {
                a.answer = None;
                Read::No
            }
            ChatEvent::BlockStart { .. } | ChatEvent::BlockStop { .. } | ChatEvent::ToolDone { .. } => Read::Some,
            ChatEvent::TurnEnded { .. } | ChatEvent::Exit { .. } | ChatEvent::Detached { active: false } => Read::Ending,
            _ => Read::No,
        };
        if read != Read::No {
            self.agy_read(session, host, read);
        }
        let failure = match &event {
            ChatEvent::TurnEnded { interrupted, .. } => self.agy_turn_ended(session, *interrupted),
            ChatEvent::Exit { .. } => {
                // Nothing follows an exit: what the CLI said of the turn goes out first.
                let failure = agy_session(&mut self.st.sessions, session).and_then(|s| s.agy.failure.take());
                if let Some(failure) = failure {
                    self.observe(session, host, ChatEvent::Failure { failure });
                }
                None
            }
            _ => None,
        };
        self.observe(session, host, event);
        if let Some(failure) = failure {
            self.observe(session, host, ChatEvent::Failure { failure });
        }
    }

    /// A view's tail read `session`'s database: the user steps agy wrote since the last read name their prompts now, so
    /// a window hears each name before the delta that draws its step.
    pub(super) fn agy_steps_written(&mut self, session: &SessionId) {
        let Some(host) = self.st.registry.slot(session).map(|s| s.host) else { return };
        let waiting = agy_session(&mut self.st.sessions, session).is_some_and(|s| s.agy.begun && !s.agy.unnamed.is_empty());
        if waiting {
            self.agy_read(session, host, Read::Names);
        }
    }

    /// Reads the steps agy added: user steps name the prompts it took, in order, and a new answering step settles the
    /// finished blocks before it. At the end of a turn or detached stretch every live block settles, and a turn's
    /// prompt with no user step of its own (a steer agy folded in) shares the turn's. `Read::Names` stops at the first
    /// answering step, which the next wire event's read still finds fresh, so blocks settle as they would without it.
    fn agy_read(&mut self, session: &SessionId, host: u64, read: Read) {
        let ending = read == Read::Ending;
        let db = self.st.launch.agy_db(session);
        let Ok(cid) = uuid::Uuid::parse_str(session.as_str()) else { return };
        let Some(s) = agy_session(&mut self.st.sessions, session).filter(|s| s.agy.begun) else { return };
        let rows = steps_after(&db, s.agy.read).unwrap_or_else(|err| {
            eprintln!("ccm-core: reading agy's steps for {session}: {err}");
            Vec::new()
        });
        let uuid_of = |s: &AgyStep| agy_step_uuid(cid, u64::try_from(s.idx).unwrap_or_default()).to_string();
        let a = &mut s.agy;
        let mut fresh = false;
        for row in &rows {
            // None of these holds a block of the model's answer.
            let answers =
                !matches!(row.step_type, AgyStep::USER_INPUT | AgyStep::ERROR_MESSAGE | AgyStep::CHECKPOINT | AgyStep::SYSTEM_MESSAGE);
            if answers && read == Read::Names {
                break;
            }
            a.read = a.read.max(Some(row.idx));
            if row.step_type == AgyStep::USER_INPUT {
                a.users.push_back((row.idx, uuid_of(row)));
            } else if answers {
                (a.answer, fresh) = (Some(uuid_of(row)), true);
            }
        }
        let mut settles = Vec::new();
        let named = a.users.len().min(a.unnamed.len());
        for ((_, uuid), prompt) in a.users.drain(..named).zip(a.unnamed.drain(..named)) {
            a.turn.iter_mut().filter(|t| t.prompts.contains(&prompt)).for_each(|t| t.last_user = Some(uuid.clone()));
            settles.push(ChatEvent::PromptSettled { prompt, uuid });
        }
        if let Some(turn) = a.turn.as_ref().filter(|_| ending) {
            for prompt in turn.prompts.iter().filter(|p| a.unnamed.contains(p)) {
                if let Some(uuid) = &turn.last_user {
                    settles.push(ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: uuid.clone() });
                }
            }
            // A prompt of an ended turn with no user step never gets one: the next turn's is not its.
            a.unnamed.retain(|p| !turn.prompts.contains(p));
        }
        if let Some(answer) = a.answer.clone().filter(|_| fresh || ending) {
            for b in s.live.blocks().iter().filter(|b| b.uuid.is_none() && (b.done || ending)) {
                settles.push(ChatEvent::Settled { message_id: b.message_id.clone(), index: b.index, uuid: answer.clone() });
            }
        }
        if ending {
            s.agy.answer = None;
        }
        for event in settles {
            self.observe(session, host, event);
        }
    }

    /// The turn's prompt RPC replied: the failure its last step shows, read with the stop reason the CLI's own failure
    /// stands for, else what the CLI reported. A stopped turn failed at nothing.
    fn agy_turn_ended(&mut self, session: &SessionId, interrupted: bool) -> Option<TurnFailure> {
        let db = self.st.launch.agy_db(session);
        let a = &mut agy_session(&mut self.st.sessions, session)?.agy;
        let (turn, reported) = (a.turn.take()?, a.failure.take());
        if interrupted || !a.begun {
            return reported;
        }
        let rows = steps_after(&db, turn.baseline).unwrap_or_else(|err| {
            eprintln!("ccm-core: reading agy's steps for {session}: {err}");
            Vec::new()
        });
        let stop = if reported.as_ref().is_some_and(|f| f.kind == TurnFailure::QUOTA_EXHAUSTED) { "refusal" } else { "end_turn" };
        let Some(mut failure) = classify_agy_turn(turn.baseline.unwrap_or(-1), &rows, stop, now_ms()) else { return reported };
        failure.prompts = reported.map(|r| r.prompts).filter(|p| !p.is_empty()).unwrap_or(turn.prompts);
        Some(failure)
    }

    /// agy named the session `to` when it opened: every per-session state moves there, and the windows hear it.
    pub(super) fn rekey(&mut self, from: &SessionId, to: &SessionId, host: u64) {
        if self.st.sessions.contains_key(to) || !self.st.registry.rekey(from, to) {
            return;
        }
        if let Some(s) = self.st.sessions.remove(from) {
            self.st.sessions.insert(to.clone(), s);
        }
        if let Err(err) = self.inner.stores.pending.rekey(from, to) {
            self.emit(Event::Failed { what: "keep pending prompts".into(), error: err.to_string() });
        }
        if let Some(entry) = self.st.catalog.remove(from) {
            self.st.catalog.insert(to.clone(), entry);
        }
        if self.st.minted.remove(from) {
            self.st.minted.insert(to.clone());
        }
        self.st.generations.insert(host, to.clone());
        let owner = self.st.router.host_owner(from).cloned();
        self.router(RouterInput::HostEnded { session: from.clone() });
        if let Some(owner) = owner {
            self.router(RouterInput::HostStarted { session: to.clone(), owner });
        }
        self.emit(Event::SessionRekeyed { from: from.clone(), to: to.clone() });
    }
}

fn agy_session<'s>(sessions: &'s mut std::collections::BTreeMap<SessionId, Session>, session: &SessionId) -> Option<&'s mut Session> {
    sessions.get_mut(session).filter(|s| s.provider == Provider::Agy)
}

/// The rows after `baseline`; a database agy has not created yet holds none.
fn steps_after(db: &std::path::Path, baseline: Option<i64>) -> Result<Vec<AgyStep>, String> {
    if !db.is_file() {
        return Ok(Vec::new());
    }
    steps::steps_after(db, baseline)
}
