//! Where a session can be forked: a turn's address resolved to the point its CLI's fork takes, and what the last reply
//! kept ran on. Pure over a [`Doc`]; `docs/specs/2027-01-01-ccm-session-fork.md` has the table of cuts.

use std::collections::HashSet;

use anyhow::{anyhow, bail, Result};

use super::{Addr, Doc, Kind, Part, Turn};
use crate::session::render::RenderedTurn;
use crate::store::Provider;

/// What a reply ran on, and whether the model's turn ended with it or runs on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub ended: bool,
}

/// Where a fork ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    /// It keeps this turn, or with none the last finished one.
    Through(Option<Addr>),
    /// It keeps everything before this turn.
    Before(Addr),
}

/// A cut its CLI can make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkPoint {
    /// What the CLI's fork takes: a message's uuid, or a Codex turn's id.
    pub point: String,
    /// The last turn kept, as an index into [`Doc::turns`].
    pub last: usize,
    /// What the last reply kept ran on.
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// Whether `provider`'s CLI forks only where a turn of the model ended, so its fork points say which replies did.
pub fn cuts_turns(provider: Provider) -> bool {
    matches!(provider, Provider::Codex | Provider::OpenCode)
}

/// How many of `turns`, from the first, `outline` shows as one entry: consecutive assistant turns of one segment are one
/// reply, which a hook's line can split.
pub fn run_len<'a>(turns: impl IntoIterator<Item = &'a Turn>) -> usize {
    let mut turns = turns.into_iter();
    let Some(first) = turns.next() else { return 0 };
    if first.kind != Kind::Assistant {
        return 1;
    }
    1 + turns.take_while(|t| t.kind == Kind::Assistant && t.segment == first.segment).count()
}

/// A rendered turn's fork point and reply; `ends` holds the lines that end a model's turn.
pub(super) fn of_rendered(turn: &RenderedTurn, provider: Provider, ends: &HashSet<String>) -> (Option<String>, Option<Reply>) {
    let some = |uuid: &str| (!uuid.is_empty()).then(|| uuid.to_string());
    let own = |uuid: Option<&String>| uuid.filter(|_| !cuts_turns(provider)).and_then(|u| some(u));
    match turn {
        RenderedTurn::User { fork_uuid, .. } => (some(fork_uuid), None),
        RenderedTurn::Assistant { fork_uuid, model, effort, .. } => {
            let ended = if cuts_turns(provider) { !fork_uuid.is_empty() } else { ends.contains(fork_uuid) };
            (some(fork_uuid), Some(Reply { model: model.clone(), effort: effort.clone(), ended }))
        }
        RenderedTurn::Command { uuids, .. } => (own(uuids.first()), None),
        // Its output is a line of its own, which only the last uuid keeps.
        RenderedTurn::Bash { uuids, .. } => (own(uuids.last()), None),
        RenderedTurn::TaskNotification { uuid, .. } | RenderedTurn::PeerMessage { uuid, .. } => (own(Some(uuid)), None),
        _ => (None, None),
    }
}

/// The cut `at` (kept) or `before` (dropped) names, or with neither the default one.
pub fn cut(doc: &Doc, at: Option<&str>, before: Option<&str>) -> Result<Cut> {
    let resolve = |s: &str| {
        doc.resolve(s).map_err(|e| match &doc.forked_from {
            Some(parent) => anyhow!("{e}. This session is a fork that holds only its own turns: fork {parent} to cut at one it inherited"),
            None => e,
        })
    };
    match (at, before) {
        (Some(_), Some(_)) => bail!("--at and --before name two cuts: give one"),
        (Some(at), None) => Ok(Cut::Through(Some(resolve(at)?))),
        (None, Some(before)) => Ok(Cut::Before(resolve(before)?)),
        (None, None) => Ok(Cut::Through(None)),
    }
}

/// Resolves `cut` to a point `doc`'s CLI can fork at, or says why there is none and where the nearest one is.
pub fn fork_point(doc: &Doc, cut: Cut) -> Result<ForkPoint> {
    if let Cut::Through(Some(a)) | Cut::Before(a) = cut {
        if a.call.is_some() {
            let turn = doc.turns[a.turn].addr();
            bail!("{} is a tool call, and a fork keeps whole turns: name its turn, {turn}", doc.addr_str(a));
        }
    }
    let last = match cut {
        Cut::Through(None) => finished(doc)?,
        Cut::Through(Some(a)) => through(doc, a.turn)?,
        Cut::Before(a) => before(doc, a.turn)?,
    };
    let point = doc.turns[last].fork.clone().ok_or_else(|| anyhow!("turn {} has no fork point", named(doc, last)))?;
    let ran = doc.turns[..=last].iter().rev().filter_map(|t| t.reply.as_ref()).find(|r| r.model.is_some());
    let (model, effort) = ran.map(|r| (r.model.clone(), r.effort.clone())).unwrap_or_default();
    Ok(ForkPoint { point, last, model, effort })
}

