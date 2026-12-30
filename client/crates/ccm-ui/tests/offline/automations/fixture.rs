//! Automations on the registry's Mac, their files laid out as `ccm` and its scheduler write them: the workspaces in
//! `registry.json`, the records in `automations.json`, a history, the logs and the sessions beside them. The clock reads
//! 09:12, twelve minutes after the daily slots.

use std::path::{Path, PathBuf};

use ccm_core::persist::ConfigDir;
use ccm_core::testkit::applied_automation;
use serde_json::{Map, Value, json};

use crate::registry::{ROOT, pid, registry_seed, session_id, space_dir, write, write_session};
use crate::support::{Seed, TestApp, settle};
use crate::test_app::fixtures::{NOW_MS, iso};

pub const MIN: i64 = 60_000;
pub const HOUR: i64 = 60 * MIN;
pub const DAY: i64 = 24 * HOUR;
pub const NOW: i64 = NOW_MS + 9 * HOUR + 12 * MIN;
const NINE: i64 = NOW_MS + 9 * HOUR;

/// Where the sessions written here start among `registry::session_id`'s.
const FIRST_SESSION: usize = 100;

/// One run of a job's history or its active one.
#[derive(Clone)]
pub struct Run {
    pub number: u64,
    /// Its slot, or when it was started by hand.
    pub at: i64,
    pub secs: i64,
    /// `quiet`, `attention`, `failed`, `missed`, `skipped`; an active run's phase.
    pub is: &'static str,
    pub says: Option<&'static str>,
    pub reason: Option<&'static str>,
    pub sessions: Vec<&'static str>,
    /// The attempts that failed before this one, each a minute apart.
    pub retried: u32,
}

pub fn ran(number: u64, at: i64, is: &'static str, says: &'static str) -> Run {
    Run { number, at, secs: 2, is, says: Some(says), reason: None, sessions: Vec::new(), retried: 0 }
}

