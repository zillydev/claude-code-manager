//! What the session runs on. The service takes any model, effort or agent and then fails the turn, so only listed ones
//! are ever sent.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, ChatEvent, unlisted};
use serde_json::Value;

use super::calls::For;
use super::{Out, Translator};
use crate::driver::DriverError;
use crate::opencode::api::{self, DEFAULT_EFFORT, ModelRef};
use crate::opencode::lists::List;
use crate::opencode::rules;
use crate::util::str_at;

/// What a start is asked to run on.
pub(super) struct Wanted {
    pub model: Option<ModelRef>,
    pub agent: Option<String>,
}

impl Translator {
    pub(super) fn listed(&mut self, out: &mut Out, list: List, data: Option<&Value>, body: &Value, now: i64) {
        if let Some(data) = data {
            self.lists.set(list, data);
            if let Some(folder) = str_at(&body["location"], "directory") {
                folder.clone_into(&mut self.folder);
            }
        }
        let info = self.lists.describe(&self.info);
        if !self.opened {
            self.info = info;
            return self.list_read(out, now);
        }
        if info != self.info {
            self.info = info;
            out.events.push(ChatEvent::Info { info: self.info.clone() });
        }
        if list == List::Agents {
            self.keep_rules(out);
        }
    }

    /// `<list>.updated`: the folder offers something else now.
    pub(super) fn list_updated(&mut self, out: &mut Out, kind: &str, event: &Value) {
        if str_at(&event["location"], "directory") != Some(&self.folder) {
            return;
        }
        let lists: &[List] = match kind {
            "agent.updated" => &[List::Agents],
            "model.updated" => &[List::Models, List::DefaultModel],
            "provider.updated" => &[List::Vendors],
            "command.updated" => &[List::Commands],
            _ => &[List::Skills],
        };
        for &list in lists {
            if !self.calls.waits_for(|w| *w == For::List(list)) {
                self.call(out, api::list(list.path(), &self.folder), For::List(list));
            }
        }
    }

    /// The model `name` at `effort`, when the folder lists both; an effort it lacks falls back to its default.
    fn model(&self, name: &str, effort: Option<&str>) -> Option<ModelRef> {
        let choice = self.info.models.iter().find(|m| m.id == name)?;
        ModelRef::parse(name, effort.filter(|e| choice.efforts.iter().any(|l| l == e)))
    }

    /// What the next change starts from: what was asked for last, else what the session runs on.
    fn chosen(&self) -> Option<ModelRef> {
        let set = || ModelRef::parse(self.settings.model.as_deref()?, self.settings.effort.as_deref());
        self.picked.clone().or_else(set)
    }

    fn choose(&mut self, out: &mut Out, pick: ModelRef) {
        if self.chosen().as_ref() != Some(&pick) {
            self.call(out, api::set_model(&self.session, &pick), For::Setting("set model"));
            self.picked = Some(pick);
        }
    }

    /// The model `name` at `effort`, each as in `from` where it is not named. A level that was kept gives way to the
    /// model's default where the model lacks it; one that was named does not.
    fn pick(&self, name: Option<&str>, effort: Option<&str>, from: Option<ModelRef>) -> Result<ModelRef, DriverError> {
        let (known, kept) = from.map_or((None, None), |m| (Some(m.name()), m.variant));
        let name = name.map(str::to_owned).or(known);
        // The default is every model's, also of one that lists no levels.
        let level = effort.filter(|e| *e != DEFAULT_EFFORT);
        if let Some(why) = unlisted(Provider::OpenCode, name.as_deref(), level, &self.info.models) {
            return Err(DriverError::Refused(why));
        }
        let level = level.map(str::to_owned).or(kept.filter(|_| effort.is_none()));
        let model = name.and_then(|name| self.model(&name, level.as_deref()));
        model.ok_or_else(|| DriverError::Refused("OpenCode lists no model to run on here".into()))
    }

    pub(super) fn set_model(&mut self, out: &mut Out, name: Option<&str>) -> Result<(), DriverError> {
        let name = name.map(str::to_owned).or_else(|| self.info.default_model.clone());
        let pick = self.pick(name.as_deref(), None, self.chosen())?;
        self.choose(out, pick);
        Ok(())
    }

    pub(super) fn set_effort(&mut self, out: &mut Out, effort: Option<&str>) -> Result<(), DriverError> {
        let pick = self.pick(None, Some(effort.unwrap_or(DEFAULT_EFFORT)), self.chosen())?;
        self.choose(out, pick);
        Ok(())
    }

    pub(super) fn set_agent(&mut self, out: &mut Out, agent: &str) -> Result<(), DriverError> {
        self.check_agent(agent)?;
        self.choose_agent(out, agent);
        Ok(())
    }

    fn check_agent(&self, agent: &str) -> Result<(), DriverError> {
        let listed = self.info.modes.iter().any(|m| m == agent);
        if listed { Ok(()) } else { Err(DriverError::Refused(format!("OpenCode lists no agent {agent} here"))) }
    }

    fn choose_agent(&mut self, out: &mut Out, agent: &str) {
        if self.settings.mode.as_deref() != Some(agent) {
            self.call(out, api::set_agent(&self.session, agent), For::Setting("set mode"));
        }
    }

