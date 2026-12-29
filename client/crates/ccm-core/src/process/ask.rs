//! `ask_once`: one short-lived CLI run that answers a question and ends (`claude -p`'s `initialize`, `agy models`),
//! bounded by a deadline and run in a `ChildGroup` like every host, so it can never outlive the app. `converse` is the
//! same run for a CLI that is answered line by line (`codex app-server`'s handshake, then each page it lists).

use std::collections::VecDeque;
use std::io::Write;
use std::process::{Command, ExitStatus};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{ChildGroup, STDERR_TAIL, Spawned, each_line, keep_tail};
use crate::timing;
use crate::util::{lock, thread};

/// What the CLI said so far: a stdout line, or the end of stdout with the last lines of its stderr, and how it exited
/// when it did so at once.
pub enum Heard<'a> {
    Line(&'a str),
    End { stderr: &'a [String], status: Option<ExitStatus> },
}

/// Why a run gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskError {
    /// The CLI could not be started; `missing` when there is no such program.
    Start { missing: bool, why: String },
    /// `within` passed first, and the CLI was ended.
    TimedOut(Duration),
    /// `answer` decided on an error, or the CLI ended with it undecided (its last stderr line says why).
    Unanswered(String),
}

impl std::fmt::Display for AskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AskError::Start { why, .. } | AskError::Unanswered(why) => f.write_str(why),
            AskError::TimedOut(within) => write!(f, "no answer within {within:?}"),
        }
    }
}

/// Runs `command`, writes `lines` to its stdin (none closes it at once), and hands `answer` each stdout line, then the
/// end, until it decides; the CLI is then let go (stdin closed, `timing::CLOSE_GRACE` to exit) and its group ended.
/// Stdin stays open until then: Claude ends on stdin's end without answering what it has not finished.
pub fn ask_once<T>(
    command: Command,
    lines: &[String],
    within: Duration,
    mut answer: impl FnMut(Heard<'_>) -> Option<Result<T, String>>,
) -> Result<T, AskError> {
    let keep_open = !lines.is_empty();
    converse(command, lines, keep_open, within, |heard, _| answer(heard))
}

/// `ask_once`, where `answer` may also push lines onto its `Vec` to be written before the next line is heard; stdin
/// stays open from the start when `keep_open`, so `lines` may be none.
pub fn converse<T>(
    command: Command,
    lines: &[String],
    keep_open: bool,
    within: Duration,
    mut answer: impl FnMut(Heard<'_>, &mut Vec<String>) -> Option<Result<T, String>>,
) -> Result<T, AskError> {
    let deadline = Instant::now() + within;
    let Spawned { group, stdin, stdout, stderr } = ChildGroup::spawn(command, drop)
        .map_err(|e| AskError::Start { missing: e.kind() == std::io::ErrorKind::NotFound, why: e.to_string() })?;
    let tail = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL)));
    let (heard, hear) = mpsc::channel::<Option<String>>();
    let (err_done, err_ended) = mpsc::channel::<()>();
    let threads = thread("ccm-ask-stdout", move || {
        each_line(stdout, |line| drop(heard.send(Some(line.to_owned()))));
        heard.send(None).ok();
    })
    .and_then(|()| {
        let tail = Arc::clone(&tail);
        thread("ccm-ask-stderr", move || {
            keep_tail(stderr, &tail);
            drop(err_done);
        })
    });
    if let Err(err) = threads {
        group.terminate();
        return Err(AskError::Start { missing: false, why: format!("could not start the threads reading it: {err}") });
    }
    let mut stdin = keep_open.then_some(stdin);
    write(&mut stdin, lines);
    let mut said = Vec::new();
    let (decided, answered) = loop {
        match hear.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Some(line)) => {
                if let Some(decided) = answer(Heard::Line(&line), &mut said) {
                    break (decided.map_err(AskError::Unanswered), true);
                }
                write(&mut stdin, &std::mem::take(&mut said));
            }
            Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                err_ended.recv_timeout(timing::PIPE_DRAIN).ok();
                let stderr: Vec<String> = lock(&tail).iter().cloned().collect();
                let status = group.wait_timeout(timing::PIPE_DRAIN);
                let decided = answer(Heard::End { stderr: &stderr, status }, &mut said).unwrap_or_else(|| Err(unanswered(&stderr)));
                break (decided.map_err(AskError::Unanswered), true);
            }
            Err(RecvTimeoutError::Timeout) => break (Err(AskError::TimedOut(within)), false),
        }
    };
    drop(stdin);
    // A CLI that answered exits on stdin's end by itself (Claude in under a second); one that hung is ended now.
    if !answered || group.wait_timeout(timing::CLOSE_GRACE).is_none() {
        group.terminate();
    }
    decided
}

/// Writes `lines`; a CLI that already exited says why on stderr, which the end reports, so a failed write only closes
/// the pipe.
fn write(stdin: &mut Option<std::process::ChildStdin>, lines: &[String]) {
    for line in lines {
        if let Some(pipe) = stdin.as_mut()
            && pipe.write_all(format!("{line}\n").as_bytes()).and_then(|()| pipe.flush()).is_err()
        {
            *stdin = None;
        }
    }
}

fn unanswered(stderr: &[String]) -> String {
    match stderr.iter().rev().find(|l| !l.trim().is_empty()) {
        Some(last) => format!("it ended without answering: {last}"),
        None => "it ended without answering".to_owned(),
    }
}