impl Run {
    pub fn by(mut self, sessions: &[&'static str]) -> Run {
        self.sessions = sessions.to_vec();
        self
    }
    pub fn took(mut self, secs: i64) -> Run {
        self.secs = secs;
        self
    }
    pub fn because(mut self, reason: &'static str) -> Run {
        self.reason = Some(reason);
        self
    }
    pub fn after(mut self, failed: u32) -> Run {
        self.retried = failed;
        self
    }
}

/// An automation: its workspace, how it is set up and what it ran.
#[derive(Clone)]
pub struct Job {
    pub key: u8,
    pub name: &'static str,
    /// The registry repo it is linked to, by its id.
    pub repo: Option<u8>,
    pub toml: &'static str,
    pub applied: bool,
    pub enabled: bool,
    pub ever: bool,
    pub history: Vec<Run>,
    pub active: Option<Run>,
    /// The runs of the history nobody opened.
    pub unresolved: Vec<u64>,
    pub record: Value,
    pub edited: bool,
}

const DAILY: &str = "command = [\"python3\", \"run.py\"]\n[[schedule]]\ncron = \"0 9 * * *\"\ntimezone = \"UTC\"\n";

pub fn job(key: u8, name: &'static str) -> Job {
    Job {
        key,
        name,
        repo: None,
        toml: DAILY,
        applied: true,
        enabled: true,
        ever: true,
        history: Vec::new(),
        active: None,
        unresolved: Vec::new(),
        record: json!({}),
        edited: false,
    }
}

/// The workspace of job `key`, which is its automation's id.
pub fn automation(key: u8) -> String {
    format!("019b3f2a-7c41-7000-b000-0000000000{key:02x}")
}

pub fn run_id(key: u8, number: u64) -> String {
    format!("019b3f2a-7c41-7000-8{key:03x}-{number:012x}")
}

/// The repos the pinned pictures link to.
const REPOS: [(u8, &str); 2] = [(1, "yabai"), (2, "sketchybar")];

fn repo(key: u8) -> String {
    format!("019b3f2a-7c41-7000-c000-0000000000{key:02x}")
}

pub fn folder(root: &Path, key: u8) -> PathBuf {
    space_dir(root, "personal").join("w").join(automation(key))
}

/// A session of an automation: its name here, the job whose folder it ran in, what it was asked and called, and how long
/// ago it moved.
pub type Chat = (&'static str, u8, &'static str, &'static str, i64);

pub const RESOLVE: &str = "resolve";
pub const CHATS: [Chat; 9] = [
    ("merged", 1, "Merge upstream v7.1.1", "Merge v7.1.1", 17 * DAY),
    ("edit", 1, "skip the merge when the tag is already in main", "Edit upstream sync script", DAY),
    ("setup", 1, "write run.py and set daily 09:00 schedule", "Initial setup for yabai fork sync", 18 * DAY),
    (RESOLVE, 1, "Merge upstream v7.1.2 and run the build", "Resolve v7.1.2 merge conflict in src/space_manager.c", 11 * MIN),
    ("retry", 2, "retry the fetch twice before failing", "Set up the sketchybar sync", 9 * DAY),
    ("stock", 3, "check the listing each morning", "Watch the AmiAmi listing", 21 * DAY),
    ("proxy", 3, "the page needs a Japanese address", "Fetch through the proxy", 12 * DAY),
    ("quiet", 3, "only tell me when it is back in stock", "Report restocks only", 6 * DAY),
    ("backup", 4, "back the laptop up twice a day", "Set up the restic backup", 30 * DAY),
];

/// Job 1's workspace after a while: a question asked long ago under five conversations at rest.
pub const MANY: [Chat; 8] = [
    ("merged", 1, "Merge upstream v7.1.1", "Merge v7.1.1", 17 * DAY),
    (RESOLVE, 1, "Merge upstream v7.1.2 and run the build", "Resolve v7.1.2 merge conflict in src/space_manager.c", 11 * MIN),
    ("edit", 1, "skip the merge when the tag is already in main", "Edit upstream sync script", DAY),
    ("notes", 1, "keep the release notes with the merge", "Keep release notes", 2 * DAY),
    ("lint", 1, "run the linter after a merge", "Lint after merging", 3 * DAY),
    ("tags", 1, "ignore release candidates", "Skip release candidates", 5 * DAY),
    ("setup", 1, "write run.py and set daily 09:00 schedule", "Initial setup for yabai fork sync", 18 * DAY),
    ("asks", 1, "which remote should it push to", "Choose the push remote", 19 * DAY),
];

fn slot(job: &Job, at: i64) -> Value {
    json!({"automation_id": automation(job.key), "generation": 1, "at_ms": at, "name": null})
}

fn links(run: &Run, attempt: u32, id: &impl Fn(&str) -> String) -> Vec<Value> {
    run.sessions.iter().map(|name| json!({"session": id(name), "attempt": attempt})).collect()
}

fn reports(run: &Run) -> Vec<Value> {
    let outcome = if matches!(run.is, "attention" | "failed") { run.is } else { "quiet" };
    run.says.iter().map(|says| json!({"summary": says, "key": null, "outcome": outcome})).collect()
}

/// The history's rows of `run`: each attempt started, and settled unless the run is `active`.
fn rows(job: &Job, run: &Run, active: bool, id: &impl Fn(&str) -> String) -> Vec<Value> {
    let row = |attempt: u32, transition: &str, at: i64, outcome: Value| {
        json!({"number": run.number, "run_id": run_id(job.key, run.number), "attempt": attempt, "transition": transition,
            "at_ms": at, "slot": slot(job, run.at), "outcome": outcome, "sessions": []})
    };
    if matches!(run.is, "missed" | "skipped") {
        return vec![row(1, "settled", run.at, json!(run.is))];
    }
    let mut all = Vec::new();
    for failed in 1..=run.retried {
        let at = run.at + i64::from(failed - 1) * MIN;
        all.push(row(failed, "started", at, Value::Null));
        let mut settled = row(failed, "settled", at + 5_000, json!("failed"));
        settled["reason"] = json!("exit 128");
        settled["reports"] = json!([]);
        all.push(settled);
    }
    let (last, at) = (run.retried + 1, run.at + i64::from(run.retried) * MIN);
    all.push(row(last, "started", at, Value::Null));
    if !active {
        let mut settled = row(last, "settled", at + run.secs * 1000, json!(run.is));
        settled["reports"] = json!(reports(run));
        settled["reason"] = json!(run.reason);
        settled["sessions"] = json!(links(run, last, id));
        all.push(settled);
    }
    all
}

fn record(job: &Job, id: &impl Fn(&str) -> String) -> Value {
    let applied = job.applied.then(|| applied_automation(job.toml).unwrap_or_else(|e| panic!("{}: {e}", job.name)));
    let unresolved: Vec<Value> = job
        .unresolved
        .iter()
        .map(|n| {
            let run = job.history.iter().find(|r| r.number == *n).unwrap_or_else(|| panic!("no run {n}"));
            json!({"run_id": run_id(job.key, *n), "at_ms": run.at, "report": {"summary": run.says, "key": null, "outcome": run.is}})
        })
        .collect();
    let active = job.active.as_ref().map(|run| {
        let attempt = run.retried + 1;
        // A failed attempt waiting to be tried again is the last one that ran.
        let attempt = if run.is == "retry_wait" { run.retried } else { attempt };
        let retry = (run.is == "retry_wait").then_some(NOW + 18 * MIN);
        json!({"run_id": run_id(job.key, run.number), "slot": slot(job, run.at), "config": applied, "attempt": attempt, "phase": run.is,
            "reports": reports(run), "sessions": links(run, attempt, id), "retry_at": retry, "cancel_intent": false,
            "replacement": null, "outcome": null, "started_at": run.at})
    });
    let mut record = json!({"enabled": job.enabled, "applied": applied, "generation": 1, "consumed": NOW,
        "last_success_at": NOW - DAY, "last_enabled_at": job.ever.then_some(NOW - 30 * DAY), "unresolved": unresolved,
        "last_resolved_key": null, "active": active});
    if let (Some(record), Some(more)) = (record.as_object_mut(), job.record.as_object()) {
        record.extend(more.clone());
    }
    record
}

/// The registry's Mac with `jobs` on it, and each of `chats` in its job's folder.
pub fn seed(jobs: Vec<Job>, chats: &'static [Chat]) -> Seed {
    let folders: Vec<u8> = jobs.iter().map(|j| j.key).collect();
    let lay_out = move |config: &ConfigDir, ids: &crate::support::Ids| {
        let root = Path::new(&ids[ROOT]);
        let id = |name: &str| ids[name].clone();
        let path = config.path().join("registry.json");
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for (key, name) in REPOS {
            let mut entry = doc["repos"][pid("cm")].clone();
            (entry["name"], entry["url"]) = (json!(name), json!(format!("git@example.org:me/{name}.git")));
            doc["repos"][repo(key)] = entry;
        }
        let mut records = Map::new();
        for job in &jobs {
            let linked = job.repo.map(repo);
            doc["workspaces"][automation(job.key)] = json!({"space": "personal", "kind": "spike", "path": folder(root, job.key),
                "name": job.name, "aliases": [], "created_at": iso(NOW - 40 * DAY), "archived_at": null, "linked_repo": linked, "repos": []});
            let toml = if job.edited { format!("{}# edited\n", job.toml) } else { job.toml.to_owned() };
            write(&folder(root, job.key).join("automation.toml"), &toml);
            records.insert(automation(job.key), record(job, &id));
            let active = job.active.iter().map(|run| (run, true));
            let runs = job.history.iter().map(|run| (run, false)).chain(active);
            let lines: Vec<Value> = runs
                .flat_map(|(run, active)| {
                    let mut rows = rows(job, run, active, &id);
                    if run.is == "retry_wait" {
                        rows.pop();
                    }
                    rows
                })
                .collect();
            let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
            write(&home(config, job.key).join("runs.jsonl"), &text);
        }
        write(&path, &doc.to_string());
        write(&config.path().join("automations/automations.json"), &json!({"version": 1, "automations": records}).to_string());
    };
    let readied = registry_seed().and_copy(move |root, ids| {
        for key in &folders {
            std::fs::create_dir_all(folder(root, *key)).unwrap();
        }
        for (at, (name, job, asked, title, ago)) in chats.iter().enumerate() {
            let at = FIRST_SESSION + at;
            write_session(root, at, &folder(root, *job), asked, title, ago - (NOW - NOW_MS));
            ids.insert((*name).to_owned(), session_id(at));
        }
    });
    readied.files(lay_out).clock(NOW)
}

/// Where the scheduler keeps job `key`'s history and logs.
pub fn home(config: &ConfigDir, key: u8) -> PathBuf {
    config.path().join("automations").join(automation(key))
}

pub fn log_path(config: &ConfigDir, key: u8, number: u64, attempt: u32) -> PathBuf {
    home(config, key).join("logs").join(format!("{}-try{attempt}.log", run_id(key, number)))
}

/// The pinned pictures' output.
const OUTPUT: [(&str, &str, &str); 7] = [
    ("09:00:01", "stdout", "git fetch upstream --tags"),
    ("09:00:02", "stdout", "new tag found: v7.1.2 (current base: v7.1.1)"),
    ("09:00:02", "stderr", "git merge upstream/v7.1.2 → 1 conflict (src/space_manager.c)"),
    ("09:00:03", "stdout", "spawning claude session to resolve conflict and run build…"),
    ("09:00:05", "stdout", "session eeeeeeee attached to run #18"),
    ("09:00:05", "stdout", "waiting for session eeeeeeee (ccm session wait)…"),
    ("09:01:48", "stderr", "session paused: waiting for user input (exit 2)"),
];

pub fn output() -> String {
    let day = iso(NOW)[..10].to_owned();
    OUTPUT.iter().map(|(time, stream, says)| format!("{day}T{time}.000Z {stream} {says}\n")).collect()
}

const WITH_POLICY: &str = "command = [\"python3\", \"run.py\"]\n[[schedule]]\ncron = \"0 9 * * *\"\ntimezone = \"UTC\"\n\
[policy]\nmax_lateness = \"6h\"\nretries = 2\n";
const TWICE: &str = "command = [\"./backup.sh\"]\n[[schedule]]\ncron = \"0 11,23 * * *\"\ntimezone = \"UTC\"\n[policy]\nretries = 3\n";
const WEEKLY: &str = "command = [\"python3\", \"season.py\"]\n[[schedule]]\ncron = \"0 10 * * SUN\"\ntimezone = \"UTC\"\n";

/// The upstream sync whose run waits for an answer: fourteen folded quiet runs, a finding and a missed slot behind it.
pub fn sync() -> Job {
    let day = |n: i64| NINE - n * DAY;
    let mut history = vec![
        ran(1, day(20), "missed", "").because("asleep"),
        ran(2, day(17), "attention", "Updated to v7.1.1 (merged)").took(190).by(&["merged"]),
    ];
    history[0].says = None;
    history.extend((3..=17).map(|n| ran(n, day(18 - n as i64), "quiet", "Already on v7.1.1 (no-op)")));
    let active = Run { says: Some("v7.1.2 merge conflict"), ..ran(18, NINE, "waiting", "") }.by(&[RESOLVE]);
    Job { repo: Some(1), toml: WITH_POLICY, history, active: Some(active), ..job(1, "Upstream sync") }
}

/// Run `n` of `sync`'s that waits.
pub const WAITING: u64 = 18;

pub fn jobs() -> Vec<Job> {
    let failed = ran(8, NINE - DAY, "failed", "git fetch failed").because("exit 128");
    let retrying = Run { says: Some("git fetch failed"), ..ran(9, NINE, "retry_wait", "") }.after(1);
    vec![
        sync(),
        Job {
            repo: Some(2),
            toml: WITH_POLICY,
            history: vec![failed],
            active: Some(retrying),
            unresolved: vec![8],
            ..job(2, "Upstream sync")
        },
        Job { history: vec![ran(31, NOW - 2 * HOUR, "quiet", "still sold out")], ..job(3, "AmiAmi Rem 1/7") },
        Job { toml: TWICE, history: vec![ran(12, NOW - 41 * MIN, "quiet", "2.1 GiB added").after(2)], ..job(4, "MacBook backup") },
        Job { toml: WEEKLY, enabled: false, history: vec![ran(5, NOW - 12 * DAY, "quiet", "nothing new")], ..job(5, "Seasonal anime") },
    ]
}

/// The pinned pictures' Mac, the waiting run's output written.
pub fn pinned() -> Seed {
    seed(jobs(), &CHATS).files(|config, _| write(&log_path(config, 1, WAITING, 1), &output()))
}

/// An automation with more runs than its overview lists at first, so an old one's page asks for that run by id.
pub fn long() -> Seed {
    let history = (1..=130).map(|n| ran(n, NINE - (131 - n as i64) * HOUR, "quiet", "Already on v7.1.1 (no-op)")).collect();
    seed(vec![Job { history, ..job(1, "Upstream sync") }], &[])
}

/// A run of `long`'s that its overview does not list.
pub const OLD: u64 = 5;

/// Opens `OLD`'s page while the history cannot be read; what the history held.
pub fn unread(app: &mut TestApp) -> String {
    overview(app, 1);
    let path = home(&app.config, 1).join("runs.jsonl");
    let held = std::fs::read_to_string(&path).unwrap();
    write(&path, "half a row\n");
    app.rt.update(|s, _| s.session_mut().open_run(&automation(1), &run_id(1, OLD)));
    app.pump_until("the failure", |rt| crate::support::elements(rt).has("run-failed"));
    app.settle();
    held
}

/// `pinned`, whose session `name` works until `end` is released once `work` prompts it.
pub fn working(name: &'static str) -> Seed {
    crate::workers::running(pinned(), name, "end")
}

pub fn work(app: &mut TestApp, name: &str) {
    app.poll_until("its session", |rt| rt.state.session().rows().iter().any(|r| r.automation.is_some()));
    crate::workers::prompt(app, name, ccm_domain::SessionState::Running);
}

/// `MANY` in job 1's workspace, whose `asks` can really ask.
pub fn many() -> Seed {
    crate::workers::asking(seed(jobs(), &MANY), "asks")
}

pub fn ask_long_ago(app: &mut TestApp) {
    app.poll_until("its session", |rt| rt.state.session().rows().iter().any(|r| r.automation.is_some()));
    crate::workers::prompt(app, "asks", ccm_domain::SessionState::AwaitingInput);
}

/// `pinned`, whose waiting run's session can really ask (`claude-wire/question`).
pub fn asking() -> Seed {
    crate::workers::asking(pinned(), RESOLVE)
}

/// Has the waiting run's session ask, as its script's prompt did.
pub fn ask(app: &mut TestApp) {
    app.poll_until("its session", |rt| rt.state.session().rows().iter().any(|r| r.automation.is_some()));
    crate::workers::prompt(app, RESOLVE, ccm_domain::SessionState::AwaitingInput);
}

/// `pinned`, whose run 18 is over while the session it started lives on and can ask.
pub fn surviving() -> Seed {
    let over = |mut job: Job| {
        job.history.push(ran(WAITING, NINE, "quiet", "Merged v7.1.2, the build goes on").took(40).by(&[RESOLVE]));
        Job { active: None, ..job }
    };
    let jobs = jobs().into_iter().map(|job| if job.key == 1 { over(job) } else { job }).collect();
    crate::workers::asking(seed(jobs, &CHATS), RESOLVE)
}

/// `app` once the automations are in, on their tab.
pub fn on_tab(app: &mut TestApp) {
    let home = app.root.display().to_string();
    app.rt.state.shared().set_home_for_test(&home);
    app.poll_until("the automations", |rt| !rt.state.session().automations().is_empty() && rt.state.session().has_registry());
    crate::support::cmd(&mut app.rt, '5');
    app.settle();
}

/// Clicks `key` once `list`, its scroller, is wheeled to show it whole.
pub fn click_in_list(app: &mut TestApp, list: &str, key: &str) {
    for _ in 0..20 {
        let [x, top, w, h] = crate::support::rect(&app.rt, list);
        let [_, y, _, tall] = crate::support::rect(&app.rt, key);
        let by = if y < top { top - y } else { (top + h - y - tall).min(0.0) };
        if by.abs() < 0.5 {
            return crate::support::click(&mut app.rt, key);
        }
        let (x, y) = (x + w / 2.0, top + h / 2.0);
        app.rt.pointer_move(x, y);
        app.rt.wheel(x, y, by);
        settle(&mut app.rt);
    }
    panic!("{key} never scrolled into {list}");
}

/// `on_tab` with job `key`'s overview open and its runs read.
pub fn overview(app: &mut TestApp, key: u8) {
    on_tab(app);
    click_in_list(app, "automation-list", &format!("automation:{}", automation(key)));
    app.pump_until("its runs", |rt| rt.state.session().data().runs_of(&automation(key)).is_some_and(|r| r.loaded));
    app.settle();
}

/// `overview`, then the page of run `number`, its output read when it has any.
pub fn run_page(app: &mut TestApp, key: u8, number: u64) {
    overview(app, key);
    click_in_list(app, "automation-overview", &format!("run:{}", run_id(key, number)));
    app.pump_until("its output", |rt| rt.state.session().shown_run().is_some() && rt.state.session().run_log().is_none_or(|log| log.read));
    app.settle();
}
