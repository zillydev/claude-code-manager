//! The calls in flight: what each was for, those whose answer was lost, and the moments something is due.

use std::collections::BTreeMap;

use ccm_domain::backend::chat::PromptId;
use serde_json::Value;

use super::{Conn, Out, Translator};
use crate::opencode::api::{self, Request};
use crate::opencode::lists::List;
use crate::opencode::unknown;
use crate::service_driver::{Call, Say};
use crate::timing;

/// What a call was made for.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum For {
    Plugins,
    List(List),
    /// The session made, or read as it was left.
    Opened,
    Environment,
    /// One of the session's settings, by what the user reads when it was refused.
    Setting(&'static str),
    /// The session before a prompt is posted, whose turn may be another program's.
    Busy,
    Active,
    Holders,
    /// By its first call, so that what a look given up on still reads is told apart.
    Look(u64, Read),
    Sync(Extra),
    Post(PromptId),
    /// A prompt taken back, by its message.
    Withdraw(String),
    Interrupt,
    /// The answer to a card, by the user or by itself.
    Answer(String),
    /// A background job stopped, and whether the user asked.
    CancelJob {
        asked: bool,
    },
    /// A command's output, by its shell.
    Output(String),
}

/// What a look reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Read {
    Inbox,
    Messages,
    Session,
}

/// What a resync reads besides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Extra {
    Jobs,
    Permissions,
    Forms,
    FolderForms,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Timer {
    /// Whether the folder's plugins are loaded.
    Plugins,
    /// Calls whose answer was lost while the stream stayed up.
    Again,
    /// What became of a prompt or a Stop nothing was heard of.
    Look,
    /// Whether the service runs the turn, a second time.
    Active,
    /// Whether a `/command` made a prompt.
    Command,
    /// What a running command printed.
    Output,
    /// Whether an ended job woke a turn.
    Woken,
}

#[derive(Debug, Default)]
pub(super) struct Calls {
    next: u64,
    open: BTreeMap<u64, (Say, For)>,
    /// Those that got no answer, in the order they were said.
    lost: Vec<(Say, For)>,
    timers: BTreeMap<Timer, i64>,
}

impl Calls {
    pub fn due(&self) -> Option<i64> {
        self.timers.values().min().copied()
    }

    /// Takes out what is due.
    pub fn rung(&mut self, now: i64) -> Vec<Timer> {
        self.timers.extract_if(.., |_, at| *at <= now).map(|(timer, _)| timer).collect()
    }

    /// Sets `timer` unless it runs already.
    pub fn set(&mut self, timer: Timer, at: i64) {
        self.timers.entry(timer).or_insert(at);
    }

    /// Whether it ran.
    pub fn unset(&mut self, timer: Timer) -> bool {
        self.timers.remove(&timer).is_some()
    }

    pub fn stop_timers(&mut self) {
        self.timers.clear();
    }

    pub fn waits_for(&self, why: impl Fn(&For) -> bool) -> bool {
        self.open.values().any(|(_, w)| why(w))
    }

    pub fn has_lost(&self, why: impl Fn(&For) -> bool) -> bool {
        self.lost.iter().any(|(_, w)| why(w))
    }

    pub fn all_answered(&self) -> bool {
        // What a command printed is nobody's loss.
        self.lost.is_empty() && !self.waits_for(|w| !matches!(w, For::Output(_)))
    }

    pub fn answered(&mut self, id: u64) {
        self.open.remove(&id);
    }

    /// The id the next call gets.
    pub fn next_id(&self) -> u64 {
        self.next + 1
    }
}

