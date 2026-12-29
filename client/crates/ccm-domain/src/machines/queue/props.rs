//! Random interleavings of user inputs in every send mode and CLI events, for Claude, for Agy before and from 1.5.0,
//! for Codex with and without `thread/queue/*` and for OpenCode, through `Queue::apply`, against a model CLI that only
//! ever speaks of prompts it was written. Every invariant is checked after every step. The model Agy holds what it is
//! written until its session opens, and works detached or asks on a card with no prompt RPC open, so a Stop there gets
//! no `TurnEnded`. The model Claude cancels the steers it holds on an interrupt that asks it to. The model Codex queues
//! a queue row, steers a steer into the running turn, starts a row as a turn of its own (its queue draining), cancels
//! one a withdraw took off its queue, drops a steer a stopped turn never showed, and may say mid-run that it has no
//! queue. The model OpenCode runs turns other clients started, gives back on a Stop whatever it has not taken, and may
//! let go of a waiting prompt with no turn to end.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;

use super::*;
use crate::backend::chat::{Activity, ChatInfo, HostExit, ImageAttachment, PromptStage, RunState, SendMode};

mod checks;
mod cli;

#[derive(Clone, Copy, Debug)]
enum Cli {
    Claude,
    /// Agy with this version in its `Info` (`None`: no `Info` heard), and whether that version steers.
    Agy(Option<&'static str>, bool),
    /// Codex, and whether it has `thread/queue/*` from the start.
    Codex(bool),
    OpenCode,
}

#[derive(Clone, Debug)]
enum Op {
    Submit {
        blank: bool,
        mode: SendMode,
    },
    /// More prompts in a row than a Stop names.
    Flood,
    SendNow,
    Withdraw(usize),
    Stop,
    Edit(usize),
    Close,
    Quit,
    /// The CLI says it holds the n-th prompt written and not yet heard of (Claude says it of every prompt it reads):
    /// `Steering` for a steer, else `Queued`.
    CliQueue(usize),
    /// The CLI starts (or Agy steers in) the n-th waiting prompt.
    CliStart(usize),
    /// The CLI takes every waiting prompt into the turn at once (Claude at a tool's end, or merged at a turn's start).
    CliTakeAll,
    /// Claude puts a started steer back in its queue.
    CliPutBack(usize),
    /// Claude cancels the n-th prompt it holds (a withdraw's answer, a failed turn); Agy cancels only at a turn's end.
    /// OpenCode lets go of one its turn has not taken, or, with no turn and so no `TurnEnded`, of every one.
    CliCancel(usize),
    CliStream,
    CliEnd {
        interrupted: bool,
    },
    /// Agy's or Codex's turn is over, but before the client hears so the user sends a prompt in this mode, or (`None`)
    /// Agy's wait on background tasks is heard: a steer written now crosses the turn's end.
    CliEndCrossed {
        interrupted: bool,
        mode: Option<SendMode>,
    },
    /// Codex's turn ends with every steer it holds still unanswered: each crossed the end.
    CliEndUnanswered {
        interrupted: bool,
    },
    CliIdle,
    /// The CLI runs a turn of its own (Claude's background task's end, a row Codex drains) with no prompt of ours:
    /// running, a stream, `TurnEnded`.
    CliOwnTurn,
    /// Another client's prompt or a background result starts a turn of OpenCode's, which runs on until `CliEnd`.
    CliForeignTurn,
    CliExit,
    /// Agy's `session/new|resume` replied: it takes the prompts written so far, in order.
    CliOpen,
    /// Agy's background work asks on a card with no prompt RPC open (`Run{RequiresAction}`).
    CliDetachedCard,
    /// Agy's background work starts or ends with no prompt RPC open.
    CliDetached,
    /// Agy's prompt RPC stays open only for background tasks (`WAITING_TASKS`).
    CliWaitingTasks,
    /// Codex says it has no `thread/queue/*` (its `Info` with `mid_turn: Some(false)`).
    CliNoQueue,
    /// Codex took the n-th waiting prompt as the running turn's pending input (an accepted steer), and the turn ended
    /// stopped before it showed the prompt: it never ran, and comes back.
    CliSteerLost(usize),
}

const DRAFTS: [&str; 4] = ["", "x", "  ", "draft\nline two"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wire {
    Sent,
    Queued,
    Started,
}

struct Written {
    id: PromptId,
    wire: Wire,
    place: Placement,
    /// Written after the CLI ended the turn the client still saw running.
    crossed: bool,
    /// A steer Codex had not answered when its turn ended.
    unanswered: bool,
    /// A steer that crossed the last turn's end and is to start the next.
    late: bool,
}

impl Written {
    fn behind(&self) -> bool {
        !self.place.starts_turn()
    }
}

struct Harness {
    cli: Provider,
    /// The CLI takes a steer into the running turn: Claude, Agy that steers, Codex, OpenCode.
    steers: bool,
    /// The CLI keeps its own queue: Codex with `thread/queue/*`.
    queues: bool,
    q: Queue,
    // The model CLI.
    written: Vec<Written>,
    running: bool,
    turn: Vec<PromptId>,
    turn_open: bool,
    /// Agy: the session opened (Claude takes prompts at once).
    open: bool,
    /// Agy: a detached card is open.
    card: bool,
    /// Agy: detached work runs.
    detached: bool,
    /// Agy: the open prompt RPC is waiting only on background tasks.
    waiting_tasks: bool,
    /// An interrupt was written that the client waits out: Agy's while a prompt RPC is open, OpenCode's and an
    /// Interrupt's while a turn runs or a prompt is on its way.
    cancel_sent: bool,
    /// The CLI ended the turn and the client has not heard so.
    ended: bool,
    /// All but Claude: a turn ended and its `Run{Idle}` is still to be heard, before anything of a later turn.
    idle_due: bool,
    /// What the CLI says about an input, heard once the input's own effects are carried out.
    later: Vec<ChatEvent>,
    /// The prompts a Stop or a turn's end last let go of, which go back as one hand-back.
    let_go: Vec<PromptId>,
    // The ledger.
    submitted: Vec<(PromptId, String)>,
    modes: BTreeMap<PromptId, SendMode>,
    ever_written: BTreeSet<PromptId>,
    consumed: BTreeSet<PromptId>,
    returned: Vec<PromptId>,
    draft: String,
}

impl Harness {
    fn new(cli: Cli) -> Harness {
        let (caps, steers) = match cli {
            Cli::Claude => (Capabilities::claude(), true),
            Cli::Agy(_, steers) => (Capabilities::agy(None), steers),
            Cli::Codex(_) => (Capabilities::codex(), true),
            Cli::OpenCode => (Capabilities::opencode(), true),
        };
        let mut h = Harness {
            cli: caps.provider,
            steers,
            queues: matches!(cli, Cli::Codex(_)),
            q: Queue::new(caps),
            written: Vec::new(),
            running: false,
            turn: Vec::new(),
            turn_open: false,
            open: caps.provider != Provider::Agy,
            card: false,
            detached: false,
            waiting_tasks: false,
            cancel_sent: false,
            ended: false,
            idle_due: false,
            later: Vec::new(),
            let_go: Vec::new(),
            submitted: Vec::new(),
            modes: BTreeMap::new(),
            ever_written: BTreeSet::new(),
            consumed: BTreeSet::new(),
            returned: Vec::new(),
            draft: String::new(),
        };
        if let Cli::Agy(Some(version), _) = cli {
            h.feed(ChatEvent::Info { info: ChatInfo { provider: Provider::Agy, version: Some(version.into()), ..ChatInfo::default() } });
        }
        if let Cli::Codex(false) = cli {
            h.no_queue();
        }
        h
    }

    fn input(&mut self, input: QueueInput) {
        let effects = self.q.apply(input, self.submitted.len() as u64);
        for effect in effects {
            self.effect(effect);
        }
        for event in std::mem::take(&mut self.later) {
            self.feed(event);
        }
    }

    fn feed(&mut self, event: ChatEvent) {
        self.input(QueueInput::Event(event));
    }

    fn stage(&mut self, id: PromptId, stage: PromptStage) {
        self.feed(ChatEvent::Prompt { prompt: id, stage });
    }

    /// Codex says it has no queue: what it holds stays its own, later queued prompts wait for the turn's end.
    fn no_queue(&mut self) {
        self.queues = false;
        let info = ChatInfo { provider: Provider::Codex, mid_turn: Some(false), ..ChatInfo::default() };
        self.feed(ChatEvent::Info { info });
    }

    fn cli_busy(&self) -> bool {
        self.running || self.written.iter().any(|w| w.wire != Wire::Started)
    }

    /// A turn runs or its first prompt is on its way.
    fn turn_running(&self) -> bool {
        self.running || self.written.iter().any(|w| w.wire != Wire::Started && !w.behind())
    }

    /// Agy has a prompt RPC open that will reply: a turn runs, or a prompt went out once the session was open.
    fn rpc_open(&self) -> bool {
        self.agy() && self.open && self.cli_busy()
    }

    /// The client waits out a cancel: Agy's for its prompt RPC's reply, an Interrupt's for the stopped turn's end.
    fn awaiting_end(&self) -> bool {
        let open = if self.agy() { self.rpc_open() } else { self.cli_busy() };
        self.cancel_sent && open
    }

    fn pick(&self, n: usize, keep: impl Fn(&Written) -> bool) -> Option<usize> {
        let hits: Vec<usize> = (0..self.written.len()).filter(|&i| keep(&self.written[i])).collect();
        (!hits.is_empty()).then(|| hits[n % hits.len()])
    }

    fn start_turn_if_closed(&mut self) {
        if !self.turn_open {
            self.turn.clear();
            self.turn_open = true;
        }
    }

    fn host_gone(&mut self) {
        self.written.clear();
        self.running = false;
        self.turn.clear();
        self.turn_open = false;
        self.open = !self.agy();
        self.card = false;
        self.detached = false;
        self.waiting_tasks = false;
        self.cancel_sent = false;
        self.idle_due = false;
    }

    fn run(&mut self, ops: impl IntoIterator<Item = Op>) {
        for op in ops {
            self.step(&op);
            self.check(&op);
        }
    }

    fn step(&mut self, op: &Op) {
        let closed = self.agy() && !self.open;
        let user = matches!(
            op,
            Op::Submit { .. } | Op::Flood | Op::SendNow | Op::Withdraw(_) | Op::Stop | Op::Edit(_) | Op::Close | Op::Quit | Op::CliIdle
        );
        if self.idle_due && !user {
            self.idle();
        }
        let chosen = |n: usize| (!self.submitted.is_empty()).then(|| self.submitted[n % self.submitted.len()].0.clone());
        match *op {
            Op::Submit { blank, mode } => {
                let n = self.submitted.len();
                let (id, text) = (PromptId(format!("q{n}")), if blank { "  ".to_string() } else { format!("p{n}") });
                self.submitted.push((id.clone(), text.clone()));
                self.modes.insert(id.clone(), mode);
                self.draft.clear();
                let images = images_of(&id, &text);
                self.input(QueueInput::Submit { prompt: id, text, images, mode });
            }
            Op::Flood => {
                for n in 0..=STOP_NAMES {
                    let mode = if n % 2 == 0 { SendMode::Steer } else { SendMode::Queue };
                    self.step(&Op::Submit { blank: false, mode });
                }
            }
            Op::SendNow => self.input(QueueInput::SendNow),
            Op::Withdraw(n) => {
                if let Some(prompt) = chosen(n) {
                    self.input(QueueInput::Withdraw { prompt });
                }
            }
            Op::Stop => self.input(QueueInput::Stop),
            Op::Edit(n) => {
                self.draft = DRAFTS[n % DRAFTS.len()].to_string();
                self.input(QueueInput::EditDraft { text: self.draft.clone() });
            }
            Op::Close | Op::Quit => {
                self.host_gone();
                self.input(if matches!(op, Op::Close) { QueueInput::Close } else { QueueInput::Quit });
                let closed = HostExit {
                    code: Some(0),
                    stderr_tail: Vec::new(),
                    closed: true,
                    at_start: false,
                    during_turn: false,
                    spawn_failed: false,
                };
                let effects = self.q.apply(QueueInput::Event(ChatEvent::Exit { exit: closed }), 0);
                assert_eq!(effects, Vec::new(), "the closed host's exit after Close/Quit");
            }
            Op::CliOpen if closed => self.open(),
            Op::CliStart(_)
            | Op::CliTakeAll
            | Op::CliEnd { .. }
            | Op::CliEndCrossed { .. }
            | Op::CliIdle
            | Op::CliDetachedCard
            | Op::CliDetached
            | Op::CliWaitingTasks
                if closed => {}
            Op::CliDetachedCard if self.agy() && !self.running && !self.card && self.written.is_empty() => {
                // A request can be the first sign of detached work, before any background stream.
                self.set_detached(true);
                self.card = true;
                self.feed(ChatEvent::Run { run: RunState::RequiresAction });
            }
            Op::CliDetached if self.agy() && !self.running && self.written.is_empty() => {
                self.set_detached(!self.detached);
            }
            Op::CliWaitingTasks if self.agy() && self.running && !self.card => {
                self.waiting_tasks = true;
                let activity = Activity { label: Some(WAITING_TASKS.into()), background: 1, ..Activity::default() };
                self.feed(ChatEvent::Activity { activity });
            }
            Op::CliNoQueue if self.codex() && self.steers => self.no_queue(),
            Op::CliSteerLost(n) if self.codex() && self.running => {
                let Some(i) = self.pick(n, |w| w.wire != Wire::Started && w.place == Placement::Steer) else { return };
                self.hear_steering();
                let w = self.written.remove(i);
                self.end_turn(true);
                self.stage(w.id, PromptStage::Cancelled);
            }
            Op::CliQueue(n) if self.claude() || self.codex() => {
                // A steer past its turn's end is on Codex's queue once it met another turn, or a turn that took none.
                let (running, queues) = (self.running, self.queues);
                let past = |w: &Written| w.unanswered || w.late;
                let requeues = |w: &Written| queues && (running || w.unanswered);
                let Some(i) = self.pick(n, |w| w.wire == Wire::Sent && (requeues(w) || !past(w))) else { return };
                self.written[i].wire = Wire::Queued;
                if past(&self.written[i]) {
                    self.written[i].unanswered = false;
                    self.written[i].place = Placement::Queue;
                }
                let said = if self.written[i].place == Placement::Steer { PromptStage::Steering } else { PromptStage::Queued };
                self.stage(self.written[i].id.clone(), said);
            }
            Op::CliStart(n) => {
                // OpenCode's inbox is taken in order.
                let n = if self.opencode() { 0 } else { n };
                if let Some(i) = self.pick(n, |w| w.wire != Wire::Started) {
                    self.start(i);
                }
            }
            Op::CliTakeAll => {
                while let Some(i) = self.pick(0, |w| w.wire != Wire::Started) {
                    self.start(i);
                }
            }
            Op::CliPutBack(n) if self.claude() && self.running => {
                let Some(i) = self.pick(n, |w| w.wire == Wire::Started && w.place == Placement::Steer) else { return };
                let id = self.written[i].id.clone();
                self.written[i].wire = Wire::Queued;
                self.consumed.remove(&id);
                self.turn.retain(|t| t != &id);
                self.stage(id, PromptStage::Steering);
            }
            Op::CliCancel(n) if self.opencode() => self.let_go_untaken(n),
            Op::CliCancel(n) if !self.agy() => {
                let Some(i) = self.pick(n, |_| true) else { return };
                let w = self.written.remove(i);
                if w.wire != Wire::Started {
                    self.turn.retain(|t| t != &w.id);
                }
                // Codex refusing a turn's start also gives back the steers that waited for its id.
                let refused = self.codex() && w.place.starts_turn() && w.wire != Wire::Started && !self.running;
                let mut dropped = vec![w.id];
                while let Some(i) = self.pick(0, |s| refused && s.place == Placement::Steer && s.wire != Wire::Started) {
                    dropped.push(self.written.remove(i).id);
                }
                for id in dropped {
                    self.stage(id, PromptStage::Cancelled);
                }
            }
            Op::CliStream if self.running => self.feed(ChatEvent::StreamStart {
                message_id: "m".into(),
                model: None,
                effort: None,
                prompts: self.turn.clone(),
                settles_each: false,
            }),
            Op::CliEnd { interrupted } if self.can_end() => self.end_turn(interrupted),
            Op::CliEndCrossed { interrupted, mode } if !self.claude() && self.can_end() => {
                self.hear_steering();
                self.ended = true;
                match mode {
                    Some(mode) => self.step(&Op::Submit { blank: false, mode }),
                    None => self.step(&Op::CliWaitingTasks),
                }
                self.end_turn(interrupted);
            }
            Op::CliEndUnanswered { interrupted } if self.codex() && self.running => {
                self.hear_steering();
                while let Some(i) = self.pick(0, |w| w.place == Placement::Steer && w.wire != Wire::Started && !w.crossed) {
                    self.written[i].crossed = true;
                    self.written[i].unanswered = true;
                    self.written[i].wire = Wire::Sent;
                    self.stage(self.written[i].id.clone(), PromptStage::Sending);
                }
                self.end_turn(interrupted);
            }
            Op::CliIdle if self.idle_due => self.idle(),
            Op::CliIdle if !self.running && self.written.is_empty() => {
                self.card = false;
                self.turn.clear();
                self.turn_open = false;
                self.feed(ChatEvent::Run { run: RunState::Idle });
            }
            Op::CliForeignTurn if self.opencode() && !self.running => {
                self.running = true;
                self.start_turn_if_closed();
                self.feed(ChatEvent::Run { run: RunState::Running });
            }
            Op::CliOwnTurn if (self.claude() || self.codex()) && !self.running => {
                self.feed(ChatEvent::Run { run: RunState::Running });
                self.feed(ChatEvent::StreamStart {
                    message_id: "own".into(),
                    model: None,
                    effort: None,
                    prompts: Vec::new(),
                    settles_each: false,
                });
                self.hear_steering();
                // Any turn's end settles an Interrupt's cancel, though the turn was the CLI's own.
                self.cancel_sent = false;
                // Codex drops a steer the turn never showed, after its end.
                let mut dropped = Vec::new();
                while let Some(i) = self.pick(0, |w| self.codex() && w.place == Placement::Steer && w.wire != Wire::Started) {
                    dropped.push(self.written.remove(i).id);
                }
                self.feed(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
                for id in dropped {
                    self.stage(id, PromptStage::Cancelled);
                }
                if !self.turn_open {
                    self.turn.clear();
                }
            }
            Op::CliExit => {
                self.host_gone();
                let crash = HostExit {
                    code: Some(1),
                    stderr_tail: Vec::new(),
                    closed: false,
                    at_start: false,
                    during_turn: true,
                    spawn_failed: false,
                };
                self.feed(ChatEvent::Exit { exit: crash });
            }
            _ => {}
        }
    }
}

fn op() -> impl Strategy<Value = Op> {
    let n = 0..8usize;
    prop_oneof![
        6 => mode().prop_map(|mode| Op::Submit { blank: false, mode }),
        1 => mode().prop_map(|mode| Op::Submit { blank: true, mode }),
        1 => Just(Op::Flood),
        1 => Just(Op::SendNow),
        1 => n.clone().prop_map(Op::Withdraw),
        2 => Just(Op::Stop),
        1 => n.clone().prop_map(Op::Edit),
        1 => prop_oneof![Just(Op::Close), Just(Op::Quit), Just(Op::CliExit)],
        2 => n.clone().prop_map(Op::CliQueue),
        3 => n.clone().prop_map(Op::CliStart),
        1 => Just(Op::CliTakeAll),
        1 => n.clone().prop_map(Op::CliPutBack),
        1 => n.clone().prop_map(Op::CliCancel),
        1 => Just(Op::CliStream),
        2 => any::<bool>().prop_map(|interrupted| Op::CliEnd { interrupted }),
        1 => (any::<bool>(), prop::option::of(mode())).prop_map(|(interrupted, mode)| Op::CliEndCrossed { interrupted, mode }),
        1 => any::<bool>().prop_map(|interrupted| Op::CliEndUnanswered { interrupted }),
        1 => Just(Op::CliIdle),
        1 => Just(Op::CliOwnTurn),
        2 => Just(Op::CliForeignTurn),
        2 => Just(Op::CliOpen),
        1 => Just(Op::CliDetachedCard),
        1 => Just(Op::CliDetached),
        2 => Just(Op::CliWaitingTasks),
        1 => Just(Op::CliNoQueue),
        1 => n.prop_map(Op::CliSteerLost),
    ]
}

fn mode() -> impl Strategy<Value = SendMode> {
    prop_oneof![3 => Just(SendMode::Queue), 2 => Just(SendMode::Steer), 1 => Just(SendMode::Interrupt)]
}

fn cli() -> impl Strategy<Value = Cli> {
    prop_oneof![
        2 => Just(Cli::Claude),
        1 => Just(Cli::Agy(Some("1.5.21"), true)),
        1 => Just(Cli::Agy(Some("1.4.3"), false)),
        1 => Just(Cli::Agy(None, false)),
        2 => Just(Cli::Codex(true)),
        1 => Just(Cli::Codex(false)),
        3 => Just(Cli::OpenCode),
    ]
}

#[test]
fn agy_writes_past_a_detached_card_and_returns_the_unread_prompt_on_close() {
    let mut h = Harness::new(Cli::Agy(Some("1.5.21"), true));
    h.run([Op::CliOpen, Op::CliDetached, Op::CliDetachedCard, Op::Submit { blank: false, mode: SendMode::Queue }]);
    assert!(matches!(h.written.as_slice(), [Written { place: Placement::Turn, .. }]), "a detached card has no prompt RPC to wait for");
    h.run([Op::Close]);
    assert_eq!(h.returned, [PromptId("q0".into())]);
}

#[test]
fn an_agy_card_can_start_detached_work_and_survive_a_turn() {
    let mut h = Harness::new(Cli::Agy(Some("1.5.21"), true));
    h.run([
        Op::CliOpen,
        Op::CliDetachedCard,
        Op::Submit { blank: false, mode: SendMode::Queue },
        Op::CliStart(0),
        Op::CliEnd { interrupted: false },
        Op::CliIdle,
    ]);
    assert!(h.card && h.detached, "a detached card stays open across a foreground turn");
    h.run([Op::Stop]);
    assert!(!h.card, "Stop must still reach the detached card");
}

/// Shrunk failures as op lists: a seed replays through `op()`, so it names another case once that strategy changes.
#[test]
fn an_agy_turn_stopped_on_background_tasks_settles_its_steers_before_the_next_turn() {
    let send = |mode| Op::Submit { blank: false, mode };
    let (queue, steer, stopped) = (send(SendMode::Queue), send(SendMode::Steer), Op::CliEnd { interrupted: true });
    let blank_steer = Op::Submit { blank: true, mode: SendMode::Steer };
    let cases = [
        vec![queue.clone(), queue.clone(), Op::CliOpen, steer.clone(), Op::CliWaitingTasks, stopped.clone(), queue.clone()],
        vec![queue.clone(), Op::CliOpen, queue.clone(), steer, Op::CliWaitingTasks, queue.clone(), stopped.clone()],
        vec![queue.clone(), Op::CliOpen, Op::Flood, Op::CliWaitingTasks, stopped.clone()],
        vec![queue.clone(), Op::CliOpen, blank_steer, Op::CliWaitingTasks, queue.clone(), stopped, queue],
    ];
    for ops in cases {
        Harness::new(Cli::Agy(Some("1.5.21"), true)).run(ops.into_iter().chain([Op::Close]));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn every_prompt_is_taken_or_returned_exactly_once(
        cli in cli(),
        ops in prop::collection::vec(op(), 0..64),
        end in prop_oneof![Just(Op::Close), Just(Op::Quit), Just(Op::CliExit)],
    ) {
        let mut h = Harness::new(cli);
        h.run(ops.into_iter().chain([end]));
        for (id, _) in &h.submitted {
            prop_assert!(h.returned.contains(id) != h.consumed.contains(id), "{:?} must end taken or returned, once", id);
        }
    }
}

/// The images a generated prompt carries: a blank one is an image alone.
fn images_of(id: &PromptId, text: &str) -> Vec<ImageAttachment> {
    if text.trim().is_empty() { vec![ImageAttachment { media_type: "image/png".into(), base64: id.0.clone() }] } else { Vec::new() }
}
