use std::collections::BTreeSet;

use ccm_domain::{MachineId, Provider, SessionId, SessionKey};
use rune::WindowPlacement;
use serde_json::{Map, Value, json};

use crate::list::projects::Folder;
use crate::list::{Column, ProjectPick, Sort, TimeWindow};
use crate::tokens::layout::{SIDEBAR_MAX, SIDEBAR_MIN};

/// Cap on windows restored from a relaunch argument so malformed input stays bounded.
const MAX_RELAUNCH_WINDOWS: usize = 32;
/// Cap on hosted sessions reclaimed per window from a relaunch argument.
const MAX_RELAUNCH_HOSTED: usize = 256;
/// Cap on filter tags restored per window from a relaunch argument.
const MAX_RELAUNCH_TAGS: usize = 64;
/// Cap on filter query length restored per window.
const MAX_RELAUNCH_TEXT: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildIdentity {
    pub version: String,
    pub build: String,
    pub commit: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    Current,
    Ready {
        target: BuildIdentity,
        blocked_reason: Option<String>,
    },
    Restarting,
    Failed {
        target: BuildIdentity,
        reason: String,
    },
}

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
pub struct RelaunchWindow {
    pub session: Option<SessionKey>,
    pub sidebar: Option<RelaunchSidebar>,
    pub filters: Option<RelaunchFilters>,
    pub placement: Option<WindowPlacement>,
    /// macOS managed desktop Space id (`SLSCopySpacesForWindows`), restored before status numbers publish.
    pub space: Option<u64>,
    /// Live hosted sessions whose home window was this window, re-claimed after restart for status badges.
    pub hosted: Vec<SessionKey>,
}

pub trait UpdateHost: Send + Sync {
    fn running(&self) -> Option<BuildIdentity>;
    fn poll(&self) -> UpdateState;
    fn force_poll(&self) -> UpdateState;
    fn dismiss_failure(&self);
    fn begin_restart(&self, relaunch_args: &[String]) -> Result<(), String>;
    fn window_space(&self, _window_number: u32) -> Option<u64> {
        None
    }
    fn move_window_to_space(&self, _window_number: u32, _space: u64, on_done: Box<dyn FnOnce() + Send>) {
        on_done();
    }
}

#[derive(Default)]
pub struct NoopUpdateHost;

impl UpdateHost for NoopUpdateHost {
    fn running(&self) -> Option<BuildIdentity> {
        None
    }
    fn poll(&self) -> UpdateState {
        UpdateState::Current
    }
    fn force_poll(&self) -> UpdateState {
        self.poll()
    }
    fn dismiss_failure(&self) {}
    fn begin_restart(&self, _: &[String]) -> Result<(), String> {
        Err("Restart requires an installed app bundle.".into())
    }
}

/// The flag a restarted app reads to reopen one session (retained for compatibility with older builds).
pub const RELAUNCH_SESSION: &str = "--relaunch-session";
/// The flag a restarted app reads to reopen every open window (session, sidebar, placement; active window first).
pub const RELAUNCH_WINDOWS: &str = "--relaunch-windows";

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

/// The arguments that reopen `session` after a restart: a remote one as `<machine>:<id>`, since an id never holds `:`.
pub fn relaunch_args(session: &SessionKey) -> Vec<String> {
    vec![RELAUNCH_SESSION.to_owned(), encode_session(session)]
}

/// The session `args` ask to reopen; a malformed value reopens nothing.
pub fn relaunch_session(args: &[String]) -> Option<SessionKey> {
    let value = args.iter().position(|a| a == RELAUNCH_SESSION).and_then(|at| args.get(at + 1))?;
    decode_session(value)
}

/// The arguments that reopen every open window after a restart (active window first).
pub fn relaunch_windows_args(windows: &[RelaunchWindow]) -> Vec<String> {
    if windows.is_empty() {
        return Vec::new();
    }
    let items: Vec<Value> = windows.iter().take(MAX_RELAUNCH_WINDOWS).map(encode_window).collect();
    vec![RELAUNCH_WINDOWS.to_owned(), Value::Array(items).to_string()]
}

