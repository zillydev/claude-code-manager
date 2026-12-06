//! `AgyDriver`: the translator against scripted and recorded ACP lines, and the driver against `scripts/fake-agy-acp`
//! and `ccm-replay` under a temp HOME. Nothing waits on a clock: every wait is for the event itself, bounded by a
//! deadline a passing run never reaches.

mod asks;
mod ccm_replay;
mod driver;
mod probe;
mod replay;
mod steps;
mod translate;

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use ccm_core::agy::AgyDriverFactory;
use ccm_core::driver::{ChatDriver, DriverFactory, DriverInput, DriverSpec};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{BlockKind, ChatEvent, PromptId};
use ccm_domain::session::SessionId;

use crate::NEVER;

const MINTED: &str = "00000000-0000-4000-8000-000000000001";

fn fake() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-agy-acp")
}

fn spec(home: &Path, resume: bool) -> DriverSpec {
    DriverSpec {
        session: SessionId::new(MINTED).unwrap_or_else(|e| panic!("{e}")),
        cwd: home.to_path_buf(),
        resume,
        program: fake(),
        program_args: Vec::new(),
        env: vec![("HOME".into(), home.display().to_string()), ("FAKE_AGY_ACP_LOG".into(), home.join("stdin.jsonl").display().to_string())],
        env_remove: Vec::new(),
        model: None,
        effort: None,
        mode: None,
        ultracode: false,
        title: None,
    }
}

/// A driver over the stand-in with everything it reported so far.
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

    /// Starts the stand-in with `edit` applied to the test spec.
    fn launch(home: tempfile::TempDir, edit: impl FnOnce(&mut DriverSpec)) -> Run {
        let (tx, events) = mpsc::channel();
        let sink = Arc::new(move |event| {
            tx.send(event).ok();
        });
        let mut spec = spec(home.path(), false);
        edit(&mut spec);
        let driver = AgyDriverFactory.start(Provider::Agy, spec, sink).unwrap_or_else(|e| panic!("start: {e}"));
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
        self.input(DriverInput::Prompt { prompt: PromptId(id.into()), text: text.into(), images: Vec::new(), behind });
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

    /// The lines the driver wrote to the stand-in's stdin, as JSON.
    fn written(&self) -> Vec<serde_json::Value> {
        let log = std::fs::read_to_string(self.home.path().join("stdin.jsonl")).unwrap_or_else(|e| panic!("stdin log: {e}"));
        log.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
    }

    fn close(&mut self) -> ccm_domain::backend::chat::HostExit {
        self.driver.close();
        let ChatEvent::Exit { exit } = self.until("Exit", |e| matches!(e, ChatEvent::Exit { .. })) else { panic!("not an Exit") };
        exit
    }
}
