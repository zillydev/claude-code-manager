//! What the Automations tab says of each automation: the group it is listed in, what it needs from the user, its lines,
//! and its runs with the quiet ones folded. The time and the zone are passed in.

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::backend::automations::{AppliedView, AttemptView, AutomationView, RunStatus, RunView};
use ccm_domain::find::query::LocalDateTime;
use ccm_domain::{SessionId, SessionRow};

use super::time::{DAY_MS, HOUR_MS, MINUTE_MS, ago};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The sidebar's sections, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    NeedsYou,
    Active,
    Paused,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::NeedsYou, Group::Active, Group::Paused];

    pub fn label(self) -> &'static str {
        match self {
            Group::NeedsYou => "NEEDS YOU",
            Group::Active => "ACTIVE",
            Group::Paused => "PAUSED",
        }
    }

    pub fn of(a: &AutomationView, asks: &Asks<'_>) -> Group {
        if !needs(a, asks).is_empty() {
            Group::NeedsYou
        } else if a.enabled {
            Group::Active
        } else {
            Group::Paused
        }
    }
}

/// The sessions that ask the user something, by the automation each belongs to.
pub type Asks<'a> = BTreeMap<&'a str, Vec<&'a SessionRow>>;

/// What waits for an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker<'a> {
    /// The active run, held by a session of it.
    Run(&'a RunView),
    /// A session no run waits for: its run's script is over, or it is a conversation of the workspace.
    Session(&'a SessionRow),
}

/// Something only the user can settle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need<'a> {
    Answer(Asker<'a>),
    /// A cancel that cannot end the run's processes.
    StuckCancel(&'a RunView),
    Clock,
    /// Its history cannot be read, for this reason.
    History(&'a str),
    /// A failure or a finding nobody opened.
    Unopened(&'a RunView),
    Stale,
}

impl Need<'_> {
    /// How soon it is worth the user's time, the least first.
    fn rank(self) -> u8 {
        match self {
            Need::Answer(_) => 0,
            Need::StuckCancel(_) => 1,
            Need::Clock => 2,
            Need::History(_) => 3,
            Need::Unopened(_) => 4,
            Need::Stale => 5,
        }
    }
}

/// Where `a` stands in the tab: by its group, then the more pressing need, then the latest to move.
pub fn order(a: &AutomationView, asks: &Asks<'_>) -> (Group, u8, std::cmp::Reverse<Option<i64>>) {
    let need = needs(a, asks).first().map_or(0, |need| need.rank());
    (Group::of(a, asks), need, std::cmp::Reverse(moved_ms(a)))
}

/// What `a` needs, most pressing first.
pub fn needs<'a>(a: &'a AutomationView, asks: &Asks<'a>) -> Vec<Need<'a>> {
    let waiting = a.active.as_ref().filter(|r| r.status == RunStatus::Waiting);
    let held = |row: &SessionRow| {
        let run = row.automation.as_ref().and_then(|of| of.run.as_ref());
        waiting.is_some_and(|w| run.is_some_and(|run| run.id == w.id))
    };
    let alone = asks.get(a.id.as_str()).into_iter().flatten().copied().filter(|row| !held(row));
    let asks = waiting.map(Asker::Run).into_iter().chain(alone.map(Asker::Session)).map(Need::Answer);
    let stuck = a.active.iter().filter(|r| r.stuck_cancel).map(Need::StuckCancel);
    let unopened = a.unresolved.iter().rev().map(Need::Unopened);
    let clock = a.clock_error.then_some(Need::Clock);
    let history = a.history_error.as_deref().map(Need::History);
    asks.chain(stuck).chain(clock).chain(history).chain(unopened).chain(a.stale.then_some(Need::Stale)).collect()
}

/// When it last did something.
pub fn moved_ms(a: &AutomationView) -> Option<i64> {
    a.active.iter().chain(&a.latest).map(|r| r.at_ms).max()
}

/// What starting a run now does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Free,
    /// Its policy cancels the run under way first.
    Replaces,
}

/// None while nothing can start: nothing is applied, or the run under way is not one to replace.
pub fn starts(a: &AutomationView) -> Option<Start> {
    let applied = a.applied.as_ref()?;
    match &a.active {
        None => Some(Start::Free),
        Some(run) => {
            let ending = matches!(run.status, RunStatus::Settling | RunStatus::Canceling);
            (applied.cancels_previous && !ending).then_some(Start::Replaces)
        }
    }
}

/// How far a new automation is from being scheduled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    /// Nothing was applied yet.
    Draft,
    /// Applied, and never enabled.
    Ready,
}

pub fn setup(a: &AutomationView) -> Option<Setup> {
    match (&a.applied, a.ever_enabled) {
        (None, _) => Some(Setup::Draft),
        (Some(_), false) => Some(Setup::Ready),
        (Some(_), true) => None,
    }
}

/// What a run says of itself in one line: its report and how it failed, else what became of it.
pub fn run_says(run: &RunView) -> String {
    let last = run.last_attempt();
    let summary = last.and_then(|a| a.summary.as_deref());
    let reason = last.and_then(|a| a.reason.as_deref()).filter(|_| matches!(run.status, RunStatus::Failed | RunStatus::Retrying));
    match (summary, reason, run.status) {
        (Some(summary), Some(reason), _) => format!("{summary} ({reason})"),
        (Some(says), None, _) | (None, Some(says), _) => says.to_owned(),
        (None, None, RunStatus::Waiting) => "waiting on your answer".to_owned(),
        (None, None, RunStatus::Quiet) => "nothing to report".to_owned(),
        (None, None, RunStatus::Missed) => "its time passed before it could start".to_owned(),
        (None, None, RunStatus::Skipped) => "the run before it was still going".to_owned(),
        (None, None, status) => status.label().to_owned(),
    }
}

/// The row's `›` line: what it needs, what it is doing, or how it last went while it is scheduled.
pub fn says(a: &AutomationView, asks: &Asks<'_>) -> Option<String> {
    let waits = |run: &RunView| match run.last_attempt().and_then(|a| a.summary.as_deref()) {
        Some(summary) => format!("waiting on your answer ({summary})"),
        None => "waiting on your answer".to_owned(),
    };
    let need = needs(a, asks).first().map(|need| match need {
        Need::Answer(Asker::Run(run)) => waits(run),
        Need::Answer(Asker::Session(_)) => "waiting on your answer".to_owned(),
        Need::StuckCancel(_) => "its cancel cannot finish".to_owned(),
        Need::Clock => "clock error".to_owned(),
        Need::History(_) => "can’t read its runs".to_owned(),
        Need::Unopened(run) => run_says(run),
        Need::Stale => "no recent success".to_owned(),
    });
    let doing = || a.active.as_ref().map(|r| r.status.label().to_owned());
    let set = || {
        setup(a).map(|setup| match setup {
            Setup::Draft => "not scheduled yet".to_owned(),
            Setup::Ready => "ready to enable".to_owned(),
        })
    };
    let did = || a.latest.as_ref().filter(|_| a.enabled).map(run_says);
    need.or_else(doing).or_else(set).or_else(did)
}

/// The clock on this Mac's wall, `zone` giving its offset from UTC in minutes at an instant.
#[derive(Clone, Copy)]
pub struct Clock<'a> {
    pub now_ms: i64,
    pub zone: &'a dyn Fn(i64) -> i32,
}

