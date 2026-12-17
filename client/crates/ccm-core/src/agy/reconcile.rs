//! What agy's wire leaves out and its `conversations/<id>.db` says, settled before an event leaves the driver: each
//! prompt named by its user step and each live block settled on the finished step that holds it, as agy writes them
//! (its file holds neither a prompt's id nor an API message id), and a turn classified once it ends (agy reports
//! upstream errors as `end_turn`, and a `refusal`'s reset time is only in its error step). `Reconciled` wraps the wire
//! driver, so its sink only ever hears `PromptSettled`, `Settled`, `Failure` and `TurnEnded` already reconciled.
//!
//! A steer is agy's (`Steering`) from its send until agy writes it as a user step: agy streams the rest of the running
//! reply first, so the steer is taken in (`Steered`, then named) only when a read finds a user step written after it
//! that says exactly what it said (agy may write two steers' steps in either order), between the reply's blocks and its
//! own. One no step ever held goes back to the box when its turn ends (`Cancelled`), after a last read: it is never
//! named by another prompt's step. A user step no prompt of a turn took is dropped when the turn ends.
//!
//! The same reads keep the host's background tasks (`tasks::Inventory`): on a tool boundary, a turn's start or end, a
//! detached stretch and, while anything could run, each disk sync and each move of the conversation's or the summaries'
//! database (`watch_tasks`, which needs no transcript view); an exit drops them.
//!
//! Locks: `emit` is held from a read until the sink heard what it settled (the sink takes the hosts' lock), so a
//! `sync_before_disk_delta` returns only once every settle read so far was heard. `state` is held only to compute;
//! `input`, called under the hosts' lock, takes it alone and never `emit`.

mod retry;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use ccm_domain::backend::chat::{AgyStep, BlockKind, ChatEvent, PromptId, PromptStage, StepBlock, TurnFailure};
use ccm_domain::machines::host::{LiveBlock, LiveTurn, classify_agy_turn};
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::agy::agy_step_uuid;
use claude_code_manager_core::store::watcher::DbStamp;

use super::steps::{self, Said};
use super::tasks::Inventory;
use crate::driver::{ChatDriver, DriverError, DriverInput, DriverSpec, Sink};
use crate::hosts::{Clock, wall_clock};
use crate::timing;
use crate::util::{lock, now_ms};
use retry::Retry;

/// An Agy wire driver whose events are reconciled against its session's steps before its sink hears them.
pub struct Reconciled {
    wire: Arc<dyn ChatDriver>,
    shared: Arc<Shared>,
}

struct Shared {
    sink: Sink,
    emit: Mutex<()>,
    state: Mutex<Steps>,
    clock: Clock,
    delays: [Duration; 2],
}

impl Reconciled {
    /// `start`s the wire driver on `spec` with a sink that reconciles each of its events before `sink` hears it.
    pub fn wrap(
        spec: DriverSpec,
        sink: Sink,
        start: impl FnOnce(DriverSpec, Sink) -> Result<Box<dyn ChatDriver>, DriverError>,
    ) -> Result<Reconciled, DriverError> {
        Self::wrap_on(spec, sink, start, wall_clock(), timing::AGY_RETRY)
    }

    /// Reconciles on the host's clock, with one delay per automatic continuation.
    pub fn wrap_on(
        spec: DriverSpec,
        sink: Sink,
        start: impl FnOnce(DriverSpec, Sink) -> Result<Box<dyn ChatDriver>, DriverError>,
        clock: Clock,
        delays: [Duration; 2],
    ) -> Result<Reconciled, DriverError> {
        let shared = Arc::new(Shared { sink, emit: Mutex::new(()), state: Mutex::new(Steps::new(&spec)), clock, delays });
        // Strong: the wire's `Exit` still arrives after the host let go of the driver.
        let on_wire = Arc::clone(&shared);
        let sink = Arc::new(move |event| on_wire.send(|steps| steps.event(event, &on_wire)));
        let wire: Arc<dyn ChatDriver> = start(spec, sink)?.into();
        if wire.provider() == Provider::Agy {
            lock(&shared.state).retry.wire = Some(Arc::downgrade(&wire));
        }
        watch_tasks(Arc::downgrade(&shared));
        Ok(Reconciled { wire, shared })
    }
}

