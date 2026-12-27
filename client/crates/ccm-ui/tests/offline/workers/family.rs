//! Families of spawned workers on a copy of the fixtures: each worker a session of its own named by its alias, each edge
//! in `spawn-parents.json` as the daemon records a `ccm session spawn`.

use ccm_core::persist::ParentsStore;
use ccm_domain::backend::meta::SessionMeta;

use crate::support::{Seed, inbox_meta};
use crate::test_app::fixtures::{NOW_MS, clone_session};

pub const MIN: i64 = 60_000;

/// The session the families hang under.
pub const ROOT: &str = "inbox/login";
/// Named by edges, held by no store.
pub const GONE: &str = "gone";

/// One spawned session: its name here and in the app, what spawned it, the folder under `work/` it ran in, its model, and
/// how long ago its last turn was.
#[derive(Clone)]
pub struct Worker {
    pub name: String,
    pub parent: String,
    pub project: &'static str,
    pub model: &'static str,
    pub ago_ms: i64,
}

pub fn worker(name: &str, parent: &str, ago_ms: i64) -> Worker {
    Worker { name: name.into(), parent: parent.into(), project: "web-app", model: "claude-opus-5-5", ago_ms }
}

pub fn uuid(name: &str) -> String {
    let n = name.bytes().fold(7u64, |h, b| h.wrapping_mul(1_099_511_628_211).wrapping_add(u64::from(b)));
    format!("{:08x}-0000-4000-8000-{:012x}", n >> 32, n & 0xffff_ffff_ffff)
}

/// `workers` beside the captured sessions and their marks.
pub fn family(workers: Vec<Worker>) -> Seed {
    let (sessions, edges) = (workers.clone(), workers.clone());
    Seed::new()
        .copy(move |root, ids| {
            for w in &sessions {
                let (id, cwd) = (uuid(&w.name), root.join("work").join(w.project));
                clone_session("inbox/tokens", root, &id, &cwd, NOW_MS - w.ago_ms);
                let file = crate::test_app::session_file(root, &id);
                let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
                let text = std::fs::read_to_string(&file).unwrap().replace("claude-haiku-5-5", w.model);
                std::fs::write(&file, text).unwrap();
                std::fs::File::options().write(true).open(&file).unwrap().set_modified(modified).unwrap();
                ids.insert(w.name.clone(), id);
            }
            ids.insert(GONE.into(), uuid(GONE));
        })
        .meta(inbox_meta)
        .meta(move |meta, ids| {
            for w in workers {
                meta.sessions.insert(ids[&w.name].clone(), SessionMeta { alias: Some(w.name), ..SessionMeta::default() });
            }
        })
        .files(move |config, ids| {
            let pairs = edges.iter().map(|w| (ids[&w.name].as_str(), ids[&w.parent].as_str()));
            ParentsStore::new(config.spawn_parents_json()).record_many(pairs).unwrap();
        })
}

/// Two orchestrators under `ROOT`, one over two workers, and a worker of its own.
pub fn small() -> Vec<Worker> {
    vec![
        worker("Build phase", ROOT, 5 * MIN),
        worker("Docs phase", ROOT, 9 * MIN),
        worker("Rows", "Build phase", 6 * MIN),
        worker("Header", "Build phase", 7 * MIN),
        worker("Lint sweep", ROOT, 8 * MIN),
    ]
}

/// 86 workers: a build phase over 26, four more orchestrators over 55 between them.
pub fn eighty_six() -> Vec<Worker> {
    let mut all = vec![worker("Build phase", ROOT, 31 * MIN), worker("Sidebar rows", "Build phase", 2 * MIN)];
    all.push(worker("Header button", "Build phase", 3 * MIN));
    all.extend((1..=24).map(|n| worker(&format!("Build step {n}"), "Build phase", (40 + n) * MIN)));
    for phase in 1..=4 {
        let name = format!("Phase {phase}");
        all.push(worker(&name, ROOT, (100 + phase) * MIN));
        let steps = if phase == 4 { 13 } else { 14 };
        all.extend((1..=steps).map(|n| worker(&format!("Phase {phase} step {n}"), &name, (110 + 20 * phase + n) * MIN)));
    }
    assert_eq!(all.len(), 86);
    all
}