/// Every window `args` ask to reopen, falling back to `--relaunch-session` from an older build.
pub fn relaunch_windows(args: &[String]) -> Vec<RelaunchWindow> {
    if let Some(raw) = args.iter().position(|a| a == RELAUNCH_WINDOWS).and_then(|at| args.get(at + 1)) {
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else { return Vec::new() };
        return items.iter().take(MAX_RELAUNCH_WINDOWS).filter_map(decode_window).collect();
    }
    relaunch_session(args).map(|session| vec![RelaunchWindow { session: Some(session), ..RelaunchWindow::default() }]).unwrap_or_default()
}

fn encode_window(window: &RelaunchWindow) -> Value {
    let mut obj = Map::new();
    if let Some(session) = &window.session {
        obj.insert("session".into(), json!(encode_session(session)));
    }
    if let Some(sidebar) = window.sidebar {
        obj.insert("sidebar".into(), json!({"collapsed": sidebar.collapsed, "width": sidebar.width.clamp(SIDEBAR_MIN, SIDEBAR_MAX)}));
    }
    if let Some(filters) = &window.filters {
        obj.insert("filters".into(), encode_filters(filters));
    }
    if let Some(p) = window.placement.filter(valid_placement) {
        obj.insert("placement".into(), encode_placement(&p));
    }
    if let Some(space) = window.space.filter(|&s| s > 0) {
        obj.insert("space".into(), json!(space));
    }
    if !window.hosted.is_empty() {
        let hosted: Vec<Value> = window.hosted.iter().take(MAX_RELAUNCH_HOSTED).map(|s| json!(encode_session(s))).collect();
        obj.insert("hosted".into(), Value::Array(hosted));
    }
    Value::Object(obj)
}

fn decode_window(value: &Value) -> Option<RelaunchWindow> {
    let obj = value.as_object()?;
    let session = match obj.get("session") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => decode_session(s),
        Some(_) => None,
    };
    let sidebar = obj.get("sidebar").and_then(decode_sidebar);
    let filters = obj.get("filters").and_then(decode_filters);
    let placement = obj.get("placement").and_then(decode_placement);
    let space = obj.get("space").and_then(Value::as_u64).filter(|&s| s > 0);
    let hosted = obj
        .get("hosted")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().take(MAX_RELAUNCH_HOSTED).filter_map(|v| v.as_str().and_then(decode_session)).collect())
        .unwrap_or_default();
    Some(RelaunchWindow { session, sidebar, filters, placement, space, hosted })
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
    let provider = obj.get("provider").and_then(Value::as_str).and_then(|s| match s {
        "claude" => Some(Provider::Claude),
        "agy" => Some(Provider::Agy),
        "codex" => Some(Provider::Codex),
        _ => None,
    });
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

pub(crate) fn valid_placement(p: &WindowPlacement) -> bool {
    p.scale.is_finite() && p.scale > 0.0 && p.content_size.0 > 0 && p.content_size.1 > 0
}

fn encode_rect(((x, y), (w, h)): ((i32, i32), (u32, u32))) -> Value {
    json!([x, y, w, h])
}

fn decode_rect(value: &Value) -> Option<((i32, i32), (u32, u32))> {
    let arr = value.as_array()?;
    let [x, y, w, h] = arr.as_slice() else { return None };
    let x = i32::try_from(x.as_i64()?).ok()?;
    let y = i32::try_from(y.as_i64()?).ok()?;
    let w = u32::try_from(w.as_u64()?).ok()?;
    let h = u32::try_from(h.as_u64()?).ok()?;
    Some(((x, y), (w, h)))
}

fn decode_i32_pair(value: &Value) -> Option<(i32, i32)> {
    let [a, b] = value.as_array()?.as_slice() else { return None };
    Some((i32::try_from(a.as_i64()?).ok()?, i32::try_from(b.as_i64()?).ok()?))
}