impl Clock<'_> {
    fn local(&self, at_ms: i64) -> Option<LocalDateTime> {
        LocalDateTime::from_epoch_secs(at_ms.div_euclid(1000), (self.zone)(at_ms))
    }

    /// How many days after today `at_ms` falls.
    fn days(&self, at_ms: i64) -> i64 {
        let day = |ms: i64| (ms + i64::from((self.zone)(ms)) * MINUTE_MS).div_euclid(DAY_MS);
        day(at_ms) - day(self.now_ms)
    }

    pub fn time(&self, at_ms: i64) -> String {
        self.local(at_ms).map(|t| format!("{:02}:{:02}", t.hour, t.minute)).unwrap_or_default()
    }

    /// `Today`, `Yesterday`, else `10 Dec`, with its year once that is not this one.
    pub fn day(&self, at_ms: i64) -> String {
        match self.days(at_ms) {
            0 => return "Today".to_owned(),
            -1 => return "Yesterday".to_owned(),
            1 => return "Tomorrow".to_owned(),
            _ => {}
        }
        let (Some(at), Some(now)) = (self.local(at_ms), self.local(self.now_ms)) else { return String::new() };
        let month = MONTHS[usize::from(at.month.saturating_sub(1)) % MONTHS.len()];
        if at.year == now.year { format!("{:02} {month}", at.day) } else { format!("{:02} {month} {}", at.day, at.year) }
    }

    /// `Today 09:00`.
    pub fn moment(&self, at_ms: i64) -> String {
        format!("{} {}", self.day(at_ms), self.time(at_ms))
    }

    /// When something comes: its time while that is today, else how long off it is.
    pub fn next(&self, at_ms: i64) -> String {
        if self.days(at_ms) == 0 && at_ms > self.now_ms { self.time(at_ms) } else { self.until(at_ms) }
    }

    /// How long until `at_ms`, in its largest whole unit.
    pub fn until(&self, at_ms: i64) -> String {
        ago(at_ms, self.now_ms)
    }

    pub fn ago(&self, at_ms: i64) -> String {
        ago(self.now_ms, at_ms)
    }
}