/// `duration` in the milliseconds the wire counts in.
pub(super) fn ms(duration: std::time::Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

impl Translator {
    pub(super) fn call(&mut self, out: &mut Out, request: Request, why: For) -> u64 {
        let Request { method, path, body } = request;
        self.say(out, |id| Say::Call(Call { id, method, path, body }), why)
    }

    pub(super) fn say(&mut self, out: &mut Out, say: impl FnOnce(u64) -> Say, why: For) -> u64 {
        self.calls.next += 1;
        let (id, said) = (self.calls.next, say(self.calls.next));
        out.lines.push(said.clone());
        self.calls.open.insert(id, (said, why));
        id
    }

    pub(super) fn replied(&mut self, out: &mut Out, id: u64, status: u16, body: &Value, now: i64) {
        let Some((said, why)) = self.calls.open.remove(&id) else { return };
        // 503: the service is on its way up or down.
        if status == 0 || status == 503 {
            return self.unanswered(said, why, now);
        }
        // Without a stream only what a call did matters: whatever a read says is read again.
        let acted = matches!(why, For::Post(_) | For::Answer(_) | For::Setting(_) | For::CancelJob { .. } | For::Interrupt);
        if matches!(self.conn, Conn::Down { .. }) && !acted {
            return;
        }
        let ok = (200..300).contains(&status);
        let gone = status == 404 && body["_tag"] == "SessionNotFoundError";
        if gone && !matches!(why, For::Sync(_) | For::CancelJob { .. } | For::Answer(_)) {
            return self.fail(out, unknown(&self.home.db, self.is_listed()));
        }
        if ok && matches!(why, For::Busy | For::Look(_, Read::Session)) {
            self.busy_ms = self.busy_ms.max(body["data"]["time"]["busy"].as_i64().unwrap_or(0));
        }
        match why {
            For::Plugins => self.plugins(out, ok, body, now),
            For::List(list) => self.listed(out, list, ok.then_some(&body["data"]), body, now),
            For::Opened => self.session_opened(out, ok, body),
            For::Environment => self.environment_set(out, now),
            For::Setting(what) => self.setting_answered(out, what, ok, body),
            For::Busy => self.read_before_prompt(out, body, now),
            For::Active => self.active(out, body, now),
            For::Holders => {}
            For::Look(look, _) if !ok => self.look_lost(look, now),
            For::Look(look, read) => self.looked(out, look, read, body, now),
            For::Sync(extra) => self.synced(out, extra, ok.then_some(&body["data"]), now),
            For::Post(prompt) => self.posted(out, &prompt, status, body, now),
            For::Withdraw(_) => {}
            For::Interrupt => self.interrupt_answered(ok, body),
            For::Answer(request) => self.answered(out, &request, status, body),
            For::CancelJob { asked } => self.job_cancel_answered(out, asked && !ok, body),
            For::Output(shell) => self.output_read(out, &shell, ok.then_some(&body["data"]), now),
        }
    }

    fn unanswered(&mut self, said: Say, why: For, now: i64) {
        if !self.opened && matches!(self.conn, Conn::Down { .. }) {
            // The next stream opens the session from the start.
            return;
        }
        match why {
            // Asked for anew by whatever wants it.
            For::Output(shell) => self.output_lost(&shell, now),
            For::Look(look, _) => return self.look_lost(look, now),
            For::Sync(_) | For::Active | For::Holders | For::Busy if self.conn != Conn::Up && self.sync.is_none() => {}
            For::Interrupt => self.interrupt_lost(),
            why => self.calls.lost.push((said, why)),
        }
        if !matches!(self.conn, Conn::Down { .. }) && !self.calls.lost.is_empty() {
            self.calls.set(Timer::Again, now + ms(timing::OPENCODE_LOOK));
        }
    }

    /// Says what got no answer again, but for a prompt that would then do something else than the first time.
    pub(super) fn say_again(&mut self, out: &mut Out, now: i64) {
        self.calls.unset(Timer::Again);
        for (said, why) in std::mem::take(&mut self.calls.lost) {
            match &why {
                // The service may have it, which only the reads under way tell.
                For::Post(_) if self.sync.is_some() => self.calls.lost.push((said, why)),
                For::Post(prompt) => self.post_again(out, prompt, now),
                For::Busy if !self.ours.iter().any(|s| s.asking) => {}
                _ => {
                    let again = |id| match said {
                        Say::Call(call) => Say::Call(Call { id, ..call }),
                        Say::Holders { .. } => Say::Holders { id },
                        Say::Start => Say::Start,
                    };
                    self.say(out, again, why);
                }
            }
        }
    }

    /// Forgets the calls that only the ended stream's reads were for.
    pub(super) fn drop_reads(&mut self) {
        self.calls.lost.retain(|(_, why)| !matches!(why, For::Sync(_) | For::Active | For::Holders | For::Busy));
    }

    /// Forgets the calls that opening the session makes anew.
    pub(super) fn drop_opening(&mut self) {
        let anew = |w: &For| matches!(w, For::Plugins | For::List(_) | For::Opened | For::Environment | For::Setting(_));
        self.calls.lost.retain(|(_, why)| !anew(why));
    }

    pub(super) fn withdraw_call(&mut self, out: &mut Out, message: &str) {
        self.call(out, api::withdraw(&self.session, message), For::Withdraw(message.to_owned()));
    }
}