/// Polls the databases the running tasks' rows live in while anything could run, so a step or a subagent that ends
/// with no wire event (and no transcript view to sync) still leaves the list; ends with the host.
fn watch_tasks(shared: Weak<Shared>) {
    let spawned = std::thread::Builder::new().name("ccm-agy-tasks".into()).spawn(move || {
        let mut last: Option<Vec<DbStamp>> = None;
        loop {
            timing::poll_interval(timing::AGY_TASKS_POLL);
            let Some(shared) = shared.upgrade() else { return };
            let dbs = match lock(&shared.state).watched() {
                Watch::Gone => return,
                Watch::Idle => {
                    last = None;
                    continue;
                }
                Watch::Dbs(dbs) => dbs,
            };
            let now: Vec<DbStamp> = dbs.iter().map(|db| DbStamp::of(db)).collect();
            if last.as_ref() != Some(&now) {
                last = Some(now);
                shared.send(Steps::disk_moved);
            }
        }
    });
    if let Err(err) = spawned {
        eprintln!("ccm-core: watching agy's background tasks: {err}");
    }
}

/// What `watch_tasks` looks at now.
enum Watch {
    /// The host exited: nothing it ran runs on.
    Gone,
    /// No turn, detached work or task: nothing can end.
    Idle,
    Dbs([PathBuf; 2]),
}

impl Shared {
    /// Computes under `state`, then hands the result to the sink, all under `emit`.
    fn send(&self, compute: impl FnOnce(&mut Steps) -> Vec<ChatEvent>) {
        let _emit = lock(&self.emit);
        let out = compute(&mut lock(&self.state));
        for event in out {
            (self.sink)(event);
        }
    }
}

impl ChatDriver for Reconciled {
    fn provider(&self) -> Provider {
        self.wire.provider()
    }

    fn input(&self, input: DriverInput) -> Result<(), DriverError> {
        let Some(prompt) = (match &input {
            DriverInput::Prompt { prompt, text, images, .. } => {
                let mut state = lock(&self.shared.state);
                state.retry.cancel();
                state.written(prompt, Said { words: steps::words(text), images: images.len() });
                Some(prompt.clone())
            }
            DriverInput::Interrupt { .. } if lock(&self.shared.state).retry.interrupt() => return Ok(()),
            _ => None,
        }) else {
            return self.wire.input(input);
        };
        let written = self.wire.input(input);
        if written.is_err() {
            lock(&self.shared.state).sent.remove(&prompt);
        }
        written
    }

    fn close(&self) {
        lock(&self.shared.state).retry.close();
        self.wire.close();
    }

    fn pgid(&self) -> Option<i32> {
        self.wire.pgid()
    }

    fn sync_before_disk_delta(&self) {
        self.wire.sync_before_disk_delta();
        self.shared.send(Steps::sync);
    }
}

/// The host's reading of its session's steps, for the driver's life: agy writes them as it works, so each is matched
/// to what the wire showed as soon as it is read.
struct Steps {
    /// agy's store, under the `HOME` the CLI runs with.
    root: PathBuf,
    /// The session agy writes: the spec's, until agy names the one its `session/new` minted.
    session: SessionId,
    /// What the hosts' fold of the driver's events holds: which live blocks no step settled yet.
    live: LiveTurn,
    /// `read` is taken: the host's first prompt took it just before it was written.
    begun: bool,
    /// The newest step read (`None`: no step before the host's first prompt).
    read: Option<i64>,
    /// Prompts the CLI took that no user step names yet, oldest first.
    unnamed: VecDeque<PromptId>,
    /// User steps no prompt took yet, `(idx, uuid, what it says)`, oldest first.
    users: VecDeque<(i64, String, Said)>,
    /// Prompts written that the CLI has not spoken of yet: what they say, and the newest step read before they went.
    sent: HashMap<PromptId, (Said, Option<i64>)>,
    /// Steers agy holds and has written no user step for yet, oldest first.
    steers: Vec<Steer>,
    /// The turn the CLI runs, from its first prompt's `Started` to its `TurnEnded`.
    turn: Option<AgyTurn>,
    /// The newest answering step since the running turn or detached stretch began: what its end settles the rest on.
    answer: Option<String>,
    /// Finished planner steps' blocks no live block took yet, by step, each with its uuid: a live block settles on the
    /// step that holds it.
    held: BTreeMap<i64, (String, VecDeque<StepBlock>)>,
    /// Planner rows read while agy was still writing them, read again until finished.
    unfinished: BTreeSet<i64>,
    /// The failure the CLI reported for the running turn, which its steps may say more about.
    failure: Option<TurnFailure>,
    retry: Retry,
    tasks: Inventory,
    /// agy works with no prompt RPC open.
    detached: bool,
    exited: bool,
}

