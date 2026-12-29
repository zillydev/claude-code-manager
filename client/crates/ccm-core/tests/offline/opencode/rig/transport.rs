//! The transport between the translator and the service: its call thread, one call at a time, and its event stream.

use std::collections::VecDeque;

use ccm_core::service_driver::{Heard, Say};
use serde_json::Value;

use super::super::model::Power;
use super::Rig;

/// Where the event stream is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Link {
    /// Open; `told` once the wire heard so.
    Open { told: bool },
    /// Ended; `told` once the wire heard that the service was stopped on purpose.
    Ended { told: bool },
}

impl Rig {
    /// The call thread takes the next call, or sees to the one it has. Whether it did anything.
    pub fn serve(&mut self) -> bool {
        match &self.flight {
            Some((_, None)) => {}
            Some(_) => return false,
            None => {
                let Some(said) = self.says.pop_front() else { return false };
                self.flight = Some((said, None));
            }
        }
        let Some((said, _)) = self.flight.take() else { return false };
        let open = self.link == Link::Open { told: true };
        let answer = match &said {
            Say::Start => {
                self.start = true;
                return true;
            }
            Say::Holders { id } => {
                let programs = self.service.private.iter().map(|(_, h)| h.clone()).collect();
                Heard::Holders { id: *id, programs }
            }
            Say::Call(call) if open => {
                self.judge(call);
                if self.reads_session(call) {
                    let void = self.watch.void_reads > 0;
                    self.watch.void_reads -= usize::from(void);
                    self.watch.reading = Some(self.busy().filter(|_| self.service.private.is_some() && !void));
                }
                let (status, body) = self.service.answer(call, true);
                Heard::Reply { id: call.id, status, body }
            }
            Say::Call(call) => Heard::Reply { id: call.id, status: 0, body: Value::String("the service is not connected".into()) },
        };
        self.flight = Some((said, Some(answer)));
        true
    }

    /// The wire hears the answer to the call.
    pub fn reply(&mut self) -> bool {
        match self.flight.take() {
            Some((_, Some(answer))) => {
                self.served += 1;
                self.watch.private_read = self.watch.reading.take().unwrap_or(self.watch.private_read);
                self.hear(&answer);
                true
            }
            other => {
                self.flight = other;
                false
            }
        }
    }

    /// The call's answer is lost: `seen` when the service had it all the same.
    pub fn lose(&mut self, seen: bool) -> bool {
        if self.flight.is_none() {
            let Some(said) = self.says.pop_front() else { return false };
            self.flight = Some((said, None));
        }
        let Some((Say::Call(call), answer)) = self.flight.clone() else { return false };
        if seen && answer.is_none() {
            self.serve();
        }
        (self.flight, self.watch.reading) = (None, None);
        self.hear(&Heard::Reply { id: call.id, status: 0, body: Value::String("timed out".into()) });
        true
    }

    /// The wire hears the next event.
    pub fn listen(&mut self) -> bool {
        if self.link != (Link::Open { told: true }) {
            return false;
        }
        match self.service.stream.as_mut().and_then(VecDeque::pop_front) {
            Some(event) => {
                if event["type"] == "session.execution.started" {
                    self.watch.started.extend(event["id"].as_str().and_then(|id| id.strip_prefix("evt_")).map(str::to_owned));
                }
                self.hear(&Heard::Event(event));
                true
            }
            None => false,
        }
    }

    /// The link thread takes its next step towards an open stream.
    pub fn connect(&mut self) -> bool {
        match self.link {
            Link::Open { told: true } => false,
            Link::Open { told: false } => {
                if self.flight.is_some() || !self.says.is_empty() {
                    return false;
                }
                self.link = Link::Open { told: true };
                let instance = self.service.run.to_string();
                self.hear(&Heard::Up { instance, version: "2.6.7".into() });
                true
            }
            Link::Ended { told } => {
                match self.service.power {
                    Power::On => {}
                    Power::Crashed => self.service.start(),
                    Power::Stopped if !told => {
                        self.link = Link::Ended { told: true };
                        self.hear(&Heard::Down { stopped: true });
                        return true;
                    }
                    Power::Stopped if std::mem::take(&mut self.start) => self.service.start(),
                    Power::Stopped => return false,
                }
                self.service.stream = Some(VecDeque::new());
                self.link = Link::Open { told: false };
                true
            }
        }
    }

    fn end_stream(&mut self) {
        self.service.stream = None;
        if self.link == (Link::Open { told: true }) {
            self.start = false;
            self.hear(&Heard::Down { stopped: false });
        }
        self.link = Link::Ended { told: false };
    }

    pub fn drop_stream(&mut self) {
        if matches!(self.link, Link::Open { .. }) {
            self.end_stream();
        }
    }

    pub fn crash(&mut self) {
        if self.service.power == Power::On {
            self.service.die(false);
            self.end_stream();
        }
    }

    pub fn stop_service(&mut self) {
        if self.service.power == Power::On {
            self.watch.stopped = true;
            self.service.die(true);
            self.end_stream();
        }
    }
}
