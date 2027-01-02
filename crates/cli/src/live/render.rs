//! Human reports group each session with the next command, including the daemon's pinned or fallback read hint.
//! `--json` prints the daemon's lines directly.

use std::collections::BTreeSet;
use std::fmt::Write;

use claude_code_manager_core::store::paths::short_len;
use claude_code_manager_orch::protocol::{
    Listing, Response, Row, SendAction, SessionReport, State, WaitReport, Wake, WatchLine,
};

pub fn human(response: &Response) -> String {
    match response {
        Response::Automation { value } => format!("{value}\n"),
        Response::Reserved => "Workspace reserved\n".into(),
        Response::Reloading => "Daemon reloading\n".into(),
        Response::Hello { build, .. } => format!("daemon build {build}\n"),
        Response::Spawned { session, .. } | Response::Forked { session, .. } => {
            format!("{session}\n")
        }
        Response::Sent { session, action } => format!("{session}: {}\n", action_text(*action)),
        Response::Waited(report) => wait_report(report),
        Response::Answered { session, request } => format!("{session}: answered {request}\n"),
        Response::Stopped {
            session,
            interrupted: false,
            ..
        } => format!("{session}: no turn was running\n"),
        Response::Stopped {
            session,
            escalate_after_ms,
            ..
        } => {
            format!(
                "{session}: interrupted; its host ends in {} if the CLI ignores it\n",
                duration(*escalate_after_ms)
            )
        }
        Response::Closed { sessions } => format!(
            "closed {}\n",
            if sessions.is_empty() {
                "nothing".to_owned()
            } else {
                sessions.join(", ")
            }
        ),
        Response::Archived { sessions, archived } => format!(
            "{} {}\n",
            if *archived { "archived" } else { "unarchived" },
            sessions.join(", ")
        ),
        Response::Listing(listing) => table(listing),
        Response::Watching { sessions } if sessions.is_empty() => {
            "watching every session\n".to_owned()
        }
        Response::Watching { sessions } => format!("watching {}\n", sessions.join(", ")),
        Response::Watch(line) => watch_line(line),
        Response::Error { message, .. } => format!("error: {message}\n"),
    }
}

/// What `spawn` adds on stderr, so its stdout is the id alone.
pub fn spawned_note(response: &Response, cwd: &str) -> Option<String> {
    let Response::Spawned {
        session,
        provider,
        model,
        effort,
    } = response
    else {
        return None;
    };
    let settings: Vec<&str> = [model.as_deref(), effort.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let settings = if settings.is_empty() {
        String::new()
    } else {
        format!(" ({})", settings.join(", "))
    };
    Some(format!(
        "spawned {} session {session}{settings} in {cwd}; next: ccm session wait {session}\n",
        provider.as_str()
    ))
}

/// What `fork` adds on stderr: the turn the copy ends on, the next command, and a line for each repair.
pub fn forked_note(response: &Response) -> Option<String> {
    let Response::Forked {
        session,
        from,
        provider,
        turn,
        turn_id,
        repairs,
    } = response
    else {
        return None;
    };
    // A turn with no id goes by its number.
    let id = if *turn_id == turn.to_string() {
        String::new()
    } else {
        format!(" {turn_id}")
    };
    let mut note = format!(
        "forked {from} through #{turn}{id} ({}, cold); next: ccm session send {session} ...\n",
        provider.as_str()
    );
    for repair in repairs {
        let _ = writeln!(note, "warning: {repair}");
    }
    Some(note)
}

fn action_text(action: SendAction) -> &'static str {
    match action {
        SendAction::Started => "started a turn",
        SendAction::Resumed => "resumed the session from its file and started a turn",
        SendAction::Queued => "queued behind the running turn",
        SendAction::Steered => "steered into the running turn",
        SendAction::Interrupted => "interrupted the running turn; the prompt runs now",
    }
}

fn wait_report(report: &WaitReport) -> String {
    report
        .sessions
        .iter()
        .map(session_block)
        .collect::<Vec<_>>()
        .join("\n")
}