    pub(super) fn setting_answered(&mut self, out: &mut Out, what: &str, ok: bool, body: &Value) {
        if !ok {
            self.picked = None;
            let reason = str_at(body, "message").unwrap_or("OpenCode refused it").to_owned();
            out.events.push(ChatEvent::Refused { what: what.to_owned(), reason });
        }
    }

    pub(super) fn model_selected(&mut self, out: &mut Out, model: &Value) {
        let Some(model) = ModelRef::read(model) else { return };
        self.apply(out, Applied { mode: self.settings.mode.clone(), ..self.running(&model) });
        let set = self.settings.model.as_deref().and_then(|m| ModelRef::parse(m, self.settings.effort.as_deref()));
        if self.picked == set {
            self.picked = None;
        }
    }

    pub(super) fn agent_selected(&mut self, out: &mut Out, agent: &str) {
        self.apply(out, Applied { mode: Some(agent.to_owned()), ..self.settings.clone() });
        self.keep_rules(out);
    }

    /// The settings that `model` means; a model with levels always runs at one.
    fn running(&self, model: &ModelRef) -> Applied {
        let name = model.name();
        let levels = self.info.models.iter().any(|m| m.id == name && !m.efforts.is_empty());
        let effort = model.variant.clone().or_else(|| levels.then(|| DEFAULT_EFFORT.to_owned()));
        Applied { model: Some(name), effort, ..Applied::default() }
    }

    fn apply(&mut self, out: &mut Out, settings: Applied) {
        if self.settings != settings {
            self.settings = settings;
            if self.opened {
                out.events.push(ChatEvent::Settings(self.settings.clone()));
            }
        }
    }

    pub(super) fn named(&mut self, out: &mut Out, title: Option<&str>) {
        let title = title.map(str::trim).filter(|t| !t.is_empty());
        if let Some(title) = title.filter(|t| self.title.as_deref() != Some(t)) {
            self.title = Some(title.to_owned());
            out.events.push(ChatEvent::Named { name: title.to_owned() });
        }
    }

    /// The session as a read shows it. One nobody picked a model for runs on that of its newest reply in `rows` (newest
    /// first), else on the default.
    pub(super) fn read_session(&mut self, out: &mut Out, session: &Value, rows: &[Value]) {
        self.rules = session["permissions"].as_array().cloned().unwrap_or_default();
        let answered = || rows.iter().find(|r| str_at(r, "type") == Some("assistant")).and_then(|r| ModelRef::read(&r["model"]));
        let model = ModelRef::read(&session["model"]).or_else(answered).or_else(|| self.lists.default_model());
        let mode = str_at(session, "agent").or_else(|| self.lists.default_agent()).map(str::to_owned);
        let settings = model.map(|m| self.running(&m)).unwrap_or_default();
        self.apply(out, Applied { mode, ..settings });
        if self.opened {
            self.named(out, str_at(session, "title"));
        }
    }

    /// What the client named for this start. One the folder does not list fails the start before anything is made or
    /// changed: the prompt would run on a model nobody asked for. What it does list goes ahead of the refusal, for the
    /// user to choose again from.
    pub(super) fn wanted(&mut self, out: &mut Out) -> Option<Wanted> {
        self.listed_wants()
            .map_err(|why| {
                out.events.push(ChatEvent::Info { info: self.info.clone() });
                self.fail(out, why.to_string());
            })
            .ok()
    }

    fn listed_wants(&self) -> Result<Wanted, DriverError> {
        let (name, effort) = (self.spec.model.as_deref(), self.spec.effort.as_deref());
        let from = || self.chosen().or_else(|| self.lists.default_model());
        let model = (name.is_some() || effort.is_some()).then(|| self.pick(name, effort, from())).transpose()?;
        let agent = self.spec.mode.clone();
        agent.as_deref().map(|agent| self.check_agent(agent)).transpose()?;
        Ok(Wanted { model, agent })
    }

    /// Gives a resumed session what the client named, where that differs.
    pub(super) fn give_settings(&mut self, out: &mut Out, wanted: Wanted) {
        if let Some(model) = wanted.model {
            self.choose(out, model);
        }
        if let Some(agent) = wanted.agent {
            self.choose_agent(out, &agent);
            // Its rules go on now, ahead of the event that confirms it.
            self.settings.mode = Some(agent);
        }
    }

    /// The rules the session is to have, by its agent's and by whether tools ask.
    fn wanted_rules(&self, agent: Option<&str>) -> Option<Vec<Value>> {
        let asks = !self.spec.permissions.auto_approve && !self.closing;
        let agent = agent.unwrap_or_default();
        rules::change(&self.rules, asks.then(|| self.lists.rules(agent)))
    }

    pub(super) fn first_rules(&self, agent: Option<&str>) -> Vec<Value> {
        self.wanted_rules(agent.or_else(|| self.lists.default_agent())).unwrap_or_default()
    }

    /// Puts ccm's rules on the session, or takes them off it.
    pub(super) fn keep_rules(&mut self, out: &mut Out) {
        let agent = self.settings.mode.clone();
        if let Some(rules) = self.wanted_rules(agent.as_deref()) {
            self.call(out, api::set_permissions(&self.session, &rules), For::Setting("set permissions"));
            self.rules = rules;
        }
    }
}
