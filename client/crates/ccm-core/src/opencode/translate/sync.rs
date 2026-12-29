//! The connection. The event stream repeats nothing, so each new one is followed by a resync: what is held is made to
//! equal what is read, and only then is what the stream said meanwhile heard.

use serde_json::Value;

use super::calls::{Extra, For};
use super::look::Look;
use super::turn::Owed;
use super::{Conn, Out, Stamp, Translator};
use crate::opencode::api;
use crate::service_driver::Say;
use crate::util::str_at;

#[derive(Debug, Default)]
pub(super) struct Sync {
    /// The first of a resumed session, which is read back to its last end.
    pub first: bool,
    /// The turn that was found open before all was read anew, by when it began, and whether the service runs it.
    whose: Option<(i64, bool)>,
    pub look: Option<Look>,
    jobs: Vec<Value>,
    permissions: Vec<Value>,
    forms: Vec<Value>,
    /// Reads still to come, the look's aside.
    left: usize,
    /// What the stream said since it opened.
    held: Vec<Value>,
}

impl Translator {
    pub(super) fn up(&mut self, out: &mut Out, instance: &str, version: &str, now: i64) {
        let restarted = self.instance != instance;
        instance.clone_into(&mut self.instance);
        self.info.version = Some(version.to_owned());
        self.conn = Conn::Syncing;
        if !self.opened {
            return self.open(out, now);
        }
        if restarted {
            // First of all, as the turn it resumes may run a command next.
            self.give_environment(out);
            // The last run's interrupt stops nothing in this one.
            self.owed = self.owed.take().map(|o| Owed::new(o.turn));
        }
        self.resync(out, false, now);
    }

    pub(super) fn down(&mut self, out: &mut Out, stopped: bool, now: i64) {
        self.conn = Conn::Down { stopped };
        self.tell_ended_jobs(out);
        self.calls.stop_timers();
        self.drop_reads();
        if !self.opened {
            self.drop_opening();
        }
        (self.look, self.sync, self.who) = (None, None, None);
        self.stream.interrupted();
        self.paused(out, now);
        if !stopped {
            return;
        }
        self.close_all_cards(out);
        if self.stop.is_some() {
            self.give_up(out, now);
        }
        if self.held.iter().any(|i| matches!(i, crate::driver::DriverInput::Prompt { .. })) {
            out.lines.push(Say::Start);
        }
    }

    /// An event of the stream, heard at once only while nothing is being read.
    pub(super) fn heard(&mut self, out: &mut Out, event: &Value, now: i64) {
        match (&mut self.sync, self.conn) {
            (Some(sync), _) => sync.held.push(event.clone()),
            (None, Conn::Up) => self.event(out, event, now),
            // The lists are read after this and the session is not open yet.
            _ => self.missed(event),
        }
    }

    pub(super) fn resync(&mut self, out: &mut Out, first: bool, now: i64) {
        self.conn = Conn::Syncing;
        let held = self.sync.take().map(|s| s.held).unwrap_or_default();
        self.sync = Some(Sync { first, left: 4, held, ..Sync::default() });
        self.look(out, now);
        self.call(out, api::jobs(&self.session), For::Sync(Extra::Jobs));
        self.call(out, api::permissions(&self.session), For::Sync(Extra::Permissions));
        self.call(out, api::forms(&self.session), For::Sync(Extra::Forms));
        self.call(out, api::folder_forms(&self.folder), For::Sync(Extra::FolderForms));
    }

    /// Reads it all anew, as what was read is too old to go by. `whose`: since when a turn was open, and whether the service
    /// runs it.
    pub(super) fn sync_again(&mut self, out: &mut Out, whose: (i64, bool), now: i64) {
        let first = self.sync.as_ref().is_some_and(|s| s.first);
        self.resync(out, first, now);
        if let Some(sync) = &mut self.sync {
            sync.whose = Some(whose);
        }
    }

    /// `data` is `None` when the service would not say: jobs are its experiment, and a subagent may be gone.
    pub(super) fn synced(&mut self, out: &mut Out, extra: Extra, data: Option<&Value>, now: i64) {
        let Some(sync) = &mut self.sync else { return };
        sync.left -= 1;
        let data = data.and_then(Value::as_array).cloned().unwrap_or_default();
        match extra {
            Extra::Permissions => sync.permissions.extend(data),
            Extra::Forms => sync.forms.extend(data),
            Extra::FolderForms => sync.forms.extend(data.into_iter().filter(|f| str_at(f, "sessionID") == Some(api::GLOBAL))),
            Extra::Jobs => {
                let children = data.iter().filter(|j| str_at(j, "status") == Some("running")).filter_map(|j| str_at(j, "childSessionID"));
                let children: Vec<String> = children.map(str::to_owned).collect();
                sync.left += 2 * children.len();
                sync.jobs = data;
                for child in children {
                    self.call(out, api::permissions(&child), For::Sync(Extra::Permissions));
                    self.call(out, api::forms(&child), For::Sync(Extra::Forms));
                }
            }
        }
        self.sync_read(out, now);
    }

    /// Once all is read: what the rows and the inbox say, and whose a turn is that they do not explain.
    pub(super) fn sync_read(&mut self, out: &mut Out, now: i64) {
        let Some(mut sync) = self.sync.take_if(|s| s.left == 0 && s.look.is_some()) else { return };
        let jobs = std::mem::take(&mut sync.jobs);
        let (look, whose) = (sync.look.take().unwrap_or_default(), sync.whose);
        self.jobs_are(out, &jobs);
        self.walk(out, &look.rows, now);
        self.find_ours(out, &look, false, now);
        let open = self.open_since(&look.session, &look.rows).filter(|_| self.turn.is_none() && self.owed.is_none());
        sync.look = Some(look);
        self.sync = Some(sync);
        match (open, whose) {
            (Some(busy), Some((known, service))) if busy == known => self.finish_sync(out, service.then_some(busy), now),
            (Some(busy), _) => self.ask_who(out, busy),
            (None, _) => self.finish_sync(out, None, now),
        }
    }

    /// `runs`: since when the service runs a turn that no prompt of ours opened.
    pub(super) fn finish_sync(&mut self, out: &mut Out, runs: Option<i64>, now: i64) {
        let Some(sync) = self.sync.take() else { return };
        let look = sync.look.unwrap_or_default();
        self.conn = Conn::Up;
        self.synced_ms = now;
        if let Some(busy) = runs {
            self.begin(out, Stamp(busy, String::new()), now);
            self.walk(out, &look.rows, now);
        }
        self.stop_owed(out, &look, now);
        self.read_session(out, &look.session, &look.rows);
        self.keep_rules(out);
        self.cards_are(out, &sync.permissions, &sync.forms);
        if self.turn.is_some() {
            let label = self.stream.label().to_owned();
            self.activity(out, Some(&label), now);
            self.watch_output(now);
        }
        for event in &sync.held {
            self.event(out, event, now);
        }
        if self.failed {
            return;
        }
        self.say_again(out, now);
        if self.ours.iter().any(|s| s.asking) {
            self.post_or_ask(out, now);
        }
        if self.stop.is_some() && (self.turn.is_some() || !self.ours.is_empty()) {
            self.enact_stop(out, now);
        }
        if self.closing {
            self.leave(out);
        }
    }
}
