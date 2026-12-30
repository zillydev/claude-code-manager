//! One session's host-side state: its machines (queue, request lock, the backend's live fold, the activity clock), what
//! its CLI last said and how its last host ended, and the driver while one runs. A snapshot for a window attaching
//! mid-turn, or showing the session after its host is gone, is built from it.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use ccm_domain::backend::chat::{
    Activity, Applied, ChatEvent, ChatInfo, ChatSnapshot, HeldPrompt, HostExit, HostPhase, PromptId, RunState, TurnFailure,
};
use ccm_domain::machines::host::{LiveTurn, TurnClock};
use ccm_domain::machines::queue::{Capabilities, Pending, Queue, WAITING_TASKS};
use ccm_domain::machines::request::{LockInput, RequestLock};
use ccm_domain::session::{Provider, SessionState};

use super::launch::Wants;
use crate::driver::ChatDriver;
use crate::session_lock::SessionLock;

pub(super) struct Session {
    pub(super) remote: Option<super::remote::Remote>,
    pub(super) provider: Provider,
    pub(super) cwd: PathBuf,
    /// `cwd` is not the folder the session was recorded in, which is gone.
    pub(super) moved: bool,
    pub(super) queue: Queue,
    pub(super) lock: RequestLock,
    /// The current turn as the CLI streamed it, for snapshots; reset when the turn ends (the file holds it then).
    pub(super) live: LiveTurn,
    /// The file's uuid for each of the current turn's prompts `PromptSettled` named (Agy's user steps), for snapshots:
    /// `live` holds no prompts to carry them.
    pub(super) named: Vec<(PromptId, String)>,
    pub(super) waiting_since_ms: Option<i64>,
    pub(super) run: RunState,
    pub(super) activity: Activity,
    /// The driver's last row before the host stamped it: a re-stamp starts from it, since a stamped row's
    /// `background` already counts detached work that may since have ended.
    pub(super) step: Activity,
    /// The host's half of the activity row.
    pub(super) clock: TurnClock,
    pub(super) failure: Option<TurnFailure>,
    /// How the last host ended and how many prompts its end handed back, until the next turn runs.
    pub(super) exit: Option<HostExit>,
    pub(super) returned: u32,
    /// The prompts `pending.json` holds for this session: those the queue has and the CLI never took.
    pub(super) pended: BTreeSet<PromptId>,
    /// The withdrawable prompts and the count still to run as turns that the windows were last told.
    pub(super) withdrawable: (Vec<PromptId>, u32),
    pub(super) settings: Applied,
    pub(super) info: Option<ChatInfo>,
    /// Model, effort, mode and ultracode chosen before a host runs, applied when it starts.
    pub(super) wants: Wants,
    /// The CLI's driver while it runs; taken when the host is closed, dropped when it exits. Shared only to call
    /// `sync_before_disk_delta` off the lock.
    pub(super) driver: Option<Arc<dyn ChatDriver>>,
    /// A closed host's driver, by generation, until its `Exit`: the file it still writes is synced against it
    /// (`Hosts::before_disk_delta`), but it takes no input.
    pub(super) closing: Option<(u64, Arc<dyn ChatDriver>)>,
    /// The handed-back prompts the running host's CLI was told (`DriverSpec::returned`), until it ends.
    pub(super) told: Vec<PromptId>,
    /// The session's lock while its CLI runs (`Launch::locks`), let go once the host has exited.
    pub(super) held: Option<SessionLock>,
    /// Variables the next start adds to the CLI's environment (the session that spawned it, for a run tree).
    pub(super) env: Vec<(String, String)>,
}

