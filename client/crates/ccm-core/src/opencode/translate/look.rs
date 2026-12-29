//! A look at the session itself, for what no event says: the inbox, the messages, then the session. In this order, as a
//! prompt only moves from the inbox to the messages, and one read the other way round would seem to be in neither.

use serde_json::Value;

use super::calls::{For, Read, Timer, ms};
use super::prompts::{Item, Kind, Sent};
use super::turn::{Outcome, Owner};
use super::{Conn, Out, Stamp, Translator};
use crate::opencode::api;
use crate::timing;
use crate::util::str_at;

#[derive(Debug, Default)]
pub(super) struct Look {
    /// The id of its first call: it knows nothing of a prompt posted later.
    first: u64,
    began_ms: i64,
    inbox: Vec<Value>,
    /// Newest first.
    pub rows: Vec<Value>,
    pub session: Value,
    left: u8,
}

fn is(row: &Value, kind: &str) -> bool {
    str_at(row, "type") == Some(kind)
}

impl Translator {
    pub(super) fn look(&mut self, out: &mut Out, now: i64) {
        if self.look.is_some() {
            return;
        }
        self.calls.unset(Timer::Look);
        let first = self.calls.next_id();
        self.look = Some(Look { first, began_ms: now, left: 3, ..Look::default() });
        self.call(out, api::inbox(&self.session), For::Look(first, Read::Inbox));
        self.call(out, api::messages(&self.session, None), For::Look(first, Read::Messages));
        self.call(out, api::session(&self.session), For::Look(first, Read::Session));
    }

    /// One of a look's reads got no answer. Asked again alone it would come too late to go with the others.
    pub(super) fn look_lost(&mut self, first: u64, now: i64) {
        if self.look.take_if(|l| l.first == first).is_some() {
            self.calls.set(Timer::Look, now + ms(timing::OPENCODE_LOOK));
        }
    }

    pub(super) fn looked(&mut self, out: &mut Out, first: u64, read: Read, body: &Value, now: i64) {
        let Some(mut look) = self.look.take_if(|l| l.first == first) else { return };
        let listed = || body["data"].as_array().cloned().unwrap_or_default();
        match read {
            Read::Inbox => look.inbox = listed(),
            Read::Session => look.session = body["data"].clone(),
            Read::Messages => {
                let page = listed();
                let more = str_at(&body["cursor"], "next").filter(|_| !page.is_empty());
                look.rows.extend(page);
                if let Some(cursor) = more.filter(|_| !self.reaches(&look.rows)) {
                    self.call(out, api::messages(&self.session, Some(cursor)), For::Look(first, Read::Messages));
                    look.left += 1;
                }
            }
        }
        look.left -= 1;
        if look.left > 0 {
            self.look = Some(look);
        } else if let Some(sync) = &mut self.sync {
            sync.look = Some(look);
            self.sync_read(out, now);
        } else {
            self.examine(out, &look, now);
        }
    }

    /// Whether `rows` go back far enough: to an end known already, or to where the open turn began.
    fn reaches(&self, rows: &[Value]) -> bool {
        let first = self.sync.as_ref().is_some_and(|s| s.first);
        let known = |r: &Value| is(r, "idle") && (first || Stamp::row(r) <= self.ended);
        let began = self.turn.as_ref().map(|t| t.began.0);
        rows.iter().any(known) || began.is_some_and(|began| rows.last().is_some_and(|r| Stamp::row(r).0 < began))
    }

    /// A look taken while events flow, because something of ours was due to be heard of.
    fn examine(&mut self, out: &mut Out, look: &Look, now: i64) {
        self.walk(out, &look.rows, now);
        self.find_ours(out, look, true, now);
        // An interrupt that got lost goes to the turn it was for, and to no other.
        if self.turn.is_some() && self.stop.as_ref().is_some_and(|s| s.met && !s.sent) {
            self.interrupt_turn(out);
        }
        self.stop_owed(out, look, now);
    }

