//! A chat on the model service: the translator, the transport's one call at a time and its event stream, and the queue
//! machine as its host. Every step of every part is the test's to order.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

use ccm_core::driver::{DriverInput, DriverSpec, Permissions};
use ccm_core::http::Method;
use ccm_core::opencode::Home;
use ccm_core::opencode::translate::{Mint, Setup, Translator};
use ccm_core::service_driver::{Call, Heard, Say};
use ccm_core::wire::{Output, Wire};
use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage, SendMode};
use ccm_domain::backend::request::{RequestAnswer, RequestCard};
use ccm_domain::machines::queue::{Capabilities, Queue, QueueEffect, QueueInput};
use serde_json::{Value, json};

use super::model::{FOLDER, Power, Service, Step, ours};
use crate::sid;

mod transport;
mod watch;

use transport::Link;
use watch::Watch;

/// The session a `Rig::resumed` goes on with.
pub const RESUMED: &str = "ses_d43dd33bcffeL1SgWUQFwQRoOU";

/// A prompt's id is its number, `p<n>`.
pub fn spec(auto_approve: bool) -> DriverSpec {
    DriverSpec {
        session: sid("minted-by-the-client"),
        cwd: PathBuf::from(FOLDER),
        moved: false,
        resume: false,
        program: PathBuf::from("opencode"),
        program_args: Vec::new(),
        env: Vec::new(),
        env_remove: Vec::new(),
        model: None,
        effort: None,
        mode: None,
        ultracode: None,
        fast: None,
        title: None,
        permissions: Permissions { auto_approve, sandbox: false },
        start_service: false,
        returned: Vec::new(),
    }
}

pub fn setup(spec: DriverSpec) -> Setup {
    let mut n = 0;
    let random = move || {
        n += 1;
        n
    };
    Setup {
        spec,
        environment: BTreeMap::from([("PATH".to_owned(), "/bin".to_owned())]),
        home: Home { db: "/d/opencode.db".into(), data: "/d".into(), state: "/s".into(), config: "/c".into() },
        listed: |_| true,
        mint: Mint::new(random),
    }
}

pub struct Rig {
    pub wire: Translator,
    pub service: Service,
    link: Link,
    says: VecDeque<Say>,
    /// What the transport's call thread is at, and its answer once there is one.
    flight: Option<(Say, Option<Heard>)>,
    start: bool,
    pub said: Vec<Say>,
    pub events: Vec<ChatEvent>,
    /// How many of `events` the host has heard.
    heard: usize,
    pub queue: Queue,
    /// Prompts sent, and those the queue gave back to the box.
    pub sent: usize,
    commands: usize,
    /// Commands that start no turn.
    pub silent: BTreeSet<PromptId>,
    pub returned: Vec<PromptId>,
    pub cards: BTreeMap<String, RequestCard>,
    /// The wire could not go on.
    pub failed: bool,
    /// How many calls got their answer.
    pub served: usize,
    pub watch: Watch,
}

impl Rig {
    pub fn new(spec: DriverSpec) -> Rig {
        Rig::on(Service::new(), spec)
    }

    pub fn on(service: Service, spec: DriverSpec) -> Rig {
        let mut rig = Rig {
            wire: Translator::new(setup(spec)),
            service,
            link: Link::Ended { told: false },
            says: VecDeque::new(),
            flight: None,
            start: false,
            said: Vec::new(),
            events: Vec::new(),
            heard: 0,
            queue: Queue::new(Capabilities::opencode()),
            sent: 0,
            commands: 0,
            silent: BTreeSet::new(),
            returned: Vec::new(),
            cards: BTreeMap::new(),
            failed: false,
            served: 0,
            watch: Watch::default(),
        };
        let first = rig.wire.start();
        rig.take(first);
        rig
    }

    /// A chat whose session is open and idle.
    pub fn opened(spec: DriverSpec) -> Rig {
        let mut rig = Rig::new(spec);
        rig.quiet();
        assert!(rig.wire.live(), "{:?}", rig.events);
        rig
    }

    /// A chat on a session that is there already, run by an earlier host.
    pub fn resumed(spec: DriverSpec) -> Rig {
        let mut service = Service::new();
        service.add_session(RESUMED, None);
        let mut rig = Rig::on(service, DriverSpec { session: sid(RESUMED), resume: true, ..spec });
        rig.quiet();
        rig
    }

    fn take(&mut self, out: Output<Say>) {
        self.failed |= out.fail_start;
        for said in &out.lines {
            self.notice(said);
        }
        self.said.extend(out.lines.iter().cloned());
        self.says.extend(out.lines);
        for event in out.events {
            self.see(&event);
            self.events.push(event);
        }
    }

