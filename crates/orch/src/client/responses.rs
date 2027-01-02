//! Only handshakes, level-triggered waits and tokenized watches can be sent again after a handoff.

use super::{RETIRE, await_replacement, write_request};
use crate::{
    OrchConfig,
    protocol::{Envelope, Request, Response},
};
use ccm_core::transport::local::connect_socket;
use std::io::{BufRead, BufReader, ErrorKind};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub struct Responses {
    reader: BufReader<UnixStream>,
    repeat: Option<Repeat>,
    /// Kept here because macOS refuses to set a read timeout on a stream whose peer has closed.
    limit: Option<Duration>,
    watching: bool,
    /// A wait can reconnect through multiple outages until it receives its terminal response.
    settled: bool,
}

struct Repeat {
    cfg: OrchConfig,
    envelope: Envelope,
    since: Instant,
}

impl Responses {
    pub(super) fn send(
        stream: UnixStream,
        cfg: &OrchConfig,
        envelope: Envelope,
    ) -> Result<Self, String> {
        let written = write_request(&stream, &envelope);
        let repeat = matches!(
            envelope.request,
            Request::Hello
                | Request::Wait(_)
                | Request::Watch { .. }
                | Request::Archive { .. }
        )
        .then(|| Repeat {
            cfg: cfg.clone(),
            envelope,
            since: Instant::now(),
        });
        // A repeatable request the daemon left before reading shows up as the stream's end instead.
        if repeat.is_none() {
            written?;
        }
        Ok(Self {
            reader: BufReader::new(stream),
            repeat,
            limit: None,
            watching: false,
            settled: false,
        })
    }

    pub fn deadline(mut self, limit: Duration) -> Responses {
        self.reader.get_ref().set_read_timeout(Some(limit)).ok();
        self.limit = Some(limit);
        self
    }

    /// For the client that holds the replacement lock itself: a retry would wait for its own lock.
    pub(super) fn unrepeated(mut self) -> Responses {
        self.repeat = None;
        self
    }

    /// Only a wait may retry an unannounced outage before the replacement is listening.
    fn dropped(&mut self) -> bool {
        let Some(repeat) = &self.repeat else {
            return false;
        };
        if matches!(repeat.envelope.request, Request::Wait(_)) {
            return !self.settled;
        }
        !std::mem::replace(&mut self.settled, true)
            && await_replacement(&repeat.cfg).is_ok()
            && connect_socket(&repeat.cfg.socket()).is_ok()
    }

    fn resume(&mut self) -> Result<Option<Response>, String> {
        let Some(repeat) = self.repeat.as_mut() else {
            return Err("this request cannot be sent again".into());
        };
        let mut replacement = None;
        let waiting = matches!(repeat.envelope.request, Request::Wait(_));
        let budget = if waiting {
            Duration::from_secs(60)
        } else {
            RETIRE
        };
        let timeout = match &repeat.envelope.request {
            Request::Wait(spec) => spec
                .timeout_ms
                .map(|ms| Duration::from_millis(ms).saturating_sub(repeat.since.elapsed())),
            _ => None,
        };
        let budget = timeout.map_or(budget, |d| d.min(budget));
        let started = Instant::now();
        ccm_core::timing::poll_every(budget, Duration::from_millis(50), || {
            let Ok(stream) = connect_socket(&repeat.cfg.socket()) else {
                return false;
            };
            stream.set_read_timeout(self.limit).ok();
            if let Request::Wait(spec) = &mut repeat.envelope.request {
                let elapsed = u64::try_from(repeat.since.elapsed().as_millis()).unwrap_or(u64::MAX);
                spec.timeout_ms = spec.timeout_ms.map(|ms| ms.saturating_sub(elapsed));
                repeat.since = Instant::now();
            }
            if write_request(&stream, &repeat.envelope).is_err() {
                return false;
            }
            replacement = Some(stream);
            true
        });
        if replacement.is_none() && timeout.is_some_and(|limit| limit <= started.elapsed()) {
            self.settled = true;
            return Ok(Some(Response::Waited(crate::protocol::WaitReport {
                code: crate::protocol::code::QUIET,
                sessions: vec![],
            })));
        }
        let stream = replacement.ok_or_else(|| {
            format!(
                "no replacement daemon after {} seconds",
                started.elapsed().as_secs()
            )
        })?;
        self.reader = BufReader::new(stream);
        Ok(None)
    }
}

/// A workspace held for an archive. Its drop returns once the daemon let go, so the next archive finds it free.
pub struct Lease(pub(super) Responses);

impl Drop for Lease {
    fn drop(&mut self) {
        let reader = &mut self.0.reader;
        reader.get_ref().shutdown(Shutdown::Write).ok();
        // The daemon hangs up in turn after the release; the deadline ends the wait for one that never does.
        std::io::copy(reader, &mut std::io::sink()).ok();
    }
}

impl Iterator for Responses {
    type Item = Result<Response, String>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let mut text = String::new();
            let read = self.reader.read_line(&mut text);
            let ended = match &read {
                Ok(n) => *n == 0,
                Err(err) => err.kind() == ErrorKind::ConnectionReset,
            };
            if ended && self.dropped() {
                match self.resume() {
                    Ok(None) => continue,
                    Ok(Some(response)) => return Some(Ok(response)),
                    Err(why) => return Some(Err(why)),
                }
            }
            match read {
                Ok(0) => return None,
                Ok(_) => {}
                Err(err) => return Some(Err(format!("reading the daemon's answer: {err}"))),
            }
            let response = serde_json::from_str(text.trim()).map_err(|e| {
                format!(
                    "the daemon sent a line this ccm cannot read ({e}): {}",
                    text.trim()
                )
            });
            match response {
                Ok(Response::Reloading) if self.repeat.is_some() => match self.resume() {
                    Ok(None) => continue,
                    Ok(Some(response)) => return Some(Ok(response)),
                    Err(why) => return Some(Err(why)),
                },
                Ok(Response::Watching { .. }) if self.watching => continue,
                Ok(Response::Watching { .. }) => self.watching = true,
                _ => {}
            }
            self.settled = true;
            return Some(response);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Responses;
    use crate::OrchConfig;
    use crate::protocol::{Envelope, LINE_MAX, LINE_MIN, Request, WaitSpec};
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::time::Duration;

    #[test]
    fn a_wait_written_to_a_closed_stream_reaches_the_replacement_with_its_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = OrchConfig::in_dir(dir.path());
        cfg.prepare_runtime().unwrap();
        let replacement = UnixListener::bind(cfg.socket()).unwrap();
        let (stream, old) = UnixStream::pair().unwrap();
        drop(old);
        let envelope = Envelope {
            build: cfg.build_id.clone(),
            protocol_min: LINE_MIN,
            protocol_max: LINE_MAX,
            roots: None,
            watch_id: None,
            expected_build: None,
            request: Request::Wait(WaitSpec::default()),
        };
        let mut responses = Responses::send(stream, &cfg, envelope)
            .unwrap()
            .deadline(Duration::from_millis(50));
        // The replacement never answers, so only the deadline ends the read.
        let answer = responses.next();
        assert!(
            matches!(&answer, Some(Err(why)) if why.contains("reading the daemon's answer")),
            "{answer:?}"
        );
        let (resent, _) = replacement.accept().unwrap();
        let mut line = String::new();
        BufReader::new(resent).read_line(&mut line).unwrap();
        assert!(line.contains("\"wait\""), "{line}");
    }
}
