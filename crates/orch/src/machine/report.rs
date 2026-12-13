//! What a woken `wait` tells its caller about each session, and the `ls` rows: the state, the turn's capped reply with
//! where to read the rest, an open card as text, the turn's notes, background work and a quiet turn's silence.

use std::collections::BTreeMap;

use super::Millis;
use super::answer::card_view;
use super::session::{Outcome, Session};
use crate::protocol::{NoteView, REPLY_CAP, Row, SessionReport, WaitReport, Wake};

/// The report for `woke` (each session with its wake); its code is the most pressing wake's: a question or note (2),
/// then a failure (3), then quiet or a timeout (124), else done (0).
pub fn wait_report(
    woke: &[(String, Wake)],
    sessions: &BTreeMap<String, Session>,
    now: Millis,
) -> WaitReport {
    let rank = |w: Wake| match w {
        Wake::Question | Wake::Note => 4,
        Wake::Failed | Wake::HostDied => 3,
        Wake::Quiet | Wake::Timeout => 2,
        Wake::Done | Wake::Pending => 1,
    };
    let code = woke
        .iter()
        .map(|(_, w)| *w)
        .max_by_key(|w| rank(*w))
        .map_or(0, Wake::code);
    let reports = woke
        .iter()
        .filter_map(|(id, wake)| sessions.get(id).map(|s| session_report(s, *wake, now)))
        .collect();
    WaitReport {
        code,
        sessions: reports,
    }
}

fn session_report(s: &Session, wake: Wake, now: Millis) -> SessionReport {
    let (reply, truncated) = match &s.reply {
        Some(text) if text.chars().count() > REPLY_CAP => {
            (Some(text.chars().take(REPLY_CAP).collect()), true)
        }
        other => (other.clone(), false),
    };
    let failure = match &s.outcome {
        Outcome::Failed(why) | Outcome::HostDied(why) => Some(why.clone()),
        Outcome::Done | Outcome::None => s.failure.clone(),
    };
    SessionReport {
        session: s.id.clone(),
        provider: s.provider,
        state: s.state,
        wake,
        reply,
        truncated,
        read: format!("ccm session read {} --last", s.id),
        failure,
        card: s.cards.first().map(|c| card_view(c, &s.request_id(c))),
        notes: s
            .notes
            .iter()
            .map(|n| NoteView {
                text: n.text.clone(),
                questions: n.questions.clone(),
            })
            .collect(),
        background: s.background,
        silent_ms: (wake == Wake::Quiet).then(|| now.saturating_sub(s.last_wire)),
        open_tool: s.open_tool.clone(),
    }
}

/// `ls`'s rows, a question first, then by state, then the longest in it first.
pub fn rows<'a>(sessions: impl Iterator<Item = &'a Session>, now: Millis) -> Vec<Row> {
    let mut rows: Vec<Row> = sessions
        .map(|s| Row {
            session: s.id.clone(),
            parent: s.parent.clone(),
            provider: s.provider,
            model: s.model.clone(),
            effort: s.effort.clone(),
            state: s.state,
            elapsed_ms: now.saturating_sub(s.since),
            step: s.step.clone().or_else(|| s.open_tool.clone()),
            background: s.background,
            rss_bytes: None,
            cwd: s.cwd.clone(),
            branch: None,
        })
        .collect();
    rows.sort_by(|a, b| a.state.cmp(&b.state).then(b.elapsed_ms.cmp(&a.elapsed_ms)));
    rows
}
