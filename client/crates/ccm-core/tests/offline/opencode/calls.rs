//! What is asked of the service with no session hosted, through the dispatcher every other CLI's is asked through.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use ccm_core::driver::{DriverError, DriverFactory, DriverSpec, NativeCall, NativeDone, UsageFailure};
use ccm_core::hosts::{Clis, wall_clock};
use ccm_core::opencode::{GONE, WORKING, unguarded};
use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatInfo;
use ccm_domain::usage::{Meter, UsageBucket, UsageSnapshot};
use claude_code_manager_core::store::opencode::ids::message_uuid;
use serde_json::{Value, json};

use super::place::{Place, info};
use super::played::{fixture, lists};
use crate::NEVER;
use crate::http::{Asked, Server};
use crate::sid;

const SESSION: &str = "ses_d43dd33bcffeL1SgWUQFwQRoOU";
const COPY: &str = "ses_d43dd3163ffd5zTVSvh36QVIsT";

fn clis() -> Clis {
    Clis { clock: wall_clock() }
}

fn native(place: &Place, call: NativeCall) -> Result<NativeDone, DriverError> {
    clis().native(Provider::OpenCode, place.spec(), call)
}

fn archive(place: &Place) -> Result<NativeDone, DriverError> {
    native(place, NativeCall::Archive { session: sid(SESSION) })
}

fn refused<T: std::fmt::Debug>(why: &str) -> Result<T, DriverError> {
    Err(DriverError::Refused(why.to_owned()))
}

/// Every call so far but `GET /api/info`, as its line and body.
fn calls(asked: &mpsc::Receiver<Asked>) -> Vec<(String, Value)> {
    let calls = asked.try_iter().filter(|a| a.line() != "GET /api/info");
    calls.map(|a| (a.line().to_owned(), serde_json::from_str(&a.body).unwrap_or(Value::Null))).collect()
}

fn probe(spec: DriverSpec) -> Result<ChatInfo, DriverError> {
    let (tx, came) = mpsc::channel();
    clis().probe(Provider::OpenCode, spec, Box::new(move |answer| drop(tx.send(answer))));
    came.recv_timeout(NEVER).unwrap()
}

fn usage(place: &Place) -> Result<UsageSnapshot, UsageFailure> {
    let (tx, came) = mpsc::channel();
    clis().usage(Provider::OpenCode, place.spec(), Box::new(move |answer| drop(tx.send(answer))));
    came.recv_timeout(NEVER).unwrap()
}

#[test]
fn what_opencode_offers_is_asked_of_a_running_service_and_starts_one_only_once_it_was_chosen() {
    let place = Place::new();
    assert_eq!(probe(place.spec()), Err(DriverError::NotRunning));
    assert_eq!(usage(&place), Err(UsageFailure::Missing), "no row of limits either");
    assert_eq!(place.runs().len(), 0);
    let lists = lists(&fixture("open"));
    let loading = AtomicUsize::new(0);
    let (url, asked) = Server::answering(move |asked| {
        let path = asked.line().trim_start_matches("GET ").split('?').next().unwrap();
        match path {
            "/api/info" => info(std::process::id(), "2.6.7"),
            "/api/plugin" if loading.fetch_add(1, Ordering::SeqCst) < 3 => (200, json!({"data": []}).to_string()),
            path => lists.get(path).map_or((404, "{}".into()), |body| (200, body.to_string())),
        }
    });
    place.starts(&url);
    let info = probe(DriverSpec { start_service: true, ..place.spec() }).unwrap();
    assert_eq!(place.runs().len(), 1);
    assert_eq!((info.provider, info.version.as_deref()), (Provider::OpenCode, Some("2.6.7")));
    let models: Vec<(&str, Option<&str>)> = info.models.iter().map(|m| (m.id.as_str(), m.vendor.as_deref())).collect();
    assert!(models.contains(&("stub/m", Some("Stub"))), "{models:?}");
    assert!(info.modes.contains(&"plan".to_owned()) && info.commands.iter().any(|c| c.name == "compact"));
    let calls = calls(&asked);
    let folder = place.root.join("work").display().to_string().replace('/', "%2F");
    assert_eq!(calls.iter().filter(|(line, _)| line.starts_with("GET /api/plugin?")).count(), 4, "until its plugins are loaded");
    assert!(calls.iter().all(|(line, _)| line.ends_with(&format!("?location[directory]={folder}"))), "{calls:#?}");
    assert_eq!(probe(place.spec()), Ok(info), "one that runs is simply asked");
}