impl Session {
    pub(super) fn new(provider: Provider, cwd: PathBuf) -> Session {
        Session {
            remote: None,
            provider,
            cwd,
            moved: false,
            queue: Queue::new(Capabilities::for_provider(provider, None)),
            lock: RequestLock::new(),
            live: LiveTurn::new(),
            named: Vec::new(),
            waiting_since_ms: None,
            run: RunState::Idle,
            activity: Activity::default(),
            step: Activity::default(),
            clock: TurnClock::new(),
            failure: None,
            exit: None,
            returned: 0,
            pended: BTreeSet::new(),
            withdrawable: (Vec::new(), 0),
            settings: Applied::default(),
            info: None,
            wants: Wants::default(),
            driver: None,
            closing: None,
            told: Vec::new(),
            held: None,
            env: Vec::new(),
        }
    }

    pub(super) fn fold(&mut self, event: &ChatEvent) -> Option<LockInput> {
        self.live.apply(event);
        match event {
            ChatEvent::Info { info } => {
                self.info = Some(info.clone());
                None
            }
            ChatEvent::Settings(applied) => {
                // The CLI's word on ultracode or fast is what the next start restores.
                if let Some(on) = applied.ultracode {
                    self.wants.ultracode = Some(on);
                }
                if let Some(on) = applied.fast
                    && (on || self.wants.fast.is_some())
                {
                    self.wants.fast = Some(on);
                }
                if self.provider.keeps_settings() {
                    let Applied { model, effort, mode, .. } = applied.clone();
                    (self.wants.model, self.wants.effort, self.wants.mode) = (model, effort, mode);
                }
                self.settings = applied.clone();
                None
            }
            ChatEvent::Run { run } => {
                if *run == RunState::Running && self.run == RunState::Idle {
                    (self.failure, self.exit, self.returned) = (None, None, 0);
                }
                self.run = *run;
                None
            }
            ChatEvent::Activity { activity } => {
                self.activity = activity.clone();
                None
            }
            ChatEvent::Failure { failure } => {
                self.failure = Some(failure.clone());
                None
            }
            ChatEvent::TurnEnded { .. } | ChatEvent::Detached { active: false } => {
                self.end_turn();
                None
            }
            ChatEvent::PromptSettled { prompt, uuid } => {
                self.named.push((prompt.clone(), uuid.clone()));
                None
            }
            ChatEvent::Request { card } => Some(LockInput::Arrived(card.clone())),
            ChatEvent::RequestCancelled { request } => Some(LockInput::Cancelled { request: request.clone() }),
            ChatEvent::RequestSettled { request, ok, error } => {
                Some(LockInput::Settled { request: request.clone(), ok: *ok, error: error.clone() })
            }
            ChatEvent::Exit { exit } => {
                self.exit = Some(exit.clone());
                Some(LockInput::HostExited)
            }
            _ => None,
        }
    }

    /// Generation `host` is gone: what only that host knew goes with it.
    pub(super) fn host_ended(&mut self, host: u64) {
        self.closing = self.closing.take().filter(|(generation, _)| *generation != host);
        if self.provider.keeps_settings() && self.exit.as_ref().is_some_and(|exit| !exit.at_start) {
            // The session keeps them itself, so its next start leaves what a terminal switched meanwhile.
            (self.wants.model, self.wants.effort, self.wants.mode) = (None, None, None);
        }
        self.end_turn();
        self.run = RunState::Idle;
        self.waiting_since_ms = None;
        self.activity = Activity::default();
        self.step = Activity::default();
        self.clock = TurnClock::new();
        self.remote = None;
        self.driver = None;
        self.held = None;
    }

    /// The file holds the turn (or Agy's detached stretch): a snapshot from now on starts after it.
    pub(super) fn end_turn(&mut self) {
        self.live = LiveTurn::new();
        self.named.clear();
    }