fn decode_u32_pair(value: &Value) -> Option<(u32, u32)> {
    let [a, b] = value.as_array()?.as_slice() else { return None };
    Some((u32::try_from(a.as_u64()?).ok()?, u32::try_from(b.as_u64()?).ok()?))
}

fn encode_placement(p: &WindowPlacement) -> Value {
    let mut obj = Map::new();
    obj.insert("position".into(), json!([p.position.0, p.position.1]));
    obj.insert("content_position".into(), json!([p.content_position.0, p.content_position.1]));
    obj.insert("content_size".into(), json!([p.content_size.0, p.content_size.1]));
    obj.insert("scale".into(), json!(p.scale));
    obj.insert("maximized".into(), json!(p.maximized));
    obj.insert("minimized".into(), json!(p.minimized));
    obj.insert("full_screen".into(), json!(p.full_screen));
    if let Some(restore) = p.restore {
        obj.insert("restore".into(), encode_rect(restore));
    }
    if let Some(display) = p.display {
        obj.insert("display".into(), encode_rect(display));
    }
    if let Some(work_area) = p.work_area {
        obj.insert("work_area".into(), encode_rect(work_area));
    }
    Value::Object(obj)
}

fn decode_placement(value: &Value) -> Option<WindowPlacement> {
    let obj = value.as_object()?;
    let position = decode_i32_pair(obj.get("position")?)?;
    let content_position = decode_i32_pair(obj.get("content_position")?)?;
    let content_size = decode_u32_pair(obj.get("content_size")?)?;
    let scale = obj.get("scale")?.as_f64()?;
    let placement = WindowPlacement {
        position,
        content_position,
        content_size,
        scale,
        maximized: obj.get("maximized").and_then(Value::as_bool).unwrap_or(false),
        minimized: obj.get("minimized").and_then(Value::as_bool).unwrap_or(false),
        full_screen: obj.get("full_screen").and_then(Value::as_bool).unwrap_or(false),
        restore: obj.get("restore").and_then(decode_rect),
        display: obj.get("display").and_then(decode_rect),
        work_area: obj.get("work_area").and_then(decode_rect),
    };
    valid_placement(&placement).then_some(placement)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(machine: MachineId, id: &str) -> SessionKey {
        SessionKey { machine, id: SessionId::new(id).unwrap_or_else(|e| panic!("{e}")) }
    }

    #[test]
    fn relaunch_args_round_trip_local_and_remote_sessions() {
        for session in [key(MachineId::Local, "abc-123"), key(MachineId::Remote("host:22".into()), "r_1")] {
            let mut args = vec!["--other".to_owned()];
            args.extend(relaunch_args(&session));
            assert_eq!(relaunch_session(&args), Some(session));
        }
    }

    #[test]
    fn a_malformed_relaunch_session_reopens_nothing() {
        let args = |list: &[&str]| list.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        let bad: [&[&str]; 5] = [
            &[RELAUNCH_SESSION],
            &[RELAUNCH_SESSION, "a/b"],
            &[RELAUNCH_SESSION, "m:"],
            &[RELAUNCH_SESSION, ":x"],
            &["--relaunch-sessions", "x"],
        ];
        for bad in bad {
            assert_eq!(relaunch_session(&args(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn every_project_filter_survives_a_relaunch() {
        for pick in [
            ProjectPick::Space("personal".into()),
            ProjectPick::Project("019a-b".into()),
            ProjectPick::Other { space: None },
            ProjectPick::Other { space: Some("acme".into()) },
            ProjectPick::Name("inbox".into()),
        ] {
            let filters = RelaunchFilters { project: Some(pick), ..RelaunchFilters::default() };
            assert_eq!(decode_filters(&encode_filters(&filters)), Some(filters));
        }
    }

    #[test]
    fn relaunch_windows_round_trip_sessions_sidebars_and_placements() {
        let placement = WindowPlacement {
            position: (-120, 80),
            content_position: (-120, 108),
            content_size: (2560, 1600),
            scale: 2.0,
            maximized: true,
            minimized: false,
            full_screen: false,
            restore: None,
            display: Some(((0, 0), (3840, 2160))),
            work_area: Some(((0, 50), (3840, 2110))),
        };
        let filters_one = RelaunchFilters {
            text: "login".into(),
            project: Some(ProjectPick::Dir(Folder { machine: MachineId::Local, path: "/Users/z/dev/app".into() })),
            provider: Some(Provider::Agy),
            machine: Some(MachineId::Local),
            tags: ["bug".to_owned(), "wip".to_owned()].into_iter().collect(),
            window: Some(TimeWindow::Week),
            sort: Sort { column: Column::Title, descending: false },
        };
        let filters_two = RelaunchFilters {
            project: Some(ProjectPick::Dir(Folder { machine: MachineId::Remote("box:22".into()), path: "/home/z/repo".into() })),
            provider: Some(Provider::Codex),
            machine: Some(MachineId::Remote("box:22".into())),
            ..RelaunchFilters::default()
        };
        let windows = vec![
            RelaunchWindow {
                session: Some(key(MachineId::Local, "abc-123")),
                sidebar: Some(RelaunchSidebar { collapsed: false, width: 320 }),
                filters: Some(filters_one),
                placement: Some(placement),
                space: Some(626),
                hosted: vec![key(MachineId::Local, "abc-123"), key(MachineId::Local, "bg-1")],
            },
            RelaunchWindow {
                session: Some(key(MachineId::Remote("box:22".into()), "rem-1")),
                sidebar: Some(RelaunchSidebar { collapsed: true, width: SIDEBAR_MIN }),
                filters: Some(filters_two),
                placement: None,
                space: Some(482),
                hosted: vec![key(MachineId::Remote("box:22".into()), "rem-1")],
            },
            RelaunchWindow { filters: Some(RelaunchFilters::default()), ..RelaunchWindow::default() },
            RelaunchWindow::default(),
        ];
        let args = relaunch_windows_args(&windows);
        assert_eq!(relaunch_windows(&args), windows);
    }

    #[test]
    fn relaunch_windows_falls_back_to_relaunch_session_and_rejects_malformed_input() {
        let legacy = relaunch_args(&key(MachineId::Local, "legacy-1"));
        assert_eq!(
            relaunch_windows(&legacy),
            vec![RelaunchWindow { session: Some(key(MachineId::Local, "legacy-1")), ..RelaunchWindow::default() }]
        );
        let malformed = vec![RELAUNCH_WINDOWS.to_owned(), "not-json".to_owned()];
        assert!(relaunch_windows(&malformed).is_empty());
        let bad_fields = vec![
            RELAUNCH_WINDOWS.to_owned(),
            r#"[{"session":"bad/id","space":0,"hosted":["good-1","bad/2"],"sidebar":{"collapsed":false,"width":99999},"filters":{"project":{"name":"inbox"},"provider":"nope","machine":"remote:","tags":["ok",""],"window":"century","sort":{"column":"bogus","descending":false}},"placement":{"position":[0,0],"content_position":[0,0],"content_size":[0,0],"scale":2.0}}]"#.to_owned(),
        ];
        assert_eq!(
            relaunch_windows(&bad_fields),
            vec![RelaunchWindow {
                session: None,
                sidebar: Some(RelaunchSidebar { collapsed: false, width: SIDEBAR_MAX }),
                filters: Some(RelaunchFilters {
                    project: Some(ProjectPick::Name("inbox".into())),
                    tags: ["ok".to_owned()].into_iter().collect(),
                    ..RelaunchFilters::default()
                }),
                placement: None,
                space: None,
                hosted: vec![key(MachineId::Local, "good-1")],
            }]
        );
    }

    #[test]
    fn relaunch_windows_caps_excessive_window_counts() {
        let many: Vec<RelaunchWindow> = (0..50).map(|_| RelaunchWindow::default()).collect();
        let args = relaunch_windows_args(&many);
        assert_eq!(relaunch_windows(&args).len(), MAX_RELAUNCH_WINDOWS);
    }
}
