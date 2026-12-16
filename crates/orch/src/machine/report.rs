//! Session summaries for `wait` and `ls`.

use std::collections::BTreeMap;

use super::Millis;
use super::answer::card_view;
use super::session::{Outcome, Session};
use crate::protocol::{Listing, LsSpec, NoteView, Row, SessionReport, State, WaitReport, Wake};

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
    let failure = match &s.outcome {
        Outcome::Failed(why) | Outcome::HostDied(why) => Some(why.clone()),
        Outcome::Done | Outcome::None => s.failure.clone(),
    };
    SessionReport {
        session: s.id.clone(),
        provider: s.provider,
        state: s.state,
        wake,
        read: format!("ccm session read {} --tail", s.id),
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

fn listed_state(s: &Session) -> State {
    if s.recovered_failure {
        State::Failed
    } else {
        s.state
    }
}

pub fn listing<'a>(
    sessions: impl Iterator<Item = &'a Session>,
    now: Millis,
    spec: LsSpec,
) -> Listing {
    let mut matches: Vec<_> = sessions.filter(|s| !spec.live || s.warm()).collect();
    // Both sources arrive in ID order, which breaks ties after state and longest elapsed.
    matches.sort_by_key(|s| {
        (
            listed_state(s),
            std::cmp::Reverse(now.saturating_sub(s.since)),
        )
    });
    let omitted = spec.truncate(&mut matches);
    let sessions = matches
        .into_iter()
        .map(|s| Row {
            session: s.id.clone(),
            parent: s.parent.clone(),
            provider: s.provider,
            model: s.model.clone(),
            effort: s.effort.clone(),
            state: listed_state(s),
            elapsed_ms: now.saturating_sub(s.since),
            step: s.step.clone().or_else(|| s.open_tool.clone()),
            background: s.background,
            rss_bytes: None,
            cwd: s.cwd.clone(),
            branch: None,
        })
        .collect();
    Listing {
        sessions,
        omitted,
        live_only: spec.live,
        ..Listing::default()
    }
}
