//! Opening the session: the folder's lists, then the session itself with its settings and environment. The folder's own
//! rules and models are not there until its plugins are, so nothing is read before.

use ccm_domain::backend::chat::{ChatEvent, HostPhase};
use ccm_domain::session::SessionId;
use serde_json::Value;

use super::calls::{For, Timer, ms};
use super::settings::Wanted;
use super::{Conn, Out, Translator};
use crate::opencode::lists::{List, loaded, still_loading};
use crate::opencode::{Locator, api, elsewhere};
use crate::timing;
use crate::util::str_at;

#[derive(Debug, Default)]
pub(super) struct Opening {
    /// When the plugins are waited for no longer.
    until: i64,
    /// The lists were asked for, so a change told of from then on may be missing in them.
    asked: bool,
    changed: Vec<Value>,
}

impl Translator {
    pub(super) fn open(&mut self, out: &mut Out, now: i64) {
        self.conn = Conn::Opening;
        self.opening = Opening { until: now + ms(timing::OPENCODE_PLUGINS_MAX), ..Opening::default() };
        // What an opening that was cut off asked for may never have arrived.
        self.picked = None;
        self.ask_plugins(out);
    }

    pub(super) fn ask_plugins(&mut self, out: &mut Out) {
        self.call(out, api::list("plugin", &self.folder), For::Plugins);
    }

    pub(super) fn plugins(&mut self, out: &mut Out, ok: bool, body: &Value, now: i64) {
        if !ok {
            return self.fail(out, str_at(body, "message").unwrap_or("OpenCode could not open the session's folder").to_owned());
        }
        if loaded(body).is_none() {
            if now < self.opening.until {
                return self.calls.set(Timer::Plugins, now + ms(timing::OPENCODE_PLUGINS));
            }
            return self.fail(out, still_loading(&self.folder));
        }
        self.opening.asked = true;
        for list in List::ALL {
            self.call(out, api::list(list.path(), &self.folder), For::List(list));
        }
    }

    /// An event from before the session was open: only a list can have changed by it.
    pub(super) fn missed(&mut self, event: &Value) {
        if self.opening.asked && str_at(event, "type").is_some_and(|t| t.ends_with(".updated")) {
            self.opening.changed.push(event.clone());
        }
    }

    /// One of the lists came, or could not be had.
    pub(super) fn list_read(&mut self, out: &mut Out, now: i64) {
        let list = |w: &For| matches!(w, For::List(_));
        if self.conn != Conn::Opening || self.calls.waits_for(list) || self.calls.has_lost(list) {
            return;
        }
        if self.spec.resume {
            self.call(out, api::session(&self.session), For::Opened);
            return;
        }
        let Some(Wanted { model, agent }) = self.wanted(out) else { return };
        if self.session.is_empty() {
            self.session = self.mint.session(now);
        }
        let rules = self.first_rules(agent.as_deref());
        let create = api::create(&self.session, &self.folder, model.as_ref(), agent.as_deref(), &rules);
        self.call(out, create, For::Opened);
    }

    pub(super) fn session_opened(&mut self, out: &mut Out, ok: bool, body: &Value) {
        if !ok {
            return self.fail(out, str_at(body, "message").unwrap_or("OpenCode opened no session").to_owned());
        }
        let session = &body["data"];
        if !session["time"]["archived"].is_null() {
            return self.gone(out);
        }
        self.read_session(out, session, &[]);
        if self.spec.resume {
            let Some(wanted) = self.wanted(out) else { return };
            if self.spec.moved {
                self.call(out, api::move_to(&self.session, &self.folder), For::Setting("move the session"));
            }
            self.give_settings(out, wanted);
            self.keep_rules(out);
        }
        self.give_environment(out);
    }

    pub(super) fn give_environment(&mut self, out: &mut Out) {
        self.call(out, api::environment(&self.session, &self.variables()), For::Environment);
    }

    /// Whether the session is in the database ccm reads.
    pub(super) fn is_listed(&self) -> bool {
        (self.listed)(&Locator { db: self.home.db.clone(), id: self.session.clone() })
    }

    /// The last thing opening asks for. Nothing depends on the environment, as a terminal may overwrite it.
    pub(super) fn environment_set(&mut self, out: &mut Out, now: i64) {
        if self.conn != Conn::Opening {
            return;
        }
        if !self.is_listed() {
            return self.fail(out, elsewhere(&self.home.db));
        }
        self.info.session = SessionId::new(self.session.clone()).ok();
        self.opened = true;
        out.events.push(ChatEvent::Info { info: self.info.clone() });
        out.events.push(ChatEvent::Settings(self.settings.clone()));
        out.events.push(ChatEvent::Phase { phase: HostPhase::Live });
        for event in std::mem::take(&mut self.opening.changed) {
            self.event(out, &event, now);
        }
        if self.spec.resume {
            return self.resync(out, true, now);
        }
        self.conn = Conn::Up;
    }
}
