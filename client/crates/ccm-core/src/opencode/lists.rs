//! What a folder offers, as its lists say: models, agents, commands and skills.

use std::collections::BTreeMap;

use ccm_domain::backend::chat::{ChatInfo, ModelChoice, SlashCommand};
use serde_json::Value;

use super::api::{DEFAULT_EFFORT, ModelRef};
use crate::util::str_at;

/// Why nothing is done in `folder`, whose models and rules nobody knows yet.
pub fn still_loading(folder: &str) -> String {
    format!("OpenCode is still loading the plugins of {folder}; try again in a moment.")
}

/// The plugins that `answer` lists of a folder; `None` while it loads them. A loaded one always lists some, as OpenCode keeps
/// two that no setting switches off, and before that its models are missing and its agents lack the user's own rules.
pub fn loaded(answer: &Value) -> Option<&Vec<Value>> {
    answer["data"].as_array().filter(|plugins| !plugins.is_empty())
}

/// The service's own command that no list names.
pub const COMPACT: &str = "compact";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum List {
    Agents,
    Models,
    Vendors,
    DefaultModel,
    Commands,
    Skills,
}

impl List {
    pub const ALL: [List; 6] = [List::Agents, List::Models, List::Vendors, List::DefaultModel, List::Commands, List::Skills];

    pub fn path(self) -> &'static str {
        match self {
            List::Agents => "agent",
            List::Models => "model",
            List::Vendors => "provider",
            List::DefaultModel => "model/default",
            List::Commands => "command",
            List::Skills => "skill",
        }
    }
}

/// The folder's lists as last read.
#[derive(Debug, Default)]
pub struct Lists(BTreeMap<List, Value>);

impl Lists {
    pub fn set(&mut self, list: List, data: &Value) {
        self.0.insert(list, data.clone());
    }

    fn of(&self, list: List) -> impl Iterator<Item = &Value> {
        self.0.get(&list).and_then(Value::as_array).into_iter().flatten()
    }

    /// The agents a session can run as, the folder's default first.
    fn agents(&self) -> impl Iterator<Item = &Value> {
        self.of(List::Agents).filter(|a| str_at(a, "mode") != Some("subagent") && a["hidden"] != true)
    }

    pub fn default_agent(&self) -> Option<&str> {
        self.agents().next().and_then(|a| str_at(a, "id"))
    }

    pub fn rules(&self, agent: &str) -> &[Value] {
        let agent = self.of(List::Agents).find(|a| str_at(a, "id") == Some(agent));
        agent.and_then(|a| a["permissions"].as_array()).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn has_command(&self, name: &str) -> bool {
        self.of(List::Commands).any(|c| str_at(c, "name") == Some(name))
    }

    /// The id of the skill called `name`.
    pub fn skill(&self, name: &str) -> Option<&str> {
        self.of(List::Skills).find(|s| str_at(s, "name") == Some(name)).and_then(|s| str_at(s, "id"))
    }

    pub fn default_model(&self) -> Option<ModelRef> {
        self.0.get(&List::DefaultModel).and_then(ModelRef::read).map(|m| ModelRef { variant: None, ..m })
    }

    fn models(&self) -> Vec<ModelChoice> {
        let vendor = |id: &str| self.of(List::Vendors).find(|v| str_at(v, "id") == Some(id)).and_then(|v| str_at(v, "name"));
        let choice = |m: &Value| {
            let named = ModelRef::read(m)?;
            let levels = m["variants"].as_array().into_iter().flatten().filter_map(|v| str_at(v, "id"));
            let mut efforts: Vec<String> = levels.map(str::to_owned).collect();
            if !efforts.is_empty() {
                efforts.insert(0, DEFAULT_EFFORT.to_owned());
            }
            Some(ModelChoice {
                id: named.name(),
                label: str_at(m, "name").unwrap_or(&named.id).to_owned(),
                default_effort: efforts.first().cloned(),
                efforts,
                vendor: Some(vendor(&named.vendor).unwrap_or(&named.vendor).to_owned()),
                ..ModelChoice::default()
            })
        };
        self.of(List::Models).filter(|m| m["enabled"] != false).filter_map(choice).collect()
    }

    fn commands(&self) -> Vec<SlashCommand> {
        let command = |name: &str, about: &str, builtin: bool| SlashCommand {
            name: name.to_owned(),
            description: about.to_owned(),
            argument_hint: None,
            aliases: Vec::new(),
            builtin,
        };
        let about = |v: &Value| str_at(v, "description").unwrap_or_default().to_owned();
        let mut commands = vec![command(COMPACT, "summarize the conversation to free up context", true)];
        for listed in self.of(List::Commands).chain(self.of(List::Skills)) {
            if let Some(name) = str_at(listed, "name").filter(|n| commands.iter().all(|c| c.name != *n)) {
                commands.push(command(name, &about(listed), false));
            }
        }
        commands
    }

    /// `info` with what the lists say.
    pub fn describe(&self, info: &ChatInfo) -> ChatInfo {
        ChatInfo {
            models: self.models(),
            commands: self.commands(),
            modes: self.agents().filter_map(|a| str_at(a, "id")).map(str::to_owned).collect(),
            default_model: self.default_model().map(|m| m.name()),
            ..info.clone()
        }
    }
}