    /// What the session list and the close guard read: `AwaitingInput` while a card pends or an answer is in flight,
    /// `Running` from the first prompt through a foreground turn, and `Background` while only background tasks or
    /// detached work run on (since they die with the CLI).
    pub(super) fn state(&self) -> SessionState {
        if let Some(remote) = &self.remote {
            return remote.state;
        }
        match self.run {
            _ if !self.lock.may_close_idle() => SessionState::AwaitingInput,
            RunState::RequiresAction => SessionState::AwaitingInput,
            RunState::Running if self.activity.label.as_deref() == Some(WAITING_TASKS) => SessionState::Background,
            RunState::Running => SessionState::Running,
            RunState::Idle if self.queue.turn_active() => SessionState::Running,
            RunState::Idle if self.activity.background > 0 => SessionState::Background,
            RunState::Idle => SessionState::Idle,
        }
    }

    pub(super) fn timed_state(&mut self, clock: &super::Clock) -> (SessionState, Option<i64>) {
        let state = self.state();
        if state == SessionState::AwaitingInput {
            self.waiting_since_ms.get_or_insert_with(|| clock());
        } else {
            self.waiting_since_ms = None;
        }
        (state, self.waiting_since_ms)
    }

    /// Whether nothing runs, waits or is asked, so ending the host loses nothing.
    pub(super) fn rests(&self) -> bool {
        !self.state().is_busy() && self.queue.prompts().is_empty()
    }

    /// Whether the user is asked something: Close without `force` is refused then.
    pub(super) fn awaits_user(&self) -> bool {
        self.state() == SessionState::AwaitingInput
    }

    /// The waiting prompts' texts, by id, for a failure's Edit: the queue's, else the live turn's.
    pub(super) fn texts(&self, prompts: &[PromptId]) -> Vec<String> {
        let queued = |id: &PromptId| self.queue.prompts().iter().find(|p| p.id == *id).map(|p| p.text.clone());
        let live = |id: &PromptId| self.live.prompts().iter().find(|p| p.prompt == *id).map(|p| p.text.clone());
        prompts.iter().filter_map(|id| queued(id).or_else(|| live(id))).collect()
    }

    /// `cached` is the provider's info, answered when the session has none of its own.
    pub(super) fn snapshot(&self, phase: HostPhase, cached: Option<&ChatInfo>) -> ChatSnapshot {
        let held = |p: &Pending| {
            let (prompt, text, images) = (p.id.clone(), p.text.clone(), p.images.clone());
            Some(HeldPrompt { prompt, text, images, stage: self.queue.shown(p)? })
        };
        let prompts: Vec<_> = self.queue.prompts().iter().filter_map(held).collect();
        let mut stream = stream(&self.live);
        let names = self.named.iter().filter(|(id, _)| prompts.iter().any(|p| p.prompt == *id));
        stream.extend(names.map(|(prompt, uuid)| ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: uuid.clone() }));
        ChatSnapshot {
            phase,
            run: self.run,
            prompts,
            requests: self.lock.cards().map(|(card, _)| card.clone()).collect(),
            stream,
            activity: self.activity.clone(),
            failure: self.failure.clone(),
            settings: self.settings.clone(),
            info: self.info.clone().or_else(|| cached.cloned()),
            exit: self.exit.clone(),
            returned: self.returned,
            withdrawable: self.queue.withdrawable(),
        }
    }
}

/// The live turn replayed compactly: each block's start, its whole text as one delta, its stop and settle, then the
/// command outputs.
fn stream(live: &LiveTurn) -> Vec<ChatEvent> {
    let mut out = Vec::new();
    let mut message: Option<&str> = None;
    for b in live.blocks() {
        if message != Some(b.message_id.as_str()) {
            message = Some(b.message_id.as_str());
            out.push(ChatEvent::StreamStart {
                message_id: b.message_id.clone(),
                model: b.model.clone(),
                effort: b.effort.clone(),
                prompts: Vec::new(),
                settles_each: b.settles_each,
            });
        }
        let (message_id, index) = (b.message_id.clone(), b.index);
        let (tool_name, tool_id) = (b.tool_name.clone(), b.tool_id.clone());
        out.push(ChatEvent::BlockStart { message_id: message_id.clone(), index, block: b.kind, tool_name, tool_id });
        if !b.text.is_empty() {
            out.push(ChatEvent::Delta { message_id: message_id.clone(), index, text: b.text.clone() });
        }
        if b.done {
            out.push(ChatEvent::BlockStop { message_id: message_id.clone(), index });
        }
        if let Some(result) = &b.result {
            out.push(ChatEvent::ToolOutput { result: (**result).clone() });
        }
        if let Some(uuid) = &b.uuid {
            out.push(ChatEvent::Settled { message_id, index, uuid: uuid.clone() });
        }
    }
    out.extend(live.outputs().iter().map(|o| ChatEvent::CommandOutput { uuid: o.uuid.clone(), text: o.text.clone() }));
    out
}