#[test]
fn the_go_allowance_and_each_budget_are_limits() {
    let place = Place::new();
    let meter = |percent: f64, resets: i64| json!({"percent": percent, "limited": false, "resetsAt": resets});
    let budget = |id: &str, spent: f64, limit: f64, models: Value| json!({"id": id, "limit": limit, "spent": spent, "models": models, "vendors": [], "resetsAt": 9000});
    let models = |names: &[&str]| names.iter().map(|n| json!({"providerID": "p", "modelID": n, "name": n})).collect::<Value>();
    let info = json!({"data": {
        "workspace": {"id": "w", "usageURL": "https://example.org"},
        "go": {"rolling": meter(12.4, 1000), "weekly": meter(99.6, 2000), "monthly": meter(0.0, 3000)},
        "budgets": [budget("all", 5.0, 20.0, json!([])), budget("two", 30.0, 20.0, models(&["A", "B"])), budget("four", 0.0, 0.0, models(&["A", "B", "C", "D"]))]
    }});
    let asked = place.serve(move |_| (200, info.clone()));
    let bucket = |id: &str, label: &str, used_percent: u8, resets: i64, window_ms: Option<i64>| UsageBucket {
        id: id.into(),
        label: label.into(),
        used_percent,
        resets_at_ms: Some(resets),
        window_ms,
    };
    let buckets = vec![
        bucket("go/rolling", "Go · 5-hour", 12, 1000, Some(5 * 60 * 60 * 1000)),
        bucket("go/weekly", "Go · Weekly", 100, 2000, Some(7 * 24 * 60 * 60 * 1000)),
        bucket("go/monthly", "Go · Monthly", 0, 3000, None),
        bucket("budget/all", "Monthly budget", 25, 9000, None),
        bucket("budget/two", "Monthly budget · A, B", 100, 9000, None),
        bucket("budget/four", "Monthly budget · A and 3 more", 100, 9000, None),
    ];
    assert_eq!(usage(&place), Ok(UsageSnapshot { plan: None, buckets, meter: Meter::default() }));
    assert!(calls(&asked)[0].0.starts_with("GET /api/experimental/usage/limits?location[directory]="));
    place.serve(|_| (200, json!({"data": null})));
    assert_eq!(usage(&place), Err(UsageFailure::NoLimits("OpenCode reports no limits for this sign-in".into())));
    place.serve(|_| (404, json!({"message": "no such route"})));
    assert_eq!(usage(&place), Err(UsageFailure::Missing), "an experiment that a later version may drop");
}

