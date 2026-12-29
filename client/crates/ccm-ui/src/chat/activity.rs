//! The activity row above the box (`row_line`): what the turn is doing, its clocks and how the last one ended, from the
//! host's `Activity` and the time passed in. The row re-renders once a second only while a clock shows
//! (`RowLine::next_tick_ms`).

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Activity, HostPhase, RunState, TurnOutcome};
use ccm_domain::machines::queue::WAITING_TASKS;

use super::notice::servers;
use super::tasks::waiting_phrase;
use crate::transcript::cards::pretty_name;

/// The row's mark before its phrase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// The dot in the working tone: the turn is running.
    Working,
    /// The dot in the warning tone: waiting on the user, or background work after a turn.
    Still,
    /// ✓ after a turn that finished.
    Done,
    None,
}

/// One clock on the row: counting up from a start, or down to a retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tick {
    Since(i64),
    Until(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowLine {
    pub icon: Icon,
    pub phrase: String,
    /// A retry's countdown inside the phrase, drawn in tabular figures.
    pub countdown: Option<String>,
    pub tokens: Option<String>,
    pub cause: Option<String>,
    pub step_time: Option<String>,
    /// Right-aligned: the whole turn's clock.
    pub turn_time: Option<String>,
    pub background: Option<String>,
    /// How the finished turn ended, on its line: its phrase draws dim rather than in the text colour.
    pub ended: Option<TurnOutcome>,
    /// The turn is writing its reply (the `responding` step).
    pub writing: bool,
    ticks: Vec<Tick>,
}

impl RowLine {
    fn new(icon: Icon, phrase: String) -> RowLine {
        RowLine {
            icon,
            phrase,
            countdown: None,
            tokens: None,
            cause: None,
            step_time: None,
            turn_time: None,
            background: None,
            ended: None,
            writing: false,
            ticks: Vec::new(),
        }
    }

    /// The row's tooltip: everything it says, the turn's clock last.
    pub fn tooltip(&self) -> String {
        let parts = [Some(&self.phrase), self.tokens.as_ref(), self.cause.as_ref(), self.step_time.as_ref(), self.background.as_ref()];
        let mut line: Vec<&str> = parts.into_iter().flatten().map(String::as_str).collect();
        line.extend(self.turn_time.as_deref());
        line.join(" · ")
    }

    /// How long until a clock on the row shows another figure, from `now_ms`; none while no clock shows.
    pub fn next_tick_ms(&self, now_ms: i64) -> Option<i64> {
        self.ticks
            .iter()
            .map(|tick| match *tick {
                Tick::Since(from) => since_tick_ms(from, now_ms),
                Tick::Until(at) => {
                    let left = at - now_ms;
                    let shown = shown_secs(left);
                    if left <= 1000 { left.max(1) } else { left - (shown - 1) * 1000 }
                }
            })
            .min()
    }
}

/// How long until a clock counting up from `from` shows another figure: `format_duration` rounds up, so a shown second
/// ends just past each whole one.
pub(crate) fn since_tick_ms(from: i64, now_ms: i64) -> i64 {
    let elapsed = now_ms - from;
    shown_secs(elapsed) * 1000 + 1 - elapsed
}

fn shown_secs(ms: i64) -> i64 {
    ((ms + 999).div_euclid(1000)).max(1)
}

/// `1s`, `59s`, `1m 04s`, `2h 3m`: whole seconds rounded up, never under one.
pub fn format_duration(ms: i64) -> String {
    let total = shown_secs(ms);
    match total {
        0..60 => format!("{total}s"),
        60..3600 => format!("{}m {:02}s", total / 60, total % 60),
        _ => format!("{}h {}m", total / 3600, total % 3600 / 60),
    }
}

/// `12,345`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Why a retry waits, named for who answers.
fn cause(cause: Option<&str>, provider: Provider) -> String {
    let (theirs, them) = servers(provider);
    match cause {
        Some("server") => format!("{theirs} had a problem"),
        Some("rate_limited") if provider == Provider::OpenCode => format!("{theirs} asked to slow down"),
        Some("rate_limited") => format!("{} asked to slow down", provider.who()),
        Some("unreachable") => format!("Couldn't reach {them}"),
        _ => "The last try failed".into(),
    }
}

/// What a turn waits for that no try of its own ends: OpenCode's service, which runs it, is away.
fn paused(cause: Option<&str>) -> Option<(Icon, &'static str)> {
    match cause? {
        "service_restarting" => Some((Icon::Working, "OpenCode's service stopped answering; starting it again")),
        "service_stopped" => Some((Icon::Still, "OpenCode's service is stopped; your next message resumes this turn")),
        _ => None,
    }
}

fn end_line(outcome: TurnOutcome, took_ms: i64) -> String {
    let d = format_duration(took_ms);
    match outcome {
        TurnOutcome::Done => format!("Done in {d}"),
        TurnOutcome::Stopped => format!("Stopped after {d}"),
        TurnOutcome::Failed => format!("Failed after {d}"),
    }
}

/// The row for a session whose host is at `phase` with its turn at `run`; `None` draws the row empty (it keeps its
/// height either way).
pub fn row_line(activity: Option<&Activity>, phase: HostPhase, run: RunState, provider: Provider, now_ms: i64) -> Option<RowLine> {
    if phase == HostPhase::Starting {
        return Some(RowLine::new(Icon::Working, format!("Starting {}…", provider.who())));
    }
    let a = activity.filter(|_| phase == HostPhase::Live)?;
    let label = a.label.as_deref();
    let paused = paused(a.retry_cause.as_deref());
    let step = match (run, label) {
        (RunState::RequiresAction, _) => Some(Step::Waiting),
        (_, Some("retrying")) => Some(paused.map_or(Step::Retrying, |(_, says)| Step::Phrase(says.into()))),
        (_, Some("compacting")) => Some(Step::Phrase("Compacting the conversation".into())),
        // Named tasks draw as the chip, beside the turn's end line.
        (_, Some("background")) if a.background_tasks.is_empty() => {
            Some(Step::Phrase(format!("{} is working in the background", provider.who())))
        }
        (_, Some("background")) => None,
        (_, Some("thinking")) => Some(Step::Thinking),
        (_, Some("responding")) => Some(Step::Writing),
        (_, Some(l)) if l.starts_with("tool:") => Some(Step::Phrase(format!("Running {}", pretty_name(&l["tool:".len()..])))),
        (_, Some(WAITING_TASKS)) => Some(Step::Phrase(waiting_phrase(&a.background_tasks).unwrap_or_else(|| "Working".into()))),
        _ if a.turn_since_ms.is_some() => Some(Step::Phrase("Working".into())),
        _ => None,
    };
    let Some(step) = step else { return ended(a, run) };
    let icon = if step == Step::Waiting { Icon::Still } else { paused.map_or(Icon::Working, |(icon, _)| icon) };
    let mut line = RowLine::new(icon, String::new());
    let step_since = a.since_ms.or(a.turn_since_ms);
    if let Some(turn) = a.turn_since_ms {
        line.turn_time = Some(format_duration(now_ms - turn));
        line.ticks.push(Tick::Since(turn));
    }
    let clock = |line: &mut RowLine, from: i64| {
        line.step_time = Some(format_duration(now_ms - from));
        line.ticks.push(Tick::Since(from));
    };
    match step {
        Step::Waiting => line.phrase = "Waiting for your answer".into(),
        Step::Retrying => {
            let (attempt, max) = a.retry.unwrap_or((1, 1));
            line.cause = Some(cause(a.retry_cause.as_deref(), provider));
            match a.retry_at_ms {
                Some(out) if now_ms < out => {
                    let left = format_duration(out - now_ms);
                    line.phrase = format!("Retrying in {left} (attempt {attempt} of {max})");
                    line.countdown = Some(left);
                    line.ticks.push(Tick::Until(out));
                }
                out => {
                    line.phrase = format!("Retrying (attempt {attempt} of {max})");
                    if let Some(from) = out.or(step_since) {
                        clock(&mut line, from);
                    }
                }
            }
        }
        Step::Thinking => {
            line.phrase = "Thinking".into();
            line.tokens = a.tokens.map(|n| format!("{} tokens", grouped(n)));
            step_since.into_iter().for_each(|from| clock(&mut line, from));
        }
        Step::Writing => {
            line.phrase = "Writing".into();
            line.writing = true;
            step_since.into_iter().for_each(|from| clock(&mut line, from));
        }
        Step::Phrase(phrase) => {
            line.phrase = phrase;
            step_since.into_iter().for_each(|from| clock(&mut line, from));
        }
    }
    Some(line)
}

/// The row's note while an Agy steer took prompts into the running turn: `1 message steered in`.
pub fn steered(prompts: usize) -> Option<String> {
    match prompts {
        0 => None,
        1 => Some("1 message steered in".into()),
        n => Some(format!("{n} messages steered in")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Waiting,
    Retrying,
    Thinking,
    Writing,
    Phrase(String),
}

/// Between turns: how the last one ended, and the work still running in the background (named tasks in the chip).
fn ended(a: &Activity, run: RunState) -> Option<RowLine> {
    let end = a.ended?;
    let background = (a.background > 0)
        .then(|| format!("{} {} running in the background", a.background, if a.background == 1 { "task" } else { "tasks" }));
    let chip = !a.background_tasks.is_empty();
    let icon = match (&background, end.outcome) {
        (Some(_), _) if run == RunState::Running => Icon::Working,
        (Some(_), _) => Icon::Still,
        (None, TurnOutcome::Done) => Icon::Done,
        (None, _) => Icon::None,
    };
    let mut line = RowLine::new(icon, end_line(end.outcome, end.took_ms));
    line.background = background.filter(|_| !chip);
    line.ended = Some(end.outcome);
    Some(line)
}

#[cfg(test)]
mod tests;