/// The row's last line: its schedule and what comes next.
pub fn schedule(a: &AutomationView, clock: Clock<'_>) -> Option<String> {
    let brief = &a.applied.as_ref()?.brief;
    let retry = a.active.as_ref().and_then(|r| r.retry_ms).map(|at| format!("retrying in {}", clock.until(at)));
    let next = || a.next_ms.filter(|_| a.enabled).map(|at| format!("next {}", clock.next(at)));
    Some(retry.or_else(next).map_or_else(|| brief.clone(), |then| format!("{brief} · {then}")))
}

/// A span as `2s`, `3m 10s`, `1h 4m`.
pub fn lasted(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, 0) => format!("{m}m"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, 0, _) => format!("{h}h"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

/// A policy's span in its largest whole unit: `6h`, `90m`.
pub fn span(ms: i64) -> String {
    let units = [(DAY_MS, "d"), (HOUR_MS, "h"), (MINUTE_MS, "m"), (1000, "s")];
    let whole = units.iter().find(|(unit, _)| ms >= *unit && ms % unit == 0);
    whole.map_or_else(|| format!("{ms}ms"), |(unit, name)| format!("{}{name}", ms / unit))
}

/// How long `attempt` ran, until now while it runs.
pub fn ran_ms(attempt: &AttemptView, now_ms: i64) -> Option<i64> {
    let ended = attempt.ended_ms.or_else(|| (!attempt.status.settled()).then_some(now_ms))?;
    Some(ended - attempt.started_ms?)
}

fn run_ms(run: &RunView, now_ms: i64) -> Option<i64> {
    let ran: Vec<i64> = run.attempts.iter().filter_map(|a| ran_ms(a, now_ms)).collect();
    (!ran.is_empty()).then(|| ran.iter().sum())
}

pub fn sessions(n: usize) -> String {
    if n == 1 { "1 session".to_owned() } else { format!("{n} sessions") }
}

/// A run's right-hand facts: `3m 10s · 1 session`.
pub fn run_facts(run: &RunView, now_ms: i64) -> String {
    let Some(ran) = run_ms(run, now_ms) else { return String::new() };
    let live = !run.status.settled();
    let ran = if live && ran >= MINUTE_MS { ago(now_ms, now_ms - ran) } else { lasted(ran) };
    match run.sessions().count() {
        0 => format!("{ran} · script"),
        n => format!("{ran} · {}", sessions(n)),
    }
}

/// What its policy does, in the order the schedule card says it.
pub fn policy(applied: &AppliedView) -> Vec<String> {
    if applied.schedule.is_empty() {
        return retries(applied).into_iter().collect();
    }
    let asleep = match (applied.skips_missed, applied.max_lateness_ms) {
        (true, _) => "if asleep, skip".to_owned(),
        (false, Some(late)) => format!("if asleep, run once within {}", span(late)),
        (false, None) => "if asleep, run once".to_owned(),
    };
    [asleep].into_iter().chain(retries(applied)).collect()
}

fn retries(applied: &AppliedView) -> Option<String> {
    match applied.retries {
        0 => None,
        1 => Some("1 retry".to_owned()),
        n => Some(format!("{n} retries")),
    }
}

/// The script the command names: its first argument that is a file of the workspace's, else the program.
pub fn script(command: &[String]) -> &str {
    let file = |arg: &&String| !arg.starts_with('-') && arg.contains('.');
    let named = command.iter().skip(1).find(file).or_else(|| command.first());
    named.map_or("", |arg| arg.rsplit('/').next().unwrap_or(arg))
}

/// Which runs the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunFilter {
    #[default]
    All,
    Attention,
    Failed,
    Quiet,
    /// Missed and skipped slots.
    NotRun,
}

impl RunFilter {
    pub const ALL: [RunFilter; 5] = [RunFilter::All, RunFilter::Attention, RunFilter::Failed, RunFilter::Quiet, RunFilter::NotRun];