/// Two turns; the ids of their ends and of the row after the first.
fn two_turns(place: &Place) -> (String, String, String) {
    let mut talk = place.db.begin(SESSION, "/w", 1_798_452_727_000);
    talk.user("one").reply("1", &[]).idle("succeeded");
    talk.user("two").reply("2", &[]).idle("succeeded");
    let ids = |kind: &str| -> Vec<String> {
        let sql = "select id from session_message where session_id = ?1 and type = ?2 order by seq";
        let mut stored = place.db.writer.prepare(sql).unwrap();
        stored.query_map([SESSION, kind], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    let (ends, prompts) = (ids("idle"), ids("user"));
    (ends[0].clone(), ends[1].clone(), prompts[1].clone())
}

#[test]
fn a_fork_keeps_the_turn_it_is_offered_on_and_none_of_ccms_rules() {
    let place = Place::new();
    let (first, last, next) = two_turns(&place);
    let ask = |action: &str| json!({"action": action, "resource": "*", "effect": "ask"});
    let ours = json!([ask("shell"), ask("edit"), ask("external_directory")]);
    let made = json!({"data": {"id": COPY, "permissions": ours}});
    let asked = place.serve(move |asked| if asked.line().starts_with("PATCH") { (204, Value::Null) } else { (200, made.clone()) });
    let fork = |end: &str| native(&place, NativeCall::Fork { session: sid(SESSION), point: message_uuid(end).to_string() });
    assert_eq!(fork(&first), Ok(NativeDone::Forked(sid(COPY))));
    let path = format!("POST /api/session/{SESSION}/fork");
    let cleared = (format!("PATCH /api/session/{COPY}"), json!({"permissions": []}));
    assert_eq!(calls(&asked), [(path.clone(), json!({"before": next})), cleared.clone()]);
    assert_eq!(fork(&last), Ok(NativeDone::Forked(sid(COPY))));
    assert_eq!(calls(&asked), [(path, json!({})), cleared], "the last turn's is of the whole session");
    let unknown = native(&place, NativeCall::Fork { session: sid(SESSION), point: "nothing".into() });
    assert!(matches!(&unknown, Err(DriverError::Refused(why)) if why.contains("nothing")), "{unknown:?}");
    assert_eq!(calls(&asked), []);
    let theirs = json!({"data": {"id": COPY, "permissions": [ask("shell")]}});
    let asked = place.serve(move |_| (200, theirs.clone()));
    assert_eq!(fork(&first), Ok(NativeDone::Forked(sid(COPY))));
    assert_eq!(calls(&asked).len(), 1, "the user's own rules are copied");
}

/// Answers an archive's calls: the session's `time`, its jobs, and what runs in the service.
fn working(place: &Place, time: Value, jobs: Value, active: Value) -> mpsc::Receiver<Asked> {
    place.serve(move |asked| match asked.line().split('?').next().unwrap() {
        "GET /api/session/active" => (200, json!({"data": active})),
        "GET /api/experimental/job" => (200, json!({"data": jobs})),
        line if line.starts_with("GET /api/session/") => (200, json!({"data": {"id": SESSION, "time": time}})),
        _ => (204, Value::Null),
    })
}

#[test]
fn only_a_session_nobody_works_on_is_archived() {
    let place = Place::new();
    place.db.begin(SESSION, "/w", 1000);
    let archived =
        |asked: &mpsc::Receiver<Asked>| calls(asked).last() == Some(&(format!("PATCH /api/session/{SESSION}"), json!({"archived": true})));
    let (idle, busy) = (json!({"busy": 5, "idle": 6}), json!({"busy": 6, "idle": 5}));
    let asked = working(&place, idle.clone(), json!([{"id": "sh_1", "status": "completed"}]), json!({}));
    assert_eq!(archive(&place), Ok(NativeDone::Archived));
    assert!(archived(&asked));
    let asked = working(&place, json!({}), json!([]), json!({}));
    assert_eq!(archive(&place), Ok(NativeDone::Archived), "one that never ran");
    assert!(archived(&asked));
    let editor = place.program("acp", false);
    let ended = json!({"busy": 9_000_000_000_000_i64, "idle": 9_000_000_000_001_i64});
    let asked = working(&place, ended, json!([]), json!({}));
    assert_eq!((archive(&place), archived(&asked)), (Ok(NativeDone::Archived), true), "an editor with nothing to do");
    drop(editor);
    let asked = working(&place, idle, json!([{"id": "ses_2", "status": "running", "kind": "subagent"}]), json!({}));
    assert_eq!((archive(&place), archived(&asked)), (refused(WORKING), false), "a job of its own or of a subagent's");
    let asked = working(&place, busy.clone(), json!([]), json!({SESSION: {}}));
    assert_eq!((archive(&place), archived(&asked)), (refused(WORKING), false), "a turn in the service");
    let editor = place.program("acp", false);
    let future = json!({"busy": 9_000_000_000_000_i64, "idle": 5});
    let asked = working(&place, future.clone(), json!([]), json!({}));
    assert_eq!((archive(&place), archived(&asked)), (refused(WORKING), false), "a turn in an editor's own server");
    drop(editor);
    let asked = working(&place, future, json!([]), json!({}));
    assert_eq!(archive(&place), Ok(NativeDone::Archived), "a turn whose program was killed");
    assert!(archived(&asked));
}

/// Just started, as a Delete may start it, the service lists nothing for a moment.
#[test]
fn a_turn_the_service_lists_only_when_asked_again_keeps_its_session() {
    let place = Place::new();
    place.db.begin(SESSION, "/w", 1000);
    let looks = AtomicUsize::new(0);
    let asked = place.serve(move |asked| match asked.line().split('?').next().unwrap() {
        "GET /api/session/active" if looks.fetch_add(1, Ordering::SeqCst) == 0 => (200, json!({"data": {}})),
        "GET /api/session/active" => (200, json!({"data": {SESSION: {}}})),
        "GET /api/experimental/job" => (200, json!({"data": []})),
        line if line.starts_with("GET /api/session/") => (200, json!({"data": {"id": SESSION, "time": {"busy": 6, "idle": 5}}})),
        _ => (204, Value::Null),
    });
    assert_eq!(archive(&place), refused(WORKING));
    assert!(calls(&asked).iter().all(|(line, _)| line.starts_with("GET ")));
}

#[test]
fn a_session_the_service_does_not_have_is_gone_or_in_another_database() {
    let place = Place::new();
    let unknown = json!({"_tag": "SessionNotFoundError", "message": "Session not found"});
    place.serve(move |_| (404, unknown.clone()));
    assert_eq!(archive(&place), refused(GONE));
    place.db.begin(SESSION, "/w", 1000);
    let other = format!(
        "OpenCode's service keeps its sessions in another database than the one ccm reads ({}); check OPENCODE_DB.",
        place.db.home.db.display()
    );
    assert_eq!(archive(&place), refused(&other));
    std::fs::remove_file(place.state_file()).unwrap();
    assert_eq!(archive(&place), refused("the test starts no service"), "it is started for a Delete");
    place.serve(|_| (500, json!({"message": "disk full"})));
    assert_eq!(archive(&place), refused("disk full"));
}

#[test]
fn a_workspace_whose_guard_opencode_did_not_load_is_found_while_it_is_open() {
    let place = Place::new();
    let (first, second) = (PathBuf::from("/s/w/1"), PathBuf::from("/s/w/10"));
    let all = [first.clone(), second.clone()];
    assert_eq!(unguarded(&place.db.home, &all), [], "no service runs, and none is started");
    let plugin =
        |id: Value, path: &str, state: Value| json!({"id": id, "source": {"type": "local", "path": path}, "features": {}, "state": state});
    let own = "/s/w/1/.opencode/plugins/ccm-guard.js";
    let active = plugin(json!("ccm.guard"), own, json!({"status": "active"}));
    let failed = plugin(Value::Null, own, json!({"status": "failed", "error": "Unexpected token"}));
    let other = plugin(json!("theirs"), "/s/w/1/.opencode/plugins/theirs.js", json!({"status": "failed", "error": "x"}));
    let found = |open: Value, plugins: &[&Value]| {
        let plugins = json!({"data": plugins});
        let asked =
            place.serve(move |asked| if asked.line() == "GET /api/debug/location" { (200, open.clone()) } else { (200, plugins.clone()) });
        (unguarded(&place.db.home, &all), calls(&asked).len())
    };
    let open = json!([{"directory": "/elsewhere"}, {"directory": "/s/w/1/worktrees/app"}]);
    assert_eq!(found(open.clone(), &[&other, &active]), (vec![], 2));
    let mend = "Run ccm space sync, then opencode service restart";
    let broken = format!("OpenCode could not load {own}: Unexpected token. {mend}");
    assert_eq!(found(open.clone(), &[&failed]).0, [(first.clone(), broken.clone())]);
    assert_eq!(found(open.clone(), &[&failed, &active]).0, [(first.clone(), broken)], "the version before the edit still guards");
    let off = format!("OpenCode runs without {own}; look for \"-ccm.guard\" in its settings. {mend}");
    assert_eq!(found(open, &[&other]).0, [(first, off)]);
    assert_eq!(found(json!([{"directory": "/elsewhere"}]), &[]), (vec![], 1), "asking would open the folder");
    let of_app = place.program_at("/Applications/OpenCode.app/Contents/Resources/opencode-cli", "serve", None);
    let pid = of_app.pid();
    let (url, _asked) = Server::answering(move |asked| match asked.line() {
        "GET /api/info" => info(pid, "2.6.7"),
        "GET /api/debug/location" => (200, r#"[{"directory": "/s/w/1"}]"#.into()),
        _ => (200, json!({"data": [{"id": "theirs", "state": {"status": "active"}}]}).to_string()),
    });
    place.register(&url, pid, "2.6.7");
    let mended = &unguarded(&place.db.home, &all)[0].1;
    let restart = "then /Applications/OpenCode.app/Contents/Resources/opencode-cli service restart";
    assert!(mended.ends_with(restart), "by the program that runs it: {mended}");
    let loading = "OpenCode is still loading the plugins of /s/w/10; try again in a moment.";
    let of = found(json!([{"directory": "/s/w/10"}]), &[]).0;
    assert_eq!(of, [(second, loading.to_owned())], "not the one whose path its own begins with");
}
