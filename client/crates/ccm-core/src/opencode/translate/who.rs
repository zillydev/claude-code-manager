//! Whose the open turn is, before a prompt goes out or a resync shows it: the service lists what it runs, and a turn it
//! does not list is another program's, or nobody's.

use serde_json::Value;

use super::calls::{For, Timer, ms};
use super::prompts::refused;
use super::{Conn, Out, Translator};
use crate::opencode::api;
use crate::opencode::whose::{Whose, refusal, whose};
use crate::service_driver::{Holder, Say};
use crate::timing;

/// Finds out who runs the turn that began at `busy`.
#[derive(Debug)]
pub(super) struct Who {
    busy: i64,
    /// The service was asked a second time: just started, it lists nothing for a moment.
    again: bool,
}

impl Translator {
    /// Posts what is to be posted into the turn known, else reads the session first: another program may be in the
    /// middle of a turn of it.
    pub(super) fn post_or_ask(&mut self, out: &mut Out, now: i64) {
        if self.is_asking() {
            return;
        }
        // A turn newer than the one known is somebody's that nothing was heard of.
        if self.turn.as_ref().is_some_and(|t| t.began.0 >= self.busy_ms) {
            self.post_asking(out, now);
        } else {
            self.call(out, api::session(&self.session), For::Busy);
        }
    }

    /// Whose the open turn is, is just being found out.
    pub(super) fn is_asking(&self) -> bool {
        let read = |w: &For| *w == For::Busy;
        self.who.is_some() || self.calls.waits_for(read) || self.calls.has_lost(read)
    }

    /// `GET session` ahead of a prompt.
    pub(super) fn read_before_prompt(&mut self, out: &mut Out, body: &Value, now: i64) {
        if !self.ours.iter().any(|s| s.asking) {
            return;
        }
        let news = |busy: &i64| self.turn.as_ref().is_none_or(|t| t.began.0 < *busy);
        match self.open_since(&body["data"], &[]).filter(news) {
            Some(busy) => self.ask_who(out, busy),
            None => self.post_asking(out, now),
        }
    }

    /// When the turn began that `session`, as read, has open and that no end known is newer than. One may begin in the
    /// millisecond the last ended in, or be over in it, which only what it took tells: `rows`, read with the session.
    pub(super) fn open_since(&self, session: &Value, rows: &[Value]) -> Option<i64> {
        let time = &session["time"];
        let (busy, idle) = (time["busy"].as_i64()?, time["idle"].as_i64().unwrap_or(0));
        let open = busy > idle || (busy == idle && self.news(rows).next().is_some());
        (open && busy >= self.ended.0).then_some(busy)
    }

    pub(super) fn ask_who(&mut self, out: &mut Out, busy: i64) {
        self.who = Some(Who { busy, again: false });
        self.ask_active(out);
    }

    pub(super) fn ask_active(&mut self, out: &mut Out) {
        if self.who.is_some() {
            self.call(out, api::active(), For::Active);
        }
    }

    pub(super) fn active(&mut self, out: &mut Out, body: &Value, now: i64) {
        let Some(who) = &mut self.who else { return };
        if body["data"].get(&self.session).is_some() {
            return self.decided(out, &Whose::Service, now);
        }
        if std::mem::replace(&mut who.again, true) {
            self.say(out, |id| Say::Holders { id }, For::Holders);
        } else {
            self.calls.set(Timer::Active, now + ms(timing::OPENCODE_LOOK));
        }
    }

    pub(super) fn holders(&mut self, out: &mut Out, id: u64, programs: &[Holder], now: i64) {
        self.calls.answered(id);
        if let Some(who) = &self.who {
            let whose = whose(Some(who.busy), false, programs);
            self.decided(out, &whose, now);
        }
    }

    /// Whose the open turn is: a resync wanted to know, or a prompt.
    pub(super) fn decided(&mut self, out: &mut Out, whose: &Whose, now: i64) {
        let Some(who) = self.who.take() else { return };
        self.calls.unset(Timer::Active);
        if self.conn == Conn::Syncing {
            let service = *whose == Whose::Service;
            if who.again {
                // A second has passed: the turn that was read may have gone on or be over, and only its rows say whose it was.
                return self.sync_again(out, (who.busy, service), now);
            }
            return self.finish_sync(out, service.then_some(who.busy), now);
        }
        let holder = match whose {
            Whose::Service => return self.post_asking(out, now),
            Whose::Nobody => {
                let limit = now - ms(timing::OPENCODE_LOOK);
                self.park(out, |s| s.had_ms.is_some_and(|at| at <= limit), now);
                return self.post_asking(out, now);
            }
            Whose::Other(holder) => holder,
        };
        // Each goes back on top of the box, so the newest goes first.
        for sent in self.take_unsent().into_iter().rev() {
            self.cancel(out, sent.prompt, None);
        }
        self.take_back(out);
        out.events.push(refused(refusal(holder)));
        self.idle_if_done(out, now);
    }
}