    pub fn label(self) -> &'static str {
        match self {
            RunFilter::All => "All",
            RunFilter::Attention => "Attention",
            RunFilter::Failed => "Failed",
            RunFilter::Quiet => "Quiet",
            RunFilter::NotRun => "Not run",
        }
    }

    pub fn admits(self, run: &RunView) -> bool {
        match self {
            RunFilter::All => true,
            RunFilter::Attention => matches!(run.status, RunStatus::Attention | RunStatus::Waiting),
            RunFilter::Failed => matches!(run.status, RunStatus::Failed | RunStatus::Retrying),
            RunFilter::Quiet => run.status == RunStatus::Quiet,
            RunFilter::NotRun => matches!(run.status, RunStatus::Missed | RunStatus::Skipped),
        }
    }
}

/// A line of the run list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// The run at this place.
    Run(usize),
    /// The quiet runs from `first` on, `count` of them, behind one line, which `open` shows under it.
    Quiet { first: usize, count: usize, open: bool },
}

/// `runs` (newest first) as lines. A streak of quiet runs shows its newest and folds the others, two or more, unless the
/// list is of quiet runs alone; `opened` holds the number of the newest run of each fold the user opened.
pub fn lines(runs: &[&RunView], folds: bool, opened: &BTreeSet<u64>) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut at = 0;
    while at < runs.len() {
        lines.push(Line::Run(at));
        let quiet = |i: &usize| runs.get(*i).is_some_and(|r| r.status == RunStatus::Quiet);
        let streak = if folds && quiet(&at) { (at + 1..).take_while(quiet).count() } else { 0 };
        at += 1;
        if streak < 2 {
            continue;
        }
        let open = opened.contains(&runs[at].number);
        lines.push(Line::Quiet { first: at, count: streak, open });
        if open {
            lines.extend((at..at + streak).map(Line::Run));
        }
        at += streak;
    }
    lines
}

/// The conversations at rest an overview lists before it folds the older ones.
const CHATS_AT_REST: usize = 3;

/// `chats` (newest first) as an overview lists them, and those it folds: past the newest few, each one at rest.
pub fn folded(chats: Vec<&SessionRow>, at_rest: impl Fn(&SessionRow) -> bool) -> (Vec<&SessionRow>, Vec<&SessionRow>) {
    let mut resting = 0;
    chats.into_iter().partition(|r| {
        let rests = at_rest(r);
        resting += usize::from(rests);
        !rests || resting <= CHATS_AT_REST
    })
}

/// What a fold of `runs` says: how many, their days, and how long they took on average.
pub fn quiet_says(runs: &[&RunView], clock: Clock<'_>) -> (String, String) {
    let (Some(newest), Some(oldest)) = (runs.first(), runs.last()) else { return Default::default() };
    let (from, to) = (clock.day(oldest.due_ms()), clock.day(newest.due_ms()));
    let days = if from == to { from } else { format!("{from} – {to}") };
    let ran: Vec<i64> = runs.iter().filter_map(|r| run_ms(r, clock.now_ms)).collect();
    let average = ran.iter().sum::<i64>().checked_div(ran.len() as i64).map(|ms| format!("avg {}", lasted(ms)));
    let with = if runs.iter().all(|r| r.sessions().next().is_none()) { "script" } else { "with sessions" };
    let facts = average.map_or_else(String::new, |average| format!("{average} · {with}"));
    (format!("{} quiet runs · {days}", runs.len()), facts)
}

/// The sessions an automation owns: those its daemon marked or that work in one's workspace (`owned`), and every worker
/// below them, on any machine and promoted or not.
pub fn isolated(rows: &[SessionRow], owned: impl Fn(&SessionRow) -> bool) -> BTreeSet<SessionId> {
    let mut apart: BTreeSet<SessionId> = rows.iter().filter(|r| owned(r)).map(|r| r.id.clone()).collect();
    if apart.is_empty() {
        return apart;
    }
    let mut below: BTreeMap<&SessionId, Vec<&SessionId>> = BTreeMap::new();
    for row in rows {
        if let Some(parent) = &row.spawned_by {
            below.entry(parent).or_default().push(&row.id);
        }
    }
    let mut pending: Vec<SessionId> = apart.iter().cloned().collect();
    while let Some(id) = pending.pop() {
        for &child in below.get(&id).into_iter().flatten() {
            if apart.insert(child.clone()) {
                pending.push(child.clone());
            }
        }
    }
    apart
}

#[cfg(test)]
mod tests;