fn session_block(s: &SessionReport) -> String {
    let mut out = format!(
        "{} · {} · {} — {}\n",
        s.session,
        s.provider.as_str(),
        state_text(s.state),
        wake_text(s.wake)
    );
    if let Some(card) = &s.card {
        let _ = writeln!(out, "  {} {}: {}", card.kind, card.request, card.text);
        for option in &card.options {
            let _ = writeln!(out, "    {option}");
        }
        let order = if card.kind == "questions" {
            " (one pick per question, in order)"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "  answer: ccm session answer {} {} <option>{order}",
            s.session, card.request
        );
    }
    for note in &s.notes {
        let _ = writeln!(out, "  note: {}", note.text);
        for q in &note.questions {
            let _ = writeln!(
                out,
                "    {}{}",
                q.title,
                if q.options.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", q.options.join(" / "))
                }
            );
        }
    }
    if s.wake == Wake::Note {
        let _ = writeln!(
            out,
            "  reply (optional): ccm session send {} --now <text>",
            s.session
        );
    }
    if let Some(failure) = &s.failure {
        let _ = writeln!(out, "  failure: {failure}");
    }
    if s.background > 0 {
        let _ = writeln!(
            out,
            "  background: {} command(s) still running; ccm session wait {} --idle waits for them",
            s.background, s.session
        );
    }
    if let Some(silent) = s.silent_ms {
        let tool = s
            .open_tool
            .as_deref()
            .map(|t| format!(", in {t}"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "  quiet for {}{tool}; re-issue the wait to keep waiting",
            duration(silent)
        );
    }
    let _ = writeln!(out, "  read: {}", s.read);
    out
}

fn wake_text(wake: Wake) -> &'static str {
    match wake {
        Wake::Done => "turn done",
        Wake::Question => "awaiting input",
        Wake::Note => "async note",
        Wake::Failed => "turn failed",
        Wake::HostDied => "host died",
        Wake::Quiet => "quiet",
        Wake::Timeout => "timed out",
        Wake::Pending => "still running",
    }
}

pub fn state_text(state: State) -> &'static str {
    match state {
        State::AwaitingInput => "awaiting input",
        State::Failed => "failed",
        State::Starting => "starting",
        State::Running => "running",
        State::BackgroundWork => "background work",
        State::Idle => "idle",
        State::Cold => "cold",
    }
}

/// `ls`: a question first, children under their parent, then the footer.
fn table(listing: &Listing) -> String {
    let reg = crate::registry::session_registry(false).unwrap_or_default();
    let index = reg.session_index();
    let ids: BTreeSet<&str> = listing
        .sessions
        .iter()
        .map(|r| r.session.as_str())
        .collect();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<16} {:<8} {:<18} {:>8} {:<14} {:>3} {:>8}  {:<40} SESSION",
        "STATE", "CLI", "MODEL", "FOR", "STEP", "BG", "RSS", "CWD"
    );
    let roots = listing
        .sessions
        .iter()
        .filter(|r| r.parent.as_deref().is_none_or(|p| !ids.contains(p)));
    for row in roots {
        rows(&mut out, row, &listing.sessions, 0, &index);
    }
    let disk = listing
        .free_disk_bytes
        .map(|b| format!(" · {} free", bytes(b)))
        .unwrap_or_default();
    let omitted = if listing.omitted > 0 {
        format!(" · {} omitted", listing.omitted)
    } else {
        String::new()
    };
    let offline = if listing.offline {
        " · daemon not running (from the journal)"
    } else {
        ""
    };
    let _ = writeln!(
        out,
        "{} session(s){omitted} · workers {}{disk}{offline}",
        listing.sessions.len(),
        bytes(listing.worker_bytes)
    );
    out
}