#[derive(Clone, Debug)]
struct AgyTurn {
    /// The newest step before the turn's first prompt was written.
    baseline: Option<i64>,
    prompts: Vec<PromptId>,
}

/// A steer sent into the running turn that agy has not written as a user step yet.
#[derive(Clone, Debug)]
struct Steer {
    prompt: PromptId,
    said: Said,
    /// The newest step read before it was written: its user step comes after.
    after: Option<i64>,
}

impl Steer {
    /// Whether the user step `idx` saying `said` is this steer's: the same words, or for images alone, as many images.
    fn written_as(&self, idx: i64, said: &Said) -> bool {
        let same = said.words == self.said.words && (!said.words.is_empty() || (said.images > 0 && said.images == self.said.images));
        self.after.is_none_or(|after| idx > after) && same
    }
}

/// What an event (or a sync ahead of a disk delta) asks of the steps: nothing, a read, or a read that ends the turn or
/// stretch (every block settles).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    No,
    Some,
    Ending,
}

impl Steps {
    fn new(spec: &DriverSpec) -> Steps {
        // The last `HOME` the spawn sets wins, else agy inherits the app's.
        let home = spec.env.iter().rev().find(|(k, _)| k == "HOME").map(|(_, v)| PathBuf::from(v));
        let home = home.or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_default();
        Steps {
            root: steps::root_in(&home),
            session: spec.session.clone(),
            live: LiveTurn::new(),
            begun: false,
            read: None,
            unnamed: VecDeque::new(),
            users: VecDeque::new(),
            sent: HashMap::new(),
            steers: Vec::new(),
            turn: None,
            answer: None,
            held: BTreeMap::new(),
            unfinished: BTreeSet::new(),
            failure: None,
            retry: Retry::default(),
            tasks: Inventory::default(),
            detached: false,
            exited: false,
        }
    }

    fn db(&self) -> PathBuf {
        steps::conversation_db(&self.root, self.session.as_str())
    }

    /// `prompt` is about to be written: the host's first takes the step baseline, so every later step is this host's.
    fn written(&mut self, prompt: &PromptId, said: Said) {
        if !self.begun {
            let db = self.db();
            // A fresh conversation has no database yet: every step it gets is this host's.
            match if db.is_file() { steps::baseline(&db) } else { Ok(None) } {
                Ok(read) => {
                    (self.begun, self.read) = (true, read);
                    self.tasks.begin(read);
                }
                Err(err) => eprintln!("ccm-core: reading agy's step baseline for {}: {err}", self.session),
            }
        }
        self.sent.insert(prompt.clone(), (said, self.read));
    }

    /// A disk delta is about to go: the user steps agy wrote since the last read name their prompts now, and a
    /// finished planner step settles the live blocks it holds, so a window hears both before the delta that draws it.
    fn sync(&mut self) -> Vec<ChatEvent> {
        let mut out = Vec::new();
        let unsettled = self.live.blocks().iter().any(|b| b.uuid.is_none());
        if self.begun && (!self.unnamed.is_empty() || !self.steers.is_empty() || unsettled) {
            self.read(Read::Some, &mut out);
        }
        if self.turn.is_some() || self.detached || !self.tasks.is_empty() {
            self.refresh_tasks(&mut out);
        }
        out
    }

    fn watched(&self) -> Watch {
        if self.exited {
            return Watch::Gone;
        }
        if !self.begun || !(self.turn.is_some() || self.detached || !self.tasks.is_empty()) {
            return Watch::Idle;
        }
        Watch::Dbs([self.db(), self.root.join("conversation_summaries.db")])
    }

    /// A database the tasks live in moved.
    fn disk_moved(&mut self) -> Vec<ChatEvent> {
        let mut out = Vec::new();
        if matches!(self.watched(), Watch::Dbs(_)) {
            self.refresh_tasks(&mut out);
        }
        out
    }