    fn hear(&mut self, heard: &Heard) {
        if self.failed {
            return;
        }
        match heard {
            Heard::Up { .. } => self.watch.down = false,
            Heard::Down { stopped } => self.watch.down |= stopped,
            _ => {}
        }
        if let Heard::Up { instance, .. } = heard {
            let fresh = self.watch.ups.last().is_none_or(|(run, _)| run.to_string() != *instance);
            // The first run of the service has the session still to open, and one it already knows needs nothing.
            let first = if fresh && !self.watch.ups.is_empty() && self.wire.live() { None } else { Some(true) };
            self.watch.ups.push((self.service.run, first));
        }
        let out = self.wire.hear(heard, self.service.now);
        self.take(out);
    }

    fn give(&mut self, input: DriverInput) {
        if matches!(input, DriverInput::Interrupt { .. }) {
            self.void_reads();
            self.watch.stop();
        }
        match self.wire.input(input.clone(), self.service.now) {
            Ok(out) => self.take(out),
            Err(err) => self.watch.wrong.push(format!("{input:?}: {err}")),
        }
    }

    /// The service starts what waits, as the real one does within 45 ms.
    pub fn wake(&mut self) {
        for id in self.service.sessions.keys().cloned().collect::<Vec<_>>() {
            self.service.wake(&id);
        }
    }

    pub fn tick(&mut self) -> bool {
        let Some(due) = self.wire.due() else { return false };
        if due - self.service.now > 100 {
            self.wake();
        }
        self.service.now = self.service.now.max(due);
        let out = self.wire.tick(self.service.now);
        self.take(out);
        true
    }

    /// The host hears the wire's next event and does what the queue machine says.
    pub fn host(&mut self) -> bool {
        let Some(event) = self.events.get(self.heard).cloned() else { return false };
        self.heard += 1;
        if !self.watch.closing {
            self.apply(QueueInput::Event(event));
        }
        true
    }

    fn apply(&mut self, input: QueueInput) {
        let now = u64::try_from(self.service.now).unwrap_or(0);
        for effect in self.queue.apply(input, now) {
            match effect {
                QueueEffect::Write { prompt, text, images, place } => self.give(DriverInput::Prompt { prompt, text, images, place }),
                QueueEffect::Interrupt { for_prompts, cancel_steers, hold_queue } => {
                    self.give(DriverInput::Interrupt { for_prompts, cancel_steers, hold_queue });
                }
                QueueEffect::ReturnToComposer { prompts, .. } => self.returned.extend(prompts),
                QueueEffect::Announce { .. } => {}
                other @ QueueEffect::Withdraw { .. } => panic!("OpenCode has no queue of its own: {other:?}"),
            }
        }
    }

    pub fn send(&mut self, text: &str, mode: SendMode) -> PromptId {
        self.sent += 1;
        let silent = text.starts_with("/quiet") || text.starts_with("/sub");
        self.commands += usize::from(silent || text.starts_with("/hello"));
        let prompt = PromptId(format!("p{}", self.sent));
        if silent {
            self.silent.insert(prompt.clone());
        }
        let text = format!("{text}{}", if text.starts_with('/') { String::new() } else { format!(" {}", self.sent) });
        self.apply(QueueInput::Submit { prompt: prompt.clone(), text, images: Vec::new(), mode });
        prompt
    }

    /// Another client posts `body` to the session.
    pub fn foreign_call(&mut self, path: &str, body: Value) {
        let path = format!("/api/session/{}{path}", self.root());
        self.service.answer(&Call { id: 0, method: Method::Post, path, body: Some(body) }, false);
    }

    pub fn stop(&mut self) {
        self.apply(QueueInput::Stop);
    }

    pub fn send_now(&mut self) {
        self.apply(QueueInput::SendNow);
    }

    /// Whether the wire took `input`.
    pub fn try_input(&mut self, input: DriverInput) -> bool {
        let out = self.wire.input(input, self.service.now);
        out.map(|out| self.take(out)).is_ok()
    }

    /// Goes on as `quiet` does until `stop` or nothing moves; whether it stopped with a call to see to.
    pub fn flow_until(&mut self, stop: impl Fn(&Rig) -> bool) -> bool {
        loop {
            if stop(self) && (self.flight.is_some() || !self.says.is_empty()) {
                return true;
            }
            if !(self.reply() || self.serve() || self.listen() || self.connect() || self.host()) {
                return false;
            }
        }
    }

    /// Loses the answer to the next call; which it was.
    pub fn lose_next(&mut self, seen: bool) -> Option<Call> {
        let next = self.flight.as_ref().map(|(said, _)| said.clone()).or_else(|| self.says.front().cloned())?;
        self.served += 1;
        let Say::Call(call) = next else { return None };
        self.lose(seen);
        Some(call)
    }

    pub fn sent_commands(&self) -> usize {
        self.commands
    }

