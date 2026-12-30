use std::collections::BTreeSet;

use crate::RelaunchWindow;
use ccm_domain::{MachineId, Provider, SessionId, SessionKey};
use serde_json::{Map, Value, json};

use crate::list::projects::Folder;
use crate::list::{Column, ProjectPick, Sort, TimeWindow};
use crate::tokens::layout::{SIDEBAR_MAX, SIDEBAR_MIN};

/// Cap on hosted sessions reclaimed per window from a relaunch argument.
const MAX_RELAUNCH_HOSTED: usize = 256;
/// Cap on filter tags restored per window from a relaunch argument.
const MAX_RELAUNCH_TAGS: usize = 64;
/// Cap on filter query length restored per window.
const MAX_RELAUNCH_TEXT: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelaunchSidebar {
    pub collapsed: bool,
    pub width: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelaunchFilters {
    pub text: String,
    pub project: Option<ProjectPick>,
    pub provider: Option<Provider>,
    pub machine: Option<MachineId>,
    pub tags: BTreeSet<String>,
    pub window: Option<TimeWindow>,
    pub sort: Sort,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionSeed {
    pub session: Option<SessionKey>,
    pub sidebar: Option<RelaunchSidebar>,
    pub filters: Option<RelaunchFilters>,
    /// Live hosted sessions whose home window was this window, re-claimed after restart for status badges.
    pub hosted: Vec<SessionKey>,
}

fn encode_session(session: &SessionKey) -> String {
    match &session.machine {
        MachineId::Local => session.id.to_string(),
        MachineId::Remote(machine) => format!("{machine}:{}", session.id),
    }
}

fn decode_session(value: &str) -> Option<SessionKey> {
    let (machine, id) = match value.rsplit_once(':') {
        Some((machine, id)) if !machine.is_empty() => (MachineId::Remote(machine.to_owned()), id),
        _ => (MachineId::Local, value),
    };
    Some(SessionKey { machine, id: SessionId::new(id).ok()? })
}

impl SessionSeed {
    pub fn envelope(&self) -> RelaunchWindow {
        RelaunchWindow { kind: ccm_domain::window::WindowKind::Session, placement: None, space: None, state: self.encode() }
    }
    pub fn encode(&self) -> Value {
        let mut obj = Map::new();
        if let Some(session) = &self.session {
            obj.insert("session".into(), json!(encode_session(session)));
        }
        if let Some(sidebar) = self.sidebar {
            obj.insert("sidebar".into(), json!({"collapsed": sidebar.collapsed, "width": sidebar.width.clamp(SIDEBAR_MIN, SIDEBAR_MAX)}));
        }
        if let Some(filters) = &self.filters {
            obj.insert("filters".into(), encode_filters(filters));
        }
        if !self.hosted.is_empty() {
            let hosted: Vec<Value> = self.hosted.iter().take(MAX_RELAUNCH_HOSTED).map(|s| json!(encode_session(s))).collect();
            obj.insert("hosted".into(), Value::Array(hosted));
        }
        Value::Object(obj)
    }

    pub fn decode(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        if obj.keys().any(|k| !matches!(k.as_str(), "session" | "sidebar" | "filters" | "hosted")) {
            return None;
        }
        let session = match obj.get("session") {
            Some(v) => Some(decode_session(v.as_str()?)?),
            None => None,
        };
        let sidebar = match obj.get("sidebar") {
            Some(v) => Some(decode_sidebar(v)?),
            None => None,
        };
        let filters = match obj.get("filters") {
            Some(v) => Some(decode_filters(v)?),
            None => None,
        };
        let hosted = match obj.get("hosted") {
            None => Vec::new(),
            Some(v) => v.as_array()?.iter().take(MAX_RELAUNCH_HOSTED).map(|v| decode_session(v.as_str()?)).collect::<Option<_>>()?,
        };
        Some(Self { session, sidebar, filters, hosted })
    }
}
fn encode_machine(machine: &MachineId) -> String {
    match machine {
        MachineId::Local => "local".to_owned(),
        MachineId::Remote(id) => format!("remote:{id}"),
    }
}

fn decode_machine(value: &str) -> Option<MachineId> {
    if value == "local" {
        return Some(MachineId::Local);
    }
    value.strip_prefix("remote:").filter(|id| !id.is_empty()).map(|id| MachineId::Remote(id.to_owned()))
}

fn encode_filters(filters: &RelaunchFilters) -> Value {
    let mut obj = Map::new();
    if !filters.text.is_empty() {
        let text: String = filters.text.chars().take(MAX_RELAUNCH_TEXT).collect();
        obj.insert("text".into(), json!(text));
    }
    if let Some(project) = &filters.project {
        let encoded = match project {
            ProjectPick::Name(name) => json!({"name": name}),
            ProjectPick::Space(space) => json!({"space": space}),
            ProjectPick::Project(id) => json!({"id": id}),
            ProjectPick::Other { space } => json!({"other": space.as_deref().unwrap_or_default()}),
            ProjectPick::Dir(Folder { machine: MachineId::Local, path }) => json!({"dir": path}),
            ProjectPick::Dir(Folder { machine: MachineId::Remote(id), path }) => json!({"dir": path, "machine": id}),
        };
        obj.insert("project".into(), encoded);
    }
    if let Some(provider) = filters.provider {
        obj.insert("provider".into(), json!(provider.as_str()));
    }
    if let Some(machine) = &filters.machine {
        obj.insert("machine".into(), json!(encode_machine(machine)));
    }
    if !filters.tags.is_empty() {
        let tags: Vec<Value> = filters.tags.iter().take(MAX_RELAUNCH_TAGS).map(|t| json!(t)).collect();
        obj.insert("tags".into(), Value::Array(tags));
    }
    if let Some(window) = filters.window {
        let w = match window {
            TimeWindow::Day => "day",
            TimeWindow::Week => "week",
            TimeWindow::Month => "month",
        };
        obj.insert("window".into(), json!(w));
    }
    if filters.sort != Sort::default() {
        let column = match filters.sort.column {
            Column::Project => "project",
            Column::Title => "title",
            Column::Updated => "updated",
            Column::Tokens => "tokens",
        };
        obj.insert("sort".into(), json!({"column": column, "descending": filters.sort.descending}));
    }
    Value::Object(obj)
}

fn decode_filters(value: &Value) -> Option<RelaunchFilters> {
    let obj = value.as_object()?;
    let text = obj.get("text").and_then(Value::as_str).map(|s| s.chars().take(MAX_RELAUNCH_TEXT).collect()).unwrap_or_default();
    let project = obj.get("project").and_then(Value::as_object).and_then(|p| {
        if let Some(name) = p.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            return Some(ProjectPick::Name(name.to_owned()));
        }
        if let Some(space) = p.get("space").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            return Some(ProjectPick::Space(space.to_owned()));
        }
        if let Some(id) = p.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            return Some(ProjectPick::Project(id.to_owned()));
        }
        if let Some(space) = p.get("other").and_then(Value::as_str) {
            return Some(ProjectPick::Other { space: Some(space.to_owned()).filter(|s| !s.is_empty()) });
        }
        let path = p.get("dir").and_then(Value::as_str).filter(|s| !s.is_empty())?;
        let machine = match p.get("machine").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(id) => MachineId::Remote(id.to_owned()),
            None => MachineId::Local,
        };
        Some(ProjectPick::Dir(Folder { machine, path: path.to_owned() }))
    });
    let provider = obj.get("provider").and_then(Value::as_str).and_then(Provider::parse);
    let machine = obj.get("machine").and_then(Value::as_str).and_then(decode_machine);
    let tags = obj
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().take(MAX_RELAUNCH_TAGS).filter_map(Value::as_str).filter(|t| !t.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default();
    let window = obj.get("window").and_then(Value::as_str).and_then(|s| match s {
        "day" => Some(TimeWindow::Day),
        "week" => Some(TimeWindow::Week),
        "month" => Some(TimeWindow::Month),
        _ => None,
    });
    let sort = obj
        .get("sort")
        .and_then(Value::as_object)
        .and_then(|s| {
            let column = match s.get("column")?.as_str()? {
                "project" => Column::Project,
                "title" => Column::Title,
                "updated" => Column::Updated,
                "tokens" => Column::Tokens,
                _ => return None,
            };
            let descending = s.get("descending")?.as_bool()?;
            Some(Sort { column, descending })
        })
        .unwrap_or_default();
    Some(RelaunchFilters { text, project, provider, machine, tags, window, sort })
}

fn decode_sidebar(value: &Value) -> Option<RelaunchSidebar> {
    let obj = value.as_object()?;
    let collapsed = obj.get("collapsed")?.as_bool()?;
    let width = u32::try_from(obj.get("width")?.as_u64()?).ok()?.clamp(SIDEBAR_MIN, SIDEBAR_MAX);
    Some(RelaunchSidebar { collapsed, width })
}