    /// Reports the background tasks when they changed since the last read.
    fn refresh_tasks(&mut self, out: &mut Vec<ChatEvent>) {
        out.extend(self.tasks.refresh(&self.root, &self.session));
    }

    /// A wire event, and what goes out for it: the steps agy wrote so far name the prompts and settle the blocks they
    /// hold first, so neither draws twice once the file shows them; a turn's failure waits for its steps.
    fn event(&mut self, mut event: ChatEvent, shared: &Arc<Shared>) -> Vec<ChatEvent> {
        if self.turn.is_none()
            && let ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled } = &event
            && let Some(stopped) = self.retry.cancelled(prompt)
        {
            return stopped;
        }
        let mut out = Vec::new();
        if let Some(prompt) = self.unwritten_steer(&event, &mut out) {
            event = ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled };
        }
        if let ChatEvent::Prompt { prompt, stage: PromptStage::Steering } = &event {
            if let Some((said, after)) = self.sent.remove(prompt) {
                self.steers.push(Steer { prompt: prompt.clone(), said, after });
            }
            // The steer is agy's before any read takes it in: a window never hears it queued after it was steered.
            self.out(&mut out, event);
            self.read(Read::Some, &mut out);
            return out;
        }
        let read = match &event {
            ChatEvent::Info { info } => {
                if let Some(to) = &info.session {
                    self.session = to.clone();
                }
                Read::No
            }
            ChatEvent::Prompt { prompt, stage: PromptStage::Started } => {
                // Automatic continuations hide Started from the outward event stream.
                self.tasks.prompt_started();
                self.retry.started(prompt, &mut out);
                self.sent.remove(prompt);
                let baseline = self.users.front().map(|(idx, ..)| idx - 1).or(self.read);
                self.turn = Some(AgyTurn { baseline, prompts: vec![prompt.clone()] });
                (self.answer, self.failure) = (None, None);
                self.unnamed.push_back(prompt.clone());
                Read::Some
            }
            ChatEvent::Failure { failure } if self.turn.is_some() => {
                self.failure = Some(failure.clone());
                return out;
            }
            ChatEvent::Detached { active: true } => {
                self.answer = None;
                Read::No
            }
            ChatEvent::BlockStart { .. } | ChatEvent::BlockStop { .. } | ChatEvent::ToolDone { .. } => Read::Some,
            ChatEvent::TurnEnded { .. } | ChatEvent::Exit { .. } | ChatEvent::Detached { active: false } => Read::Ending,
            _ => Read::No,
        };
        if read != Read::No {
            self.read(read, &mut out);
        }
        if let ChatEvent::Detached { active } = event {
            self.detached = active;
        }
        if matches!(event, ChatEvent::Exit { .. }) {
            (self.tasks, self.exited) = (Inventory::default(), true);
        } else if read != Read::No || matches!(event, ChatEvent::Detached { .. }) {
            self.refresh_tasks(&mut out);
        }
        if matches!(event, ChatEvent::TurnEnded { .. } | ChatEvent::Exit { .. }) {
            // A user step the ended turn's prompts never took is no later prompt's.
            self.users.clear();
        }
        let failure = match &mut event {
            ChatEvent::TurnEnded { ok, interrupted, .. } => {
                let mut failure = self.turn_ended(*interrupted);
                if let Some(f) = &mut failure {
                    self.retry.user_prompts(&mut f.prompts);
                    // A prompt already written behind this RPC owns the next turn.
                    if !*interrupted && self.sent.is_empty() && self.retry.schedule(f, &self.db(), shared, &mut out) {
                        self.tasks.rpc_ended();
                        self.live = LiveTurn::new();
                        return out;
                    }
                }
                // agy said `end_turn`, but its steps say the turn failed: it ends as one, never as done.
                *ok &= failure.is_none();
                failure
            }
            ChatEvent::Exit { exit } => {
                if let Some(failure) = self.retry.close() {
                    exit.during_turn = true;
                    self.failure = Some(failure);
                }
                // The hosts hand every prompt the CLI never took back to the box.
                (self.steers, self.sent) = (Vec::new(), HashMap::new());
                self.failure.take()
            }
            _ => None,
        };
        if let Some(failure) = failure {
            self.out(&mut out, ChatEvent::Failure { failure });
        }
        let ended = matches!(event, ChatEvent::TurnEnded { .. });
        self.out(&mut out, event);
        if ended {
            self.retry.finish(&mut out);
        }
        out
    }

    /// The steer a prompt's end names when agy never wrote it as a user step, as a last read finds: it never joined the
    /// conversation.
    fn unwritten_steer(&mut self, event: &ChatEvent, out: &mut Vec<ChatEvent>) -> Option<PromptId> {
        let ChatEvent::Prompt { prompt, stage: PromptStage::Completed | PromptStage::Cancelled } = event else { return None };
        self.sent.remove(prompt);
        if !self.steers.iter().any(|s| s.prompt == *prompt) {
            return None;
        }
        self.read(Read::Some, out);
        let at = self.steers.iter().position(|s| s.prompt == *prompt)?;
        Some(self.steers.remove(at).prompt)
    }

    /// Queues `event` for the sink and folds it as the hosts will: their fold starts over once the file holds the turn.
    fn out(&mut self, out: &mut Vec<ChatEvent>, mut event: ChatEvent) {
        if self.retry.hidden(&mut event) {
            return;
        }
        out.extend(self.tasks.wire(&mut event));
        self.live.apply(&event);
        if matches!(event, ChatEvent::TurnEnded { .. } | ChatEvent::Detached { active: false } | ChatEvent::Exit { .. }) {
            self.live = LiveTurn::new();
        }
        out.push(event);
    }

    /// Reads the steps agy added: user steps name the prompts it took, in order, a steer by its own step (`Steer`),
    /// and each finished planner step settles the live blocks it holds (`settle_held`), whenever the read comes. At the
    /// end of a turn or detached stretch every live block left settles on its newest answering step.
    fn read(&mut self, read: Read, out: &mut Vec<ChatEvent>) {
        let ending = read == Read::Ending;
        let Ok(cid) = uuid::Uuid::parse_str(self.session.as_str()) else { return };
        if !self.begun {
            return;
        }
        // From the oldest planner row agy was still writing, else the newest row read.
        let from = self.unfinished.first().map_or(self.read, |&idx| Some(idx - 1).min(self.read));
        let rows = self.rows_after(from);
        let uuid_of = |s: &AgyStep| agy_step_uuid(cid, u64::try_from(s.idx).unwrap_or_default()).to_string();
        for steps::Row { step: row, said } in rows {
            let again = self.read.is_some_and(|read| row.idx <= read);
            if again && !self.unfinished.contains(&row.idx) {
                continue;
            }
            self.read = self.read.max(Some(row.idx));
            if row.step_type == AgyStep::USER_INPUT {
                self.users.push_back((row.idx, uuid_of(&row), said.unwrap_or_default()));
            } else if steps::answers(row.step_type) && !again {
                self.answer = Some(uuid_of(&row));
            }
            if row.step_type != AgyStep::PLANNER_RESPONSE {
                continue;
            }
            if !row.finished() {
                self.unfinished.insert(row.idx);
                continue;
            }
            self.unfinished.remove(&row.idx);
            if !row.holds.is_empty() {
                self.held.insert(row.idx, (uuid_of(&row), row.holds.into()));
            }
        }
        let mut settles = Vec::new();
        let named = self.users.len().min(self.unnamed.len());
        for ((_, uuid, _), prompt) in self.users.drain(..named).zip(self.unnamed.drain(..named)) {
            settles.push(ChatEvent::PromptSettled { prompt, uuid });
        }
        self.take_in_steers(&mut settles);
        if let Some(turn) = self.turn.as_ref().filter(|_| ending) {
            // A prompt of an ended turn with no user step never gets one: the next turn's is not its.
            self.unnamed.retain(|p| !turn.prompts.contains(p));
        }
        settle_held(&mut self.held, self.live.blocks(), &mut settles);
        if ending {
            let settled = |b: &&LiveBlock| {
                settles
                    .iter()
                    .any(|e| matches!(e, ChatEvent::Settled { message_id, index, .. } if *message_id == b.message_id && *index == b.index))
            };
            let rest: Vec<&LiveBlock> = self.live.blocks().iter().filter(|b| b.uuid.is_none()).filter(|b| !settled(b)).collect();
            if let Some(answer) = &self.answer {
                for b in rest {
                    settles.push(ChatEvent::Settled { message_id: b.message_id.clone(), index: b.index, uuid: answer.clone() });
                }
            }
            (self.answer, self.held, self.unfinished) = (None, BTreeMap::new(), BTreeSet::new());
        }
        for event in settles {
            self.out(out, event);
        }
    }

    /// Takes each steer in whose user step was read: it joins the turn here, after every block streamed before its step
    /// was found, and is named by that step.
    fn take_in_steers(&mut self, settles: &mut Vec<ChatEvent>) {
        if self.steers.is_empty() {
            return;
        }
        for (idx, uuid, said) in std::mem::take(&mut self.users) {
            let Some(at) = self.steers.iter().position(|s| s.written_as(idx, &said)) else {
                self.users.push_back((idx, uuid, said));
                continue;
            };
            let prompt = self.steers.remove(at).prompt;
            self.turn.iter_mut().for_each(|t| t.prompts.push(prompt.clone()));
            settles.push(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Steered });
            settles.push(ChatEvent::PromptSettled { prompt, uuid });
        }
    }

    /// The turn's prompt RPC replied: the failure its last step shows, read with the stop reason the CLI's own failure
    /// stands for, else what the CLI reported. A stopped turn failed at nothing.
    fn turn_ended(&mut self, interrupted: bool) -> Option<TurnFailure> {
        let (turn, reported) = (self.turn.take()?, self.failure.take());
        if interrupted || !self.begun {
            return reported;
        }
        let rows: Vec<AgyStep> = self.rows_after(turn.baseline).into_iter().map(|r| r.step).collect();
        let stop = if reported.as_ref().is_some_and(|f| f.kind == TurnFailure::QUOTA_EXHAUSTED) { "refusal" } else { "end_turn" };
        let Some(mut failure) = classify_agy_turn(turn.baseline.unwrap_or(-1), &rows, stop, now_ms()) else { return reported };
        failure.prompts = reported.map(|r| r.prompts).filter(|p| !p.is_empty()).unwrap_or(turn.prompts);
        Some(failure)
    }

    /// The rows after `baseline`; a database agy has not created yet holds none.
    fn rows_after(&self, baseline: Option<i64>) -> Vec<steps::Row> {
        let db = self.db();
        if !db.is_file() {
            return Vec::new();
        }
        steps::rows_after(&db, baseline).unwrap_or_else(|err| {
            eprintln!("ccm-core: reading agy's steps for {}: {err}", self.session);
            Vec::new()
        })
    }
}

