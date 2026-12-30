pub use crate::windows::codec::{RelaunchFilters, RelaunchSidebar, SessionSeed};
use rune::WindowPlacement;
use serde_json::{Map, Value, json};
pub type RelaunchWindow = ccm_domain::window::RelaunchWindow<WindowPlacement, Value>;

/// Cap on windows restored from a relaunch argument so malformed input stays bounded.
const MAX_RELAUNCH_WINDOWS: usize = 32;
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

/// The flag a restarted app reads to reopen every open window (session, sidebar, placement; active window first).
pub const RELAUNCH_WINDOWS: &str = "--relaunch-windows";

/// The arguments that reopen every open window after a restart (active window first).
pub fn relaunch_windows_args(windows: &[RelaunchWindow]) -> Vec<String> {
    if windows.is_empty() {
        return Vec::new();
    }
    let items: Vec<Value> = windows.iter().take(MAX_RELAUNCH_WINDOWS).map(encode_window).collect();
    vec![RELAUNCH_WINDOWS.to_owned(), Value::Array(items).to_string()]
}

/// Active window first. Unknown kinds and malformed seeds are skipped independently.
pub fn relaunch_windows(args: &[String]) -> Vec<RelaunchWindow> {
    if let Some(raw) = args.iter().position(|a| a == RELAUNCH_WINDOWS).and_then(|at| args.get(at + 1)) {
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else { return Vec::new() };
        return items.iter().take(MAX_RELAUNCH_WINDOWS).filter_map(decode_window).collect();
    }
    Vec::new()
}

fn encode_window(window: &RelaunchWindow) -> Value {
    let mut obj = Map::new();
    obj.insert("kind".into(), json!(window.kind));
    obj.insert("state".into(), window.state.clone());
    if let Some(p) = window.placement.filter(valid_placement) {
        obj.insert("placement".into(), encode_placement(&p));
    }
    if let Some(space) = window.space.filter(|&s| s > 0) {
        obj.insert("space".into(), json!(space));
    }
    Value::Object(obj)
}

fn decode_window(value: &Value) -> Option<RelaunchWindow> {
    let obj = value.as_object()?;
    let kind = serde_json::from_value(obj.get("kind")?.clone()).ok()?;
    let seed = crate::windows::WindowSpawn::decode(kind, obj.get("state")?)?;
    let placement = obj.get("placement").and_then(decode_placement);
    let space = obj.get("space").and_then(Value::as_u64).filter(|&s| s > 0);
    Some(RelaunchWindow { kind, placement, space, state: seed.encode() })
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

    use crate::list::{Column, ProjectPick, Sort, TimeWindow, projects::Folder};
    use crate::tokens::layout::SIDEBAR_MIN;
    use ccm_domain::{MachineId, Provider, SessionId, SessionKey};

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
            let seed = SessionSeed { filters: Some(filters), ..Default::default() };
            assert_eq!(SessionSeed::decode(&seed.encode()), Some(seed));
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
            provider: Some(Provider::OpenCode),
            machine: Some(MachineId::Remote("box:22".into())),
            ..RelaunchFilters::default()
        };
        let mut windows = vec![
            SessionSeed {
                session: Some(key(MachineId::Local, "abc-123")),
                sidebar: Some(RelaunchSidebar { collapsed: false, width: 320 }),
                filters: Some(filters_one),
                hosted: vec![key(MachineId::Local, "abc-123"), key(MachineId::Local, "bg-1")],
            }
            .envelope(),
            SessionSeed {
                session: Some(key(MachineId::Remote("box:22".into()), "rem-1")),
                sidebar: Some(RelaunchSidebar { collapsed: true, width: SIDEBAR_MIN }),
                filters: Some(filters_two),
                hosted: vec![key(MachineId::Remote("box:22".into()), "rem-1")],
            }
            .envelope(),
            SessionSeed { filters: Some(RelaunchFilters::default()), ..Default::default() }.envelope(),
            SessionSeed::default().envelope(),
        ];
        windows[0].placement = Some(placement);
        windows[0].space = Some(626);
        windows[1].space = Some(482);
        let args = relaunch_windows_args(&windows);
        assert_eq!(relaunch_windows(&args), windows);
    }

    #[test]
    fn reject_legacy_unknown_and_invalid_seeds() {
        for raw in [
            "not-json",
            r#"[{"session":"a"},{"kind":"unknown","state":{}},{"kind":"session","state":{"session":"bad/id"}},{"kind":"session"},{"kind":"session","state":false}]"#,
        ] {
            assert!(relaunch_windows(&[RELAUNCH_WINDOWS.into(), raw.into()]).is_empty());
        }
    }

    #[test]
    fn relaunch_windows_caps_excessive_window_counts() {
        let many: Vec<RelaunchWindow> = (0..50).map(|_| SessionSeed::default().envelope()).collect();
        let args = relaunch_windows_args(&many);
        assert_eq!(relaunch_windows(&args).len(), MAX_RELAUNCH_WINDOWS);
    }
}
