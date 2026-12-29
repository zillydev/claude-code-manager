//! `AgyDriver`: the translator against scripted and recorded ACP lines, and the driver against `ccm-replay` playing
//! agy 1.5.22's recordings (`tests/fixtures/agy-wire/`) under a temp HOME. Nothing waits on a clock: every wait is for
//! the event itself, bounded by a deadline a passing run never reaches.

mod asks;
mod ccm_replay;
mod driver;
mod models;
mod probe;
mod replay;
mod retry;
mod steps;
mod translate;

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use ccm_core::driver::{ChatDriver, DriverFactory, DriverInput, DriverSpec, Placement};
use ccm_core::hosts::{Clis, wall_clock};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{BlockKind, ChatEvent, PromptId};
use ccm_domain::session::SessionId;

use crate::NEVER;
use crate::cli::{agy_trace, path, replay};

const MINTED: &str = "00000000-0000-4000-8000-000000000001";
/// The session agy 1.5.27 minted in `acp-resume-1.5.27` and its second process resumed.
const RESUMED: &str = "b67c16a2-e01e-41c7-8e77-fa0112025440";

/// A replay of `trace` under `home` with `flags`, logging its stdin to `home/stdin.jsonl`.
fn replay_args(trace: &str, home: &Path, flags: &[&str]) -> Vec<String> {
    let log = path(&home.join("stdin.jsonl"));
    [agy_trace(trace), "--log".into(), log].into_iter().chain(flags.iter().map(|f| (*f).to_owned())).collect()
}

/// A fresh session's spec for a replay of `acp-session` under `home`.
fn spec(home: &Path, resume: bool) -> DriverSpec {
    DriverSpec {
        session: SessionId::new(MINTED).unwrap_or_else(|e| panic!("{e}")),
        cwd: home.to_path_buf(),
        moved: false,
        resume,
        program: PathBuf::from(replay()),
        program_args: replay_args("acp-session", home, &[]),
        env: vec![("HOME".into(), home.display().to_string())],
        env_remove: Vec::new(),
        model: None,
        effort: None,
        mode: None,
        ultracode: None,
        fast: None,
        title: None,
        permissions: Default::default(),
        start_service: false,
        returned: Vec::new(),
    }
}

/// A driver over a replay with everything it reported so far.
struct Run {
    driver: Box<dyn ChatDriver>,
    events: mpsc::Receiver<ChatEvent>,
    seen: Vec<ChatEvent>,
    home: tempfile::TempDir,
}

impl Run {
    fn start() -> Run {
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        Run::start_with(home, false)
    }

    fn start_with(home: tempfile::TempDir, resume: bool) -> Run {
        Run::launch(home, |spec| spec.resume = resume)
    }

    /// A replay of `trace` with `flags` ahead of the driver's arguments.
    fn replay(trace: &str, flags: &[&str]) -> Run {
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let args = replay_args(trace, home.path(), flags);
        Run::launch(home, |spec| spec.program_args = args)
    }

    /// Starts the replay with `edit` applied to the test spec.
    fn launch(home: tempfile::TempDir, edit: impl FnOnce(&mut DriverSpec)) -> Run {
        let (tx, events) = mpsc::channel();
        let sink = Arc::new(move |event| {
            tx.send(event).ok();
        });
        let mut spec = spec(home.path(), false);
        edit(&mut spec);
        let driver = Clis { clock: wall_clock() }.start(Provider::Agy, spec, sink).unwrap_or_else(|e| panic!("start: {e}"));
        Run { driver, events, seen: Vec::new(), home }
    }

    /// Collects events until one matches, and returns it.
    fn until(&mut self, what: &str, pred: impl Fn(&ChatEvent) -> bool) -> ChatEvent {
        loop {
            let event = self.events.recv_timeout(NEVER).unwrap_or_else(|e| panic!("waiting for {what}: {e}; saw {:#?}", self.seen));
            self.seen.push(event.clone());
            if pred(&event) {
                return event;
            }
        }
    }

    fn input(&mut self, input: DriverInput) {
        self.driver.input(input).unwrap_or_else(|e| panic!("input: {e}"));
    }

    fn prompt(&mut self, id: &str, text: &str, behind: bool) {
        let place = if behind { Placement::Steer } else { Placement::Turn };
        self.input(DriverInput::Prompt { prompt: PromptId(id.into()), text: text.into(), images: Vec::new(), place });
    }

    fn turn_ended(&mut self) -> ChatEvent {
        self.until("the turn's end", |e| matches!(e, ChatEvent::TurnEnded { .. }))
    }

    /// Every text and thinking delta so far, joined; a tool block's delta is its input.
    fn text(&self) -> String {
        let mut tools = Vec::new();
        let mut text = String::new();
        for event in &self.seen {
            match event {
                ChatEvent::BlockStart { message_id, index, block: BlockKind::ToolUse, .. } => tools.push((message_id, index)),
                ChatEvent::Delta { message_id, index, text: t } if !tools.contains(&(message_id, index)) => text.push_str(t),
                _ => {}
            }
        }
        text
    }

    fn count(&self, pred: impl Fn(&ChatEvent) -> bool) -> usize {
        self.seen.iter().filter(|e| pred(e)).count()
    }

    fn position(&self, what: &str, pred: impl Fn(&ChatEvent) -> bool) -> usize {
        self.seen.iter().position(pred).unwrap_or_else(|| panic!("no {what} in {:#?}", self.seen))
    }

    /// The lines the driver wrote to the replay's stdin once one is a line `done` accepts.
    fn written_until(&self, what: &str, done: impl Fn(&serde_json::Value) -> bool) -> Vec<serde_json::Value> {
        crate::cli::logged_until(&self.home.path().join("stdin.jsonl"), what, done)
    }

    fn close(&mut self) -> ccm_domain::backend::chat::HostExit {
        self.driver.close();
        let ChatEvent::Exit { exit } = self.until("Exit", |e| matches!(e, ChatEvent::Exit { .. })) else { panic!("not an Exit") };
        exit
    }
}
