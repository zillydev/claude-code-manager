//! Only level-triggered waits and tokenized watches can be sent again after a handoff.

use super::{RETIRE, write_request};
use crate::{
    OrchConfig,
    protocol::{Envelope, Request, Response},
};
use ccm_core::transport::local::connect_socket;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub struct Responses {
    reader: BufReader<UnixStream>,
    subscription: Option<Subscription>,
    watching: bool,
}

struct Subscription {
    cfg: OrchConfig,
    envelope: Envelope,
    since: Instant,
}

impl Responses {
    pub(super) fn new(stream: UnixStream, cfg: &OrchConfig, envelope: Envelope) -> Self {
        let subscription = matches!(envelope.request, Request::Wait(_) | Request::Watch { .. })
            .then(|| Subscription {
                cfg: cfg.clone(),
                envelope,
                since: Instant::now(),
            });
        Self {
            reader: BufReader::new(stream),
            subscription,
            watching: false,
        }
    }

    pub fn deadline(self, limit: Duration) -> Responses {
        self.reader.get_ref().set_read_timeout(Some(limit)).ok();
        self
    }

    fn resume(&mut self) -> Result<(), String> {
        let Some(sub) = self.subscription.as_mut() else {
            return Err("no subscription".into());
        };
        let mut replacement = None;
        ccm_core::timing::poll_until(RETIRE, || {
            replacement = connect_socket(&sub.cfg.socket()).ok();
            replacement.is_some()
        });
        let stream = replacement.ok_or("the replacement daemon did not start")?;
        if let Ok(limit) = self.reader.get_ref().read_timeout() {
            stream.set_read_timeout(limit).ok();
        }
        if let Request::Wait(spec) = &mut sub.envelope.request {
            let elapsed = u64::try_from(sub.since.elapsed().as_millis()).unwrap_or(u64::MAX);
            spec.timeout_ms = spec.timeout_ms.map(|ms| ms.saturating_sub(elapsed));
            sub.since = Instant::now();
        }
        write_request(&stream, &sub.envelope)?;
        self.reader = BufReader::new(stream);
        Ok(())
    }
}

impl Iterator for Responses {
    type Item = Result<Response, String>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let mut text = String::new();
            match self.reader.read_line(&mut text) {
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
                Ok(Response::Reloading) if self.subscription.is_some() => {
                    if let Err(why) = self.resume() {
                        return Some(Err(why));
                    }
                }
                Ok(Response::Watching { .. }) if self.watching => continue,
                Ok(Response::Watching { .. }) => {
                    self.watching = true;
                    return Some(response);
                }
                _ => return Some(response),
            }
        }
    }
}
