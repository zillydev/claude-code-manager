//! A replacement may already own the lock by the time the caller receives the handoff.
use super::{OrchConfig, RETIRE, Starter, listening, send, start_and_connect};
use crate::lock::daemon_identity;
use crate::protocol::{LINE_MAX, LINE_MIN, Request, Response};
use std::time::{Duration, Instant};

pub(super) fn wait(
    cfg: &OrchConfig,
    start: Starter<'_>,
    previous: (i32, u64),
) -> Result<(), String> {
    let deadline = Instant::now() + RETIRE;
    let mut launched = false;
    let mut result = None;
    ccm_core::timing::poll_every(RETIRE, Duration::from_millis(50), || {
        let Some((pid, started)) = daemon_identity(cfg) else {
            if !launched {
                launched = true;
                let command = start();
                let config = cfg.clone();
                // A blocked service manager or readiness pipe must not extend the caller's deadline.
                if let Err(error) = std::thread::Builder::new()
                    .name("ccm-replacement".into())
                    .spawn(move || {
                        if let Err(why) = start_and_connect(&config, command) {
                            eprintln!("ccm: starting replacement daemon: {why}");
                        }
                    })
                {
                    result = Some(Err(error.to_string()));
                    return true;
                }
            }
            return false;
        };
        if pid == previous.0 || started == previous.1 {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        let Ok(Some(stream)) = listening(cfg) else {
            return false;
        };
        let Ok(replies) = send(stream, cfg, &Request::Hello) else {
            return false;
        };
        match replies.unrepeated().deadline(remaining).next() {
            Some(Ok(Response::Hello {
                checks_roots: true,
                protocol: LINE_MIN..=LINE_MAX,
                ..
            })) => {
                if daemon_identity(cfg) != Some((pid, started)) {
                    return false;
                }
                result = Some(Ok(()));
            }
            Some(Ok(Response::Error { message, .. })) => result = Some(Err(message)),
            Some(Ok(Response::Hello { .. })) => {
                result = Some(Err("the replacement daemon is incompatible".into()))
            }
            _ => return false,
        }
        true
    });
    result.unwrap_or_else(|| Err("no replacement daemon answered within 30 seconds".into()))
}