/// Settles the live blocks not yet settled, in order, on the finished steps that hold them: each takes the oldest held
/// step's next block of its kind (a call by its id). A block no step read so far holds waits, and so does every one
/// after it.
fn settle_held(held: &mut BTreeMap<i64, (String, VecDeque<StepBlock>)>, blocks: &[LiveBlock], out: &mut Vec<ChatEvent>) {
    for b in blocks.iter().filter(|b| b.uuid.is_none()) {
        let Some(uuid) = take(held, b) else { break };
        out.push(ChatEvent::Settled { message_id: b.message_id.clone(), index: b.index, uuid });
    }
}

/// The uuid of the step whose next block `b` is, that block taken. A thinking or text the step holds and the wire
/// streamed no block for is passed over; a finished thinking block with no text, which no step draws, goes with the
/// step next in line.
fn take(held: &mut BTreeMap<i64, (String, VecDeque<StepBlock>)>, b: &LiveBlock) -> Option<String> {
    loop {
        let mut step = held.first_entry()?;
        let (uuid, holds) = step.get_mut();
        let next = holds.front()?;
        let fits = match (b.kind, next) {
            (BlockKind::Thinking, StepBlock::Thinking) | (BlockKind::Text, StepBlock::Text) => true,
            (BlockKind::ToolUse, StepBlock::Call(id)) => b.tool_id.as_deref() == Some(id.as_str()),
            _ => false,
        };
        if !fits && b.kind == BlockKind::Thinking && b.text.trim().is_empty() {
            return b.done.then(|| uuid.clone());
        }
        if !fits && matches!(next, StepBlock::Call(_)) {
            return None;
        }
        let uuid = uuid.clone();
        holds.pop_front();
        if holds.is_empty() {
            step.remove();
        }
        if fits {
            return Some(uuid);
        }
    }
}