fn rows(
    out: &mut String,
    row: &Row,
    all: &[Row],
    depth: usize,
    index: &claude_code_manager_core::registry::SessionIndex<'_>,
) {
    let indent = if depth == 0 {
        String::new()
    } else {
        format!("{}└ ", "  ".repeat(depth - 1))
    };
    let name = row.model.as_deref().and_then(|m| m.rsplit('/').next());
    let model = [name, row.effort.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("/");
    let mut cwd = index
        .owner(std::path::Path::new(&row.cwd))
        .map_or_else(|| short_path(&row.cwd), |id| index.work[&id].label.clone());
    if let Some(branch) = &row.branch {
        let _ = write!(cwd, " ({branch})");
    }
    let rss = row.rss_bytes.map(bytes).unwrap_or_else(|| "-".into());
    let _ = writeln!(
        out,
        "{:<16} {:<8} {:<18} {:>8} {:<14} {:>3} {:>8}  {:<40} {indent}{}",
        state_text(row.state),
        row.provider.as_str(),
        cut(&model, 18),
        duration(row.elapsed_ms),
        cut(row.step.as_deref().unwrap_or("-"), 14),
        row.background,
        rss,
        cut(&cwd, 40),
        row.session
    );
    for child in all
        .iter()
        .filter(|r| r.parent.as_deref() == Some(row.session.as_str()) && depth < 8)
    {
        rows(out, child, all, depth + 1, index);
    }
}

fn watch_line(line: &WatchLine) -> String {
    let secs = line.at_ms / 1000;
    let short: String = line.session.chars().take(short_len(&line.session)).collect();
    let kind = format!("{:?}", line.kind).to_lowercase();
    let text = line.text.lines().next().unwrap_or_default();
    format!(
        "{:02}:{:02}:{:02}Z {short} {kind:<6} {}\n",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60,
        cut(text, 160)
    )
}

fn duration(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m{:02}s", s / 60, s % 60),
        _ => format!("{}h{:02}m", s / 3600, s / 60 % 60),
    }
}

fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

fn short_path(path: &str) -> String {
    let parts: Vec<&str> = path.rsplit('/').take(2).collect();
    parts.into_iter().rev().collect::<Vec<_>>().join("/")
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_code_manager_orch::protocol::CardView;
    use claude_code_manager_orch::Provider;

    fn parked(kind: &str) -> String {
        let card = CardView {
            request: "0-c".into(),
            kind: kind.into(),
            text: "q1: a\nq2: b".into(),
            options: vec!["q1: 1. x".into()],
        };
        let report = SessionReport {
            session: "s".into(),
            provider: Provider::Claude,
            state: State::AwaitingInput,
            wake: Wake::Question,
            read: "ccm session read s --tail".into(),
            failure: None,
            card: Some(card),
            notes: Vec::new(),
            background: 0,
            silent_ms: None,
            open_tool: None,
        };
        human(&Response::Waited(WaitReport {
            code: 2,
            sessions: vec![report],
        }))
    }

    #[test]
    fn a_card_of_questions_says_its_picks_go_one_per_question_in_order() {
        assert!(parked("questions").contains(
            "answer: ccm session answer s 0-c <option> (one pick per question, in order)"
        ));
        assert!(!parked("permission").contains("one pick per question"));
    }

    #[test]
    fn a_watched_session_goes_by_the_part_of_its_id_that_tells_it_apart() {
        let line = |session: &str| {
            let kind = claude_code_manager_orch::protocol::WatchKind::Card;
            human(&Response::Watch(WatchLine { at_ms: 0, session: session.into(), kind, text: "go".into() }))
        };
        assert!(line("ses_0d43eb1c2ffeAbCd").starts_with("00:00:00Z ses_0d43eb1c card"), "{}", line("ses_0d43eb1c2ffeAbCd"));
        assert!(line("da50b299-0885").starts_with("00:00:00Z da50b299 card"), "{}", line("da50b299-0885"));
    }

    #[test]
    fn a_stop_says_whether_it_interrupted_anything() {
        let stopped = |interrupted| {
            human(&Response::Stopped {
                session: "s".into(),
                escalate_after_ms: 10_000,
                interrupted,
            })
        };
        assert_eq!(stopped(false), "s: no turn was running\n");
        assert!(stopped(true).starts_with("s: interrupted; its host ends in 10s"));
    }
}
