//! A fake driver's start: how its CLI comes up (live, failing at the start) and what it says of itself (`ChatInfo`).

use ccm_domain::Provider;
use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo, HostExit, HostPhase, ModelChoice, RunState, SlashCommand, TurnFailure};

use super::player::Player;
use crate::fake::hooks::LIVE;
use crate::fake::script::Start;

impl Player {
    pub(super) fn start(&mut self) -> bool {
        if self.provider == Provider::Agy {
            self.emit(ChatEvent::Phase { phase: HostPhase::Starting });
        }
        if let Start::ExitAtStart { code, stderr_tail } = self.script.start.clone() {
            if self.provider == Provider::Agy {
                let message = stderr_tail.last().cloned().unwrap_or_else(|| "agy could not open the session".to_owned());
                let failure = TurnFailure {
                    kind: "session_start".into(),
                    status: None,
                    message,
                    resets_at: None,
                    action_url: None,
                    prompts: vec![],
                    texts: Vec::new(),
                    stop_reason: None,
                    limit: None,
                };
                self.emit(ChatEvent::Failure { failure });
            }
            self.emit(ChatEvent::Exit { exit: HostExit { code, stderr_tail, closed: false, at_start: true, during_turn: false } });
            return false;
        }
        if !self.point(LIVE) {
            return false;
        }
        let info = ChatEvent::Info { info: self.info() };
        let (live, settings) = (ChatEvent::Phase { phase: HostPhase::Live }, self.settings_event());
        let events = match self.provider {
            Provider::Claude => vec![live, info, ChatEvent::Run { run: RunState::Idle }, settings],
            Provider::Agy => vec![info, settings, live],
        };
        events.into_iter().for_each(|e| self.emit(e));
        self.emitter.status(|s| s.live = true);
        true
    }

    fn info(&self) -> ChatInfo {
        scripted_info(self.provider, &self.script.version, &self.script.commands, &self.file)
    }
}

/// What a scripted `provider` CLI at `version` says of itself (`commands` in place of its usual few), as a host of the
/// session it names `file` reports it.
pub(super) fn scripted_info(provider: Provider, version: &str, commands: &[SlashCommand], file: &SessionId) -> ChatInfo {
    let model = |id: &str, label: &str, efforts: &[&str], description: &str| ModelChoice {
        id: id.into(),
        label: label.into(),
        efforts: efforts.iter().map(|e| e.to_string()).collect(),
        description: Some(description.to_owned()).filter(|d| !d.is_empty()),
    };
    // Both CLIs' own commands are builtin (Agy's whole ACP list is, as its translator reads it).
    let command = |name: &str, description: &str| SlashCommand {
        name: name.into(),
        description: description.into(),
        argument_hint: None,
        aliases: Vec::new(),
        builtin: true,
    };
    let version = Some(version.to_owned());
    match provider {
        Provider::Claude => ChatInfo {
            provider: Provider::Claude,
            version,
            models: vec![
                model("claude-opus-4-5", "Opus 4.5", &["low", "medium", "high"], "For complex work and everyday tasks"),
                model("claude-sonnet-4-5", "Sonnet 4.5", &["low", "medium", "high"], "Most efficient for simpler tasks"),
                model("claude-haiku-4-5", "Haiku 4.5", &[], "Fastest for quick answers"),
                model("claude-opus-4-1", "Opus 4.1", &["low", "medium", "high", "xhigh", "max"], "The previous Opus"),
                model("claude-sonnet-4", "Sonnet 4", &["low", "medium", "high"], "The previous Sonnet"),
                model("claude-opus-4", "Opus 4", &["low", "medium", "high"], "Kept for older sessions"),
            ],
            commands: if commands.is_empty() {
                vec![command("compact", "Compact the conversation"), command("review", "Review the changes")]
            } else {
                commands.to_vec()
            },
            modes: Vec::new(),
            account: Some("fake@example.com".into()),
            session: None,
        },
        Provider::Agy => ChatInfo {
            provider: Provider::Agy,
            version,
            models: vec![model("gemini-3-pro-high", "Gemini 3 Pro (high)", &[], ""), model("gemini-3-flash", "Gemini 3 Flash", &[], "")],
            commands: vec![command("plan", "Plan before acting")],
            modes: ["default", "accept-edits", "plan"].map(str::to_owned).to_vec(),
            account: None,
            session: Some(file.clone()),
        },
    }
}

/// The id agy's `session/new` gives a conversation `session` started afresh: unlike the client's, and the same on
/// every run.
pub(super) fn minted(session: &SessionId) -> SessionId {
    let id = session.as_str();
    let head = if id.starts_with("a9e") { "b9e" } else { "a9e" };
    SessionId::new(format!("{head}{}", id.get(3..).unwrap_or_default())).unwrap_or_else(|_| session.clone())
}
