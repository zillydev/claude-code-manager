//! ccm's own transport and translator on the fake service, which plays back what they once asked the real one.

use std::sync::{Arc, mpsc};

use ccm_core::driver::{ChatDriver, DriverFactory, DriverInput, Placement};
use ccm_core::hosts::{Clis, wall_clock};
use ccm_core::opencode::service::Service;
use ccm_core::real::scrubbed;
use ccm_core::service_driver::Reach;
use ccm_core::store::Generating::{Draw, Leave};
use ccm_core::timing::OPENCODE_LOOK;
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, HostPhase, PromptId, PromptStage};
use ccm_domain::machines::host::LiveTurn;
use claude_code_manager_core::store::opencode::testkit::FakeService;

use super::place::{Place, info};
use super::stage::{Stage, said, unsettled};
use crate::NEVER;
use crate::http::Server;

/// A session on a service that plays a recording.
struct Chat {
    driver: Box<dyn ChatDriver>,
    events: mpsc::Receiver<ChatEvent>,
    heard: Vec<ChatEvent>,
    live: LiveTurn,
    stage: Stage,
}

impl Chat {
    fn open(recording: &str) -> Chat {
        let stage = Stage::new(recording);
        let (tx, events) = mpsc::channel();
        let sink = Arc::new(move |event| drop(tx.send(event)));
        let mut spec = stage.place.spec();
        spec.env_remove.extend(scrubbed(std::env::vars().map(|(key, _)| key)));
        let driver = Clis { clock: wall_clock() }.start(Provider::OpenCode, spec, sink).unwrap();
        let mut chat = Chat { driver, events, heard: Vec::new(), live: LiveTurn::new(), stage };
        chat.until("the session is open", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
        chat
    }

    fn until(&mut self, what: &str, mut is: impl FnMut(&ChatEvent) -> bool) {
        loop {
            let event = self.events.recv_timeout(NEVER).unwrap_or_else(|e| panic!("{what}: {e} after {:#?}", self.heard));
            self.live.apply(&event);
            self.heard.push(event);
            if self.heard.last().is_some_and(&mut is) {
                return;
            }
        }
    }

    fn send(&mut self, prompt: &str, text: &str, place: Placement) {
        let prompt = PromptId(prompt.to_owned());
        self.live.sent(prompt.clone(), text.to_owned(), Vec::new(), false);
        self.driver.input(DriverInput::Prompt { prompt, text: text.to_owned(), images: Vec::new(), place }).unwrap();
    }

    /// Whatever ccm does by itself while it hears nothing, the chat stays as it is.
    fn stays(&mut self) {
        while let Ok(event) = self.events.recv_timeout(OPENCODE_LOOK * 3 / 2) {
            let settles = matches!(
                event,
                ChatEvent::TurnEnded { .. } | ChatEvent::Run { .. } | ChatEvent::Prompt { stage: PromptStage::Cancelled, .. }
            );
            assert!(!settles, "{event:?}");
            self.live.apply(&event);
            self.heard.push(event);
        }
    }

    fn hears(&mut self, said: &str) {
        self.until(said, |e| matches!(e, ChatEvent::Delta { text, .. } if text.contains(said)));
    }

    fn turn_ends(&mut self, stopped: bool) {
        self.until("the turn's end", |e| {
            let ChatEvent::TurnEnded { ok, interrupted, .. } = e else { return false };
            assert!(*interrupted == stopped && (*ok || stopped), "{e:?}");
            true
        });
    }

    /// Closes the chat, which must have asked all that was recorded and leave nothing live that is not stored.
    fn close(mut self) -> Vec<String> {
        self.driver.close();
        self.until("the exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
        let stored = self.stage.transcript(Draw);
        assert_eq!(unsettled(&self.live, &stored), Vec::<String>::new());
        self.stage.done();
        said(&stored)
    }
}

#[test]
fn a_recorded_conversation_goes_the_same_way_again_up_to_its_stop() {
    let mut chat = Chat::open("turns");
    let hold = chat.stage.hold("session.tool.success");
    chat.send("p1", "Count to two in the shell", Placement::Turn);
    let mut printed = String::new();
    chat.until("both lines", |e| {
        if let ChatEvent::ToolOutputDelta { text, .. } = e {
            printed.push_str(text);
        }
        printed == "one\ntwo\n"
    });
    assert_eq!(
        said(&chat.stage.transcript(Leave)),
        ["> Count to two in the shell", "Counting."],
        "the call is not stored as done before it is heard of"
    );
    drop(hold);
    chat.turn_ends(false);

    chat.send("p2", "Now count on", Placement::Turn);
    chat.hears("part3");
    chat.send("p3", "And say when you are done", Placement::Steer);
    chat.until("the steer", |e| matches!(e, ChatEvent::Prompt { prompt, stage: PromptStage::Steering } if prompt.0 == "p3"));
    chat.hears("part");
    chat.driver.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: true, hold_queue: false }).unwrap();
    chat.turn_ends(true);
    chat.until("the steer back", |e| matches!(e, ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled } if prompt.0 == "p3"));

    let said = chat.close();
    assert_eq!(said[..4], ["> Count to two in the shell", "Counting.", "shell: Some(\"one\\ntwo\\n\")", "Both came."]);
    assert!(said[4] == "> Now count on" && said[5].starts_with("part0 part1 "), "{said:?}");
}

/// A test holds an event to look at a chat that is sending or stopping, for as long as that takes it.
#[test]
fn a_chat_stays_as_it_is_while_what_it_waits_for_is_held() {
    let mut chat = Chat::open("turns");
    let hold = chat.stage.hold("session.execution.started");
    chat.send("p1", "Count to two in the shell", Placement::Turn);
    hold.reached();
    chat.stays();
    drop(hold);
    chat.turn_ends(false);

    let hold = chat.stage.hold("session.execution.interrupted");
    chat.send("p2", "Now count on", Placement::Turn);
    chat.hears("part3");
    chat.send("p3", "And say when you are done", Placement::Steer);
    chat.until("the steer", |e| matches!(e, ChatEvent::Prompt { prompt, stage: PromptStage::Steering } if prompt.0 == "p3"));
    chat.hears("part");
    chat.driver.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: true, hold_queue: false }).unwrap();
    hold.reached();
    chat.stays();
    drop(hold);
    chat.turn_ends(true);
    chat.until("the steer back", |e| matches!(e, ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled } if prompt.0 == "p3"));
    chat.close();
}

/// A recording made through a tee is of what ccm does without one.
#[test]
fn the_service_behind_a_tee_is_no_other_program() {
    let place = Place::new();
    let real = place.program("serve", false);
    let pid = real.pid();
    let (url, _asked) = Server::answering(move |_| info(pid, "2.6.7"));
    let to = url.strip_prefix("http://").unwrap().parse().unwrap();
    let other = place.program("acp", false);
    let _tee = FakeService::tee(to, "Basic x", &place.root, &place.root.join("out.jsonl")).unwrap();
    let holders = Service::of(&place.spec()).unwrap().holders();
    assert_eq!(holders.iter().map(|holder| holder.pid.unsigned_abs()).collect::<Vec<_>>(), [other.pid()]);
}