/// The last turn kept by a fork through turn `at`: the end of its reply, as `outline` shows one.
fn through(doc: &Doc, at: usize) -> Result<usize> {
    let end = at + run_len(&doc.turns[at..]);
    if let Some(last) = (at..end).rev().find(|&i| doc.turns[i].fork.is_some()) {
        return Ok(last);
    }
    let turn = &doc.turns[at];
    let (cli, name) = (doc.provider.label(), named(doc, at));
    let why = match turn.kind {
        Kind::Assistant => format!("turn {name} has not finished, and {cli} forks only where a turn ended"),
        Kind::User if cuts_turns(doc.provider) => {
            format!("turn {name} is a prompt, and {cli} forks only where a turn ended: use --before {} to drop it and what follows", turn.addr())
        }
        kind => format!("no fork can end on turn {name} ({})", kind.label()),
    };
    bail!("{why}{}", nearest(doc, at));
}

/// The last turn kept by a fork before turn `at`.
fn before(doc: &Doc, at: usize) -> Result<usize> {
    for i in (0..at).rev() {
        let turn = &doc.turns[i];
        if turn.fork.is_some() {
            return Ok(i);
        }
        if matches!(turn.kind, Kind::User | Kind::Assistant) {
            let cli = doc.provider.label();
            bail!(
                "a fork before turn {} would also drop turn {}, since {cli} forks only where a turn ended{}",
                named(doc, at),
                named(doc, i),
                nearest(doc, at)
            );
        }
    }
    let name = named(doc, at);
    match &doc.forked_from {
        Some(parent) => bail!("turn {name} is the first this fork holds: fork {parent}, which holds the turns before it"),
        None => bail!("nothing comes before turn {name}: use `ccm session spawn` to start a new session"),
    }
}

/// The last reply that ended its turn, with what the user ran on their own after it.
fn finished(doc: &Doc) -> Result<usize> {
    let turns = &doc.turns;
    let Some(reply) = (0..turns.len()).rev().find(|&i| turns[i].fork.is_some() && ended(doc, i)) else {
        match &doc.forked_from {
            Some(parent) => bail!("this fork has no finished reply of its own: fork {parent}, which holds its earlier turns"),
            None => bail!("session {} has no finished reply to fork after{}", doc.session_id, nearest(doc, turns.len())),
        }
    };
    let mut last = reply;
    for (i, turn) in turns.iter().enumerate().skip(reply + 1) {
        match turn.kind {
            Kind::Bash | Kind::Recap | Kind::System | Kind::Summary => {}
            // One with no output went to the model, whose reply is not finished.
            Kind::Command if turn.parts.len() > 1 => {}
            _ => break,
        }
        if turn.fork.is_some() {
            last = i;
        }
    }
    Ok(last)
}

/// Whether the model's turn ended with reply `i`, or was stopped there.
fn ended(doc: &Doc, i: usize) -> bool {
    let turn = &doc.turns[i];
    let Some(reply) = &turn.reply else { return false };
    if reply.ended || cuts_turns(doc.provider) {
        return reply.ended;
    }
    let Some(next) = doc.turns.get(i + 1) else { return false };
    match next.kind {
        Kind::Interrupt | Kind::ApiError => true,
        // A line that recorded no stop reason; a prompt sent into a running turn comes after a call's result.
        Kind::User | Kind::Command | Kind::Bash => !matches!(turn.parts.last(), Some(Part::Call(_)) | None),
        _ => false,
    }
}

/// `#n <id>`, as every reader prints a turn.
pub fn named(doc: &Doc, i: usize) -> String {
    let turn = &doc.turns[i];
    if turn.id.is_empty() { format!("#{}", turn.n) } else { format!("#{} {}", turn.n, turn.id) }
}

/// Names the turn closest to `at` that a fork can end on, the earlier one first.
fn nearest(doc: &Doc, at: usize) -> String {
    let forks = |i: &usize| doc.turns.get(*i).is_some_and(|t| t.fork.is_some());
    match (0..at).rev().find(forks).or_else(|| (at + 1..doc.turns.len()).find(forks)) {
        Some(i) => format!(". The nearest turn it can end on is {}: --at {}", named(doc, i), doc.turns[i].addr()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests;