    /// Whether the user asked for a compaction.
    pub fn compacted(&self) -> bool {
        self.said.iter().any(|s| matches!(s, Say::Call(c) if c.path.ends_with("/compact")))
    }

    pub fn is_live(&self) -> bool {
        self.wire.live()
    }

    /// What ccm's calls came to in the service: the session's settings, and the prompts it was given, by their text.
    pub fn left_behind(&self) -> Value {
        let s = &self.service.sessions[&self.root()];
        let mut prompts: Vec<String> =
            s.rows.iter().filter(|r| r["type"] == "user" || r["type"] == "compaction").map(|r| r["text"].to_string()).collect();
        // One said again while the stream stays up comes behind what was sent since.
        prompts.sort();
        json!({"model": s.model, "agent": s.agent, "permissions": s.permissions, "prompts": prompts, "waiting": self.waiting()})
    }

    pub fn answer(&mut self, card: &str, answer: RequestAnswer) {
        if let Some(card) = self.cards.get(card).cloned() {
            self.watch.answered.push(card.id.clone());
            self.give(DriverInput::Answer { card, answer });
        }
    }

    /// The host closes the chat; what the wire says then goes out.
    pub fn close(&mut self) {
        self.watch.closing = true;
        let out = self.wire.closing();
        self.take(out);
    }

    /// Lets everything said, answered and heard arrive, and the host act on it, without the service's own work. Time
    /// passes only as `ticks` allows.
    pub fn flow(&mut self, ticks: usize) {
        let mut left = ticks;
        for _ in 0..10_000 {
            let moved = self.reply() || self.serve() || self.listen() || self.connect() || self.host();
            if !moved {
                if left == 0 || self.failed || !self.tick() {
                    return;
                }
                left -= 1;
            }
        }
        panic!("ccm never stops talking: {:?}", &self.said[self.said.len().saturating_sub(12)..]);
    }

    /// `flow` until `ms` have passed or no timer runs.
    pub fn flow_for(&mut self, ms: i64) {
        let until = self.service.now + ms;
        self.quiet();
        while self.service.now < until && self.wire.due().is_some() {
            self.flow(1);
        }
    }

    pub fn quiet(&mut self) {
        self.flow(0);
    }

    /// Runs all that can run by itself to its end: every turn that waits for nobody, and every timer.
    pub fn settle(&mut self) {
        for _ in 0..400 {
            self.quiet();
            let sessions: Vec<String> = self.service.sessions.keys().cloned().collect();
            let mut worked = false;
            for id in sessions {
                for step in [Step::Finish { exit: 0 }, Step::End] {
                    // No step is quicker than ccm hears of the last.
                    worked |= self.service.step(&id, step);
                    self.quiet();
                }
            }
            if !worked {
                self.quiet();
                if self.failed || !self.tick() {
                    return;
                }
            }
        }
        panic!("the chat never settles: {:?}", &self.said[self.said.len().saturating_sub(12)..]);
    }

    /// Everybody answers what is still asked, every job ends and a stopped service is started by a terminal, until
    /// nothing runs.
    pub fn wind_up(&mut self) {
        for _ in 0..100 {
            self.service.private_end(false);
            self.settle();
            if self.service.power == Power::Stopped {
                self.service.start();
                continue;
            }
            let cards: Vec<String> = self.service.cards.iter().map(|c| c.id.clone()).collect();
            let jobs: Vec<String> = self.service.jobs.iter().filter(|j| j.info["kind"] == "shell").map(|j| j.id.clone()).collect();
            if cards.is_empty() && jobs.is_empty() {
                return;
            }
            for card in cards {
                self.service.settle_card(&card, "once", true);
            }
            for job in jobs {
                self.service.end_job(&job, "completed", false);
            }
        }
        panic!("the work never ends");
    }

    /// The outcome of each prompt, by the wire's word.
    pub fn fates(&self) -> BTreeMap<String, Vec<PromptStage>> {
        let mut fates: BTreeMap<String, Vec<PromptStage>> = (1..=self.sent).map(|n| (format!("p{n}"), Vec::new())).collect();
        for event in &self.events {
            if let ChatEvent::Prompt { prompt, stage: stage @ (PromptStage::Completed | PromptStage::Cancelled) } = event {
                fates.entry(prompt.0.clone()).or_default().push(*stage);
            }
        }
        fates
    }

    /// ccm's prompts that wait in the root session's inbox.
    pub fn waiting(&self) -> Vec<String> {
        let inbox = self.service.root().and_then(|r| self.service.sessions.get(&r)).map(|s| s.inbox.clone());
        inbox.into_iter().flatten().filter_map(|i| ours(&i["payload"])).collect()
    }

    pub fn root(&self) -> String {
        self.service.root().unwrap_or_else(|| panic!("no session was made"))
    }
}