    /// Stops the turn the service resumed though the host saw it stopped, if it did.
    pub(super) fn stop_owed(&mut self, out: &mut Out, look: &Look, now: i64) {
        let open = self.open_since(&look.session, &look.rows).is_some();
        let Some(owed) = &self.owed else { return };
        // In an idle session it is over: an event is yet to tell so, or the rows the next look reads.
        if owed.is_void() {
            self.owed = None;
        } else if open && owed.sent_ms.is_none() {
            self.interrupt_owed(out, now);
        }
    }

    /// The rows after the newest end known, which may have been heard of since they were read.
    pub(super) fn news<'a>(&self, rows: &'a [Value]) -> impl Iterator<Item = &'a Value> + use<'a> {
        let known = |r: &Value| Stamp::row(r).0 < self.ended.0 || (is(r, "idle") && Stamp::row(r) <= self.ended);
        rows[..rows.iter().position(known).unwrap_or(rows.len())].iter().rev()
    }

    /// Hears what the rows after the newest end known say, oldest first and all in one pass: a prompt that crossed a
    /// turn's end is in the turn its row is in.
    pub(super) fn walk(&mut self, out: &mut Out, rows: &[Value], now: i64) {
        // Whose the turn is that the rows since the last end belong to, while nothing of ours opened it.
        let mut owner = Owner::Unknown;
        let news: Vec<&Value> = self.news(rows).collect();
        let last_end = news.iter().rposition(|r| is(r, "idle"));
        for (at, row) in news.into_iter().enumerate() {
            let stamp = Stamp::row(row);
            match str_at(row, "type").unwrap_or_default() {
                "idle" => {
                    self.over(out, stamp, Outcome::of_row(row), now);
                    owner = Owner::Unknown;
                }
                "assistant" if self.turn.is_some() => self.reply_row(out, row, now),
                // While events flow, a turn that runs is still to be heard of.
                "assistant" if self.conn == Conn::Up && last_end.is_none_or(|end| end < at) => {}
                "assistant" => self.reply_jobs(out, row, owner),
                kind => {
                    owner = owner.max(self.row_owner(kind, row));
                    self.item_row(out, kind, row, now);
                    self.own(owner);
                    if kind == "compaction" && str_at(row, "status") == Some("failed") {
                        self.compaction_failed(str_at(row, "id").unwrap_or_default(), row);
                    }
                }
            }
        }
    }

    fn item_row(&mut self, out: &mut Out, kind: &str, row: &Value, now: i64) {
        let Some(message) = str_at(row, "id") else { return };
        let created = Stamp::row(row).0;
        if !self.inbox.contains_key(message) && Self::is_unsigned(kind, row) && !self.is_taken(message) {
            self.bind_command(out, message, created, now);
        }
        let ours = self.ours.iter().any(|s| s.message == message);
        if ours && self.turn.is_none() {
            // Older than its `execution.started` by nothing but the id, so that start opens no second turn.
            self.begin(out, Stamp(created, String::new()), now);
        }
        if self.turn.is_some() {
            // Otherwise its turn's start is still to be heard, and its delivery after that.
            self.inbox.remove(message);
        }
        self.deliver(out, message, &Item::read(kind, row), now);
    }

    /// Whose a turn is that `row` was given to. What a command or a compaction of ours made is known by its message alone.
    fn row_owner(&self, kind: &str, row: &Value) -> Owner {
        let message = str_at(row, "id").unwrap_or_default();
        let theirs = self.ours.iter().find(|s| s.message == message).map(|s| s.kind == Kind::Compact { theirs: true });
        match theirs {
            Some(true) => Owner::Shared,
            Some(false) => Owner::Ours,
            None if self.is_taken(message) => Owner::Unknown,
            None => self.owner_of(message, &Item::read(kind, row)),
        }
    }

    fn is_taken(&self, message: &str) -> bool {
        self.turn.as_ref().or(self.owed.as_ref().map(|o| &o.turn)).is_some_and(|t| t.has(message))
    }

    /// What became of each prompt of ours that no row shows. `live`: events flow, so one that waits in an idle session
    /// for a second is started by nobody.
    pub(super) fn find_ours(&mut self, out: &mut Out, look: &Look, live: bool, now: i64) {
        let mut waiting = Vec::new();
        for item in &look.inbox {
            let (Some(message), kind) = (str_at(item, "id"), str_at(item, "type").unwrap_or_default()) else { continue };
            let read = Item::read(kind, &item["payload"]);
            if !self.inbox.contains_key(message) && Self::is_unsigned(kind, &item["payload"]) {
                self.bind_command(out, message, item["time"]["created"].as_i64().unwrap_or(0), now);
            }
            if self.is_returned(message, &read) && !self.ours.iter().any(|s| s.message == message) {
                self.withdraw_call(out, message);
            }
            waiting.push((message, read));
        }
        let waits = |message: &str| waiting.iter().any(|(m, _)| *m == message);
        // One that a turn took before it was handed back is settled when that turn is seen to run or to have ended.
        let taken = self.news(&look.rows).filter_map(|r| Some((str_at(r, "id")?, Item::read(str_at(r, "type").unwrap_or_default(), r))));
        let known: Vec<(&str, Item)> = waiting.iter().cloned().chain(taken).collect();
        self.returned.retain(|key, _| known.iter().any(|(m, item)| m == key || item.ours.as_ref().is_some_and(|p| p.0 == *key)));
        if !live {
            self.inbox = waiting.iter().map(|(message, item)| ((*message).to_owned(), item.clone())).collect();
        }
        let since = |at: i64| look.began_ms >= at + ms(timing::OPENCODE_LOOK);
        let quiet = live && self.turn.is_none() && self.stop.is_none();
        let open = self.open_since(&look.session, &look.rows);
        let (mut gone, mut parked) = (Vec::new(), Vec::new());
        for sent in self.ours.iter_mut().filter(|s| (1..look.first).contains(&s.post) && !s.message.is_empty()) {
            if waits(&sent.message) {
                sent.arrived(now);
                if quiet && sent.had_ms.is_some_and(since) {
                    parked.push(sent.message.clone());
                }
            } else if sent.had_ms.is_some() || sent.withdrawn {
                gone.push(sent.prompt.clone());
            }
        }
        for prompt in gone.iter().rev() {
            self.let_go(out, prompt, None, now);
        }
        match open {
            None => self.park(out, |s| parked.contains(&s.message), now),
            // A turn that is not the service's leaves them waiting as well.
            Some(busy) if !parked.is_empty() && !self.is_asking() => self.ask_who(out, busy),
            Some(_) => {}
        }
    }

    /// Whether something of ours is due to be heard of, so that the session is looked at if it is not.
    fn is_due(&self) -> bool {
        let posted = self.ours.iter().any(|s| !s.asking);
        self.stop.is_some() || self.owed.is_some() || (self.turn.is_none() && posted)
    }

    /// What every step leaves to do: a Stop that has settled, inputs that waited for it, and the next look.
    pub(super) fn rest(&mut self, out: &mut Out, now: i64) {
        if self.failed || self.conn != Conn::Up {
            return;
        }
        self.leave_turn(out);
        self.settle_stop(out, now);
        if self.held.iter().any(|input| !self.waits(input)) {
            self.drain(out, now);
        }
        if let Some(silent) = self.ours.iter().filter_map(Sent::silent_since).min() {
            self.calls.set(Timer::Command, silent + ms(timing::OPENCODE_LOOK));
        }
        let unanswered = self.calls.waits_for(|w| matches!(w, For::Post(_) | For::Withdraw(_) | For::Interrupt));
        if !self.is_due() {
            self.calls.unset(Timer::Look);
        } else if self.look.is_none() && !unanswered {
            self.calls.set(Timer::Look, now + ms(timing::OPENCODE_LOOK));
        }
    }
}