#[cfg(test)]
mod tests {
    use ccm_domain::backend::request::{Permission, PermissionKind, PermissionOption, RequestBody, RequestCard, RequestSource};
    use ccm_domain::machines::request::LockInput;

    use super::*;

    #[test]
    fn a_window_attaching_after_input_stop_sees_one_complete_result() {
        use ccm_domain::backend::chat::BlockKind;
        use ccm_domain::backend::transcript::ToolResult;
        let mut session = Session::new(Provider::Codex, PathBuf::from("/work"));
        for event in [
            ChatEvent::StreamStart { message_id: "m".into(), model: None, effort: None, prompts: vec![], settles_each: true },
            ChatEvent::BlockStart {
                message_id: "m".into(),
                index: 0,
                block: BlockKind::ToolUse,
                tool_id: Some("cmd".into()),
                tool_name: Some("exec_command".into()),
            },
            ChatEvent::BlockStop { message_id: "m".into(), index: 0 },
            ChatEvent::ToolOutputDelta { tool_id: "cmd".into(), text: "partial".into() },
            ChatEvent::ToolOutput { result: ToolResult::text("cmd", "complete", true) },
            ChatEvent::Settled { message_id: "m".into(), index: 0, uuid: "cmd".into() },
        ] {
            session.live.apply(&event);
        }
        let restored = LiveTurn::from_snapshot(&session.snapshot(HostPhase::Live, None));
        assert_eq!(restored.blocks(), session.live.blocks(), "reattaching must replay the final output with the call");
    }

    fn card() -> RequestCard {
        let allow = PermissionOption { id: "allow".into(), label: "Allow".into(), kind: PermissionKind::AllowOnce, warning: None };
        let body = Permission {
            tool: "Bash".into(),
            summary: "ls".into(),
            input_json: "{}".into(),
            reason: None,
            default_deny: false,
            options: vec![allow],
        };
        RequestCard::new("r1", RequestSource::ClaudePermission, RequestBody::Permission(body), None)
    }

    #[test]
    fn background_work_keeps_an_idle_cli_in_background_until_it_ends_or_the_host_does() {
        let mut s = Session::new(Provider::Claude, PathBuf::from("/work"));
        s.activity.background = 1;
        assert_eq!(s.state(), SessionState::Background, "the turn ended but a background task runs on");
        s.activity.background = 0;
        assert_eq!(s.state(), SessionState::Idle, "the set emptied");

        s.run = RunState::Running;
        s.activity.label = Some(WAITING_TASKS.into());
        assert_eq!(s.state(), SessionState::Background, "agy waiting on background tasks reports background");
        s.activity.label = Some("thinking".into());
        assert_eq!(s.state(), SessionState::Running, "foreground work reports running");
        s.run = RunState::Idle;

        s.activity.background = 2;
        s.lock.step(LockInput::Arrived(card()));
        assert_eq!(s.state(), SessionState::AwaitingInput, "a pending card outranks background work");
        s.run = RunState::RequiresAction;
        assert_eq!(s.state(), SessionState::AwaitingInput);

        s.lock = RequestLock::new();
        s.host_ended(1);
        assert_eq!(s.state(), SessionState::Idle, "a dead host's tasks died with it");
    }
}
