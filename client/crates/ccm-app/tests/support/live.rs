//! L4's streaming spawn: a `--realtime` run of the binary whose stdout is read line by line, so the harness acts at each
//! `rune-mark NAME T` as the script passes it, and the checks every live walk ends with: `on_quit` ran once and nothing
//! the run started outlived it. Waiting is reading lines, a child's exit or `ccm_core::timing`; nothing sleeps.
//! Live scripts wait on keys, never on time, so no mark is held to the script's clock.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use ccm_core::process::{phys_footprint, wait_group_gone};
pub use ccm_core::real::live_log::{
    FORKED as LIVE_FORKED, GROUP as LIVE_GROUP, REKEYED as LIVE_REKEYED, SESSION as LIVE_SESSION, SHUT_DOWN as LIVE_SHUT_DOWN,
};
use ccm_core::timing::{HOST_END, poll_until};
use ccm_domain::backend::transcript::{Block, Transcript, Turn, TurnKind};
use ccm_domain::rows::row_keys;

use super::live_sandbox::{self, Sandbox};
use super::{APP_TESTS_ENV, BIN, Elements, bare, claim, gpu_slot, parse_tree, script};

/// Stands in a script for this run's token, which every prompt and the global find carry.
pub const RUN: &str = "@RUN@";
/// The folder a new session starts in.
pub const CWD: &str = "@CWD@";
/// The session a fork-and-find walk opens.
pub const SESSION: &str = "@SESSION@";
/// That session's first reply's row key, the fork's cut.
pub const FIRST: &str = "@FIRST@";
/// That session's last prompt or reply's row key, drawn once its transcript is in while the list sits at its bottom.
pub const LAST: &str = "@LAST@";
const TOKENS: [&str; 5] = [RUN, CWD, SESSION, FIRST, LAST];

/// What the harness does when the script passes a mark.
#[derive(Clone, Copy, Debug)]
pub enum Action {
    /// The running binary's `phys_footprint`, as Activity Monitor's Memory column shows it.
    Footprint,
}

/// The backend a run drives: the real one on a test's sandbox (L4), on store fixtures laid out in the run's folder with
/// `ccm-replay` for its CLIs (l3's dry runs), or a fake scenario (the footprint walk).
#[derive(Clone, Copy)]
pub enum Backend<'a> {
    Live(&'a Sandbox),
    Fixtures(super::Seed<'a>),
    Fake(&'a str),
}

/// One realtime run of `script` (from `tests/scripts/`, `tokens` replaced) read at its mark `at`, `actions` taken at
/// their marks, in a `size` window (`WxH`) or the opening one. `name` names the run's folder.
pub struct LiveJob<'a> {
    pub name: &'a str,
    pub script: &'a str,
    pub at: &'a str,
    pub backend: Backend<'a>,
    pub size: Option<&'a str>,
    pub tokens: &'a [(&'a str, String)],
    pub actions: &'a [(&'a str, Action)],
    /// Keys whose marks print without waiting for them: a replayed or fake turn can end within one frame, so no frame
    /// draws it running (`activity-line`).
    pub unwaited: &'a [&'a str],
}

pub struct LiveRun {
    pub name: String,
    /// Every mark the script passed, in order, with the wall seconds it printed at from the script's mark at t 0.
    pub marks: Vec<(String, f64)>,
    /// `(mark, bytes)` for each `Footprint` action.
    pub footprints: Vec<(String, u64)>,
    pub stderr: Vec<String>,
    pub tree: Elements,
}

/// Runs `job` dark in its own claimed folder and Rune root, holding a GPU slot, and fails naming the job
/// when the process fails or an action does.
pub fn spawn_live(job: &LiveJob) -> LiveRun {
    assert!(
        std::env::var(APP_TESTS_ENV).is_ok_and(|v| v == "1"),
        "run client/scripts/app-tests.sh: binary tests run only after its structure gates and tooling test"
    );
    let dir = claim(&format!("live-{}", job.name));
    let (walk, tree, root) = (dir.join(job.script), dir.join("tree.json"), dir.join("dirs"));
    let source = std::fs::read_to_string(script(job.script)).unwrap_or_else(|e| panic!("{}: {e}", job.script));
    let text = job.tokens.iter().fold(source, |text, (token, value)| text.replace(token, value));
    if let Some(left) = TOKENS.iter().find(|t| text.contains(**t)) {
        panic!("{}: {left} is left in {}; pass it in LiveJob::tokens", job.name, job.script);
    }
    let text = if job.unwaited.is_empty() { text } else { unwait(&text, job.unwaited) };
    std::fs::write(&walk, text).unwrap_or_else(|e| panic!("{}: {e}", walk.display()));
    std::fs::create_dir_all(&root).unwrap_or_else(|e| panic!("{}: {e}", root.display()));
    let mut command = bare();
    match job.backend {
        Backend::Live(sandbox) => {
            // The sandbox's sign-in: a per-test config dir cannot reach the Keychain.
            if let Some(token) = std::env::var_os(live_sandbox::TOKEN_ENV) {
                command.env(live_sandbox::TOKEN_ENV, token);
            }
            command
                .arg("--live")
                .env("CLAUDE_CONFIG_DIR", &sandbox.claude)
                .env("CCM_AGY_HOME", &sandbox.agy_home)
                .env_remove("CCM_AGY_ROOT");
        }
        Backend::Fixtures(seed) => {
            let home = dir.join("home");
            std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{}: {e}", home.display()));
            super::lay(&seed, &dir, &mut command);
            command.env("HOME", &home);
        }
        Backend::Fake(scenario) => {
            let home = dir.join("home");
            std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{}: {e}", home.display()));
            command.arg(format!("--fake-scenario={scenario}")).env("HOME", &home).env("CLAUDE_CONFIG_DIR", dir.join("claude"));
        }
    }
    command.args(["--realtime", "--theme", "dark", "--at"]).arg(format!("mark:{}", job.at));
    if let Some(size) = job.size {
        command.arg("--size").arg(size);
    }
    command
        .arg("--script")
        .arg(&walk)
        .arg("--tree")
        .arg(&tree)
        .env("RUNE_DIRS_ROOT", &root)
        // Rune's debug self-check then panics, naming the subtree, on paint a release build would have copied stale.
        .env("RUNE_PAINT_KEEP_STRICT", "1")
        .env("RUNE_PERF_WARN", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let _slot = gpu_slot::take();
    let started = Instant::now();
    let mut child = command.spawn().unwrap_or_else(|e| panic!("{}: {BIN}: {e}", job.name));
    let pid = i32::try_from(child.id()).unwrap_or_else(|e| panic!("{}: pid {}: {e}", job.name, child.id()));
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else { panic!("{}: no stdout or stderr", job.name) };
    let (mut marks, mut footprints, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    let stderr = std::thread::scope(|scope| {
        let errors = scope.spawn(move || BufReader::new(stderr).lines().map_while(Result::ok).collect::<Vec<String>>());
        let mut origin = None;
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let wall = started.elapsed().as_secs_f64();
            let Some((mark, t)) = mark_of(&line) else { continue };
            if marks.is_empty() && t < 1e-9 {
                origin = Some(wall);
            }
            for (_, action) in job.actions.iter().filter(|(at, _)| *at == mark) {
                match action {
                    Action::Footprint => match phys_footprint(pid) {
                        Some(bytes) => footprints.push((mark.to_owned(), bytes)),
                        None => failed.push(format!("no phys_footprint for pid {pid} at {mark}")),
                    },
                }
            }
            marks.push((mark.to_owned(), wall - origin.unwrap_or(0.0)));
        }
        errors.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
    });
    let status = child.wait().unwrap_or_else(|e| panic!("{}: {e}", job.name));
    let said = stderr.join("\n");
    assert!(status.success(), "{} failed ({status}) after marks {marks:?}:\n{said}", job.name);
    assert!(failed.is_empty(), "{} (marks {marks:?}): {failed:?}\n{said}", job.name);
    let raw = std::fs::read_to_string(&tree).unwrap_or_else(|e| panic!("{}: {e}", tree.display()));
    let run = LiveRun { name: job.name.to_owned(), marks, footprints, stderr, tree: parse_tree(&raw) };
    if let Backend::Live(_) = job.backend {
        run.record();
    }
    run
}

/// `script` with every mark keyed one of `keys` unkeyed, so it prints without waiting.
fn unwait(script: &str, keys: &[&str]) -> String {
    let mut events: Vec<serde_json::Value> = serde_json::from_str(script).unwrap_or_else(|e| panic!("script: {e}"));
    for event in events.iter_mut().filter(|e| e["type"] == "mark" && keys.iter().any(|k| e["key"] == *k)) {
        if let Some(fields) = event.as_object_mut() {
            fields.remove("key");
            fields.remove("wait_s");
        }
    }
    serde_json::to_string(&events).unwrap_or_else(|e| panic!("script: {e}"))
}

/// `rune-mark NAME T`'s name and script time.
fn mark_of(line: &str) -> Option<(&str, f64)> {
    let mut words = line.strip_prefix("rune-mark ")?.split_whitespace();
    Some((words.next()?, words.next()?.parse().ok()?))
}

impl LiveRun {
    /// The wall seconds mark `name` printed at.
    pub fn mark(&self, name: &str) -> Option<f64> {
        self.marks.iter().find(|(m, _)| m == name).map(|(_, at)| *at)
    }

    /// Fails unless the script passed every one of `names`.
    pub fn reached(&self, names: &[&str]) {
        let missed: Vec<&&str> = names.iter().filter(|n| self.mark(n).is_none()).collect();
        assert!(missed.is_empty(), "{} never passed {missed:?}: marks {:?}\n{}", self.name, self.marks, self.stderr.join("\n"));
    }

    /// The words after `prefix` on each stderr line it starts.
    fn said(&self, prefix: &str) -> Vec<Vec<&str>> {
        let prefix = format!("{prefix} ");
        self.stderr.iter().filter_map(|l| l.strip_prefix(&prefix)).map(|rest| rest.split_whitespace().collect()).collect()
    }

    /// The session this run made, under the id its CLI settled on: an Agy session is renamed by its first send.
    pub fn session(&self) -> Option<String> {
        let rekeyed = self.said(LIVE_REKEYED).into_iter().rev().find_map(|w| w.get(1).map(|to| (*to).to_owned()));
        rekeyed.or_else(|| self.said(LIVE_SESSION).into_iter().find_map(|w| w.get(1).map(|id| (*id).to_owned())))
    }

    /// The sessions this run's forks made.
    pub fn forked(&self) -> Vec<String> {
        self.said(LIVE_FORKED).into_iter().filter_map(|w| w.first().map(|id| (*id).to_owned())).collect()
    }

    /// Every session id a `ccm-live:` line names: `session <provider> <id>`, `rekeyed <from> <to>`, `forked <id>` and
    /// `group <pgid> <id>`.
    fn sessions_named(&self) -> Vec<String> {
        let ids = |prefix: &str, skip: usize| self.said(prefix).into_iter().flat_map(move |w| w.into_iter().skip(skip));
        let mut ids: Vec<String> = ids(LIVE_SESSION, 1)
            .chain(ids(LIVE_REKEYED, 0))
            .chain(ids(LIVE_FORKED, 0))
            .chain(ids(LIVE_GROUP, 1))
            .map(str::to_owned)
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// The process groups the run's CLIs led.
    fn groups(&self) -> Vec<i32> {
        self.said(LIVE_GROUP).into_iter().filter_map(|w| w.first()?.parse().ok()).collect()
    }

    /// Notes the run's groups and sessions where `live-tests.sh` checks, once every test is done, that none outlived it.
    fn record(&self) {
        live_sandbox::record("groups", &self.groups().iter().map(i32::to_string).collect::<Vec<_>>());
        live_sandbox::record("sessions", &self.sessions_named());
    }
}

/// Fails unless `on_quit` ran exactly once: the walk's `quit_request` went through while nothing ran.
pub fn shut_down_once(run: &LiveRun) {
    let n = run.stderr.iter().filter(|l| *l == LIVE_SHUT_DOWN).count();
    assert_eq!(
        n,
        1,
        "{}: {n} \"{LIVE_SHUT_DOWN}\": the walk quit while busy or never sent quit_request: headless ignores Tx::quit\n{}",
        run.name,
        run.stderr.join("\n")
    );
}

/// Fails when anything the run started outlived it: a CLI's process group, a process naming one of its sessions, or a
/// process whose working folder is under one of `scratch`.
pub fn no_orphans(run: &LiveRun, scratch: &[PathBuf]) {
    for pgid in run.groups() {
        assert!(wait_group_gone(pgid, HOST_END), "{}: process group {pgid} outlived the run", run.name);
    }
    for id in run.sessions_named() {
        let mut left = String::new();
        let gone = poll_until(HOST_END, || {
            left = stdout_of(Command::new("pgrep").args(["-lf", &id]));
            left.trim().is_empty()
        });
        assert!(gone, "{}: processes naming session {id} outlived the run:\n{left}", run.name);
    }
    let mut left = Vec::new();
    let gone = poll_until(HOST_END, || {
        left = working_in(scratch);
        left.is_empty()
    });
    assert!(gone, "{}: processes still work in {scratch:?}: {left:?}", run.name);
}

/// `(pid, folder)` of every process whose working folder is under one of `scratch`, as `lsof` lists them.
fn working_in(scratch: &[PathBuf]) -> Vec<(String, String)> {
    let listed = stdout_of(Command::new("lsof").args(["-a", "-d", "cwd", "-Fpn"]));
    let mut pid = "";
    let mut found = Vec::new();
    for line in listed.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p;
        } else if let Some(dir) = line.strip_prefix('n').filter(|d| scratch.iter().any(|s| Path::new(d).starts_with(s))) {
            found.push((pid.to_owned(), dir.to_owned()));
        }
    }
    found
}

/// A command's stdout; it exits 1 when it finds nothing, which is no failure here.
fn stdout_of(command: &mut Command) -> String {
    let out = command.stdin(Stdio::null()).stderr(Stdio::null()).output().unwrap_or_else(|e| panic!("{command:?}: {e}"));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Row key of `transcript`'s first reply that says something: a fork cut there holds the first prompt and its answer.
pub fn reply_row(transcript: &Transcript) -> String {
    row_of(transcript, |turn| says(turn) == Some(true)).unwrap_or_else(|| panic!("no reply in {transcript:#?}"))
}

/// Row key of `transcript`'s last prompt or reply that says something.
pub fn last_row(transcript: &Transcript) -> String {
    let keys = row_keys(&transcript.turns);
    let at = transcript.turns.iter().rposition(|turn| says(turn).is_some());
    at.and_then(|at| keys.get(at)).map(|key| format!("turn:{key}")).unwrap_or_else(|| panic!("no prompt in {transcript:#?}"))
}

fn row_of(transcript: &Transcript, pick: impl Fn(&Turn) -> bool) -> Option<String> {
    let keys = row_keys(&transcript.turns);
    transcript.turns.iter().position(pick).and_then(|at| keys.get(at)).map(|key| format!("turn:{key}"))
}

/// `Some(false)` for a prompt, `Some(true)` for a reply with text, which every appearance mode draws.
fn says(turn: &Turn) -> Option<bool> {
    match &turn.kind {
        TurnKind::User { text, .. } if !text.trim().is_empty() => Some(false),
        TurnKind::Assistant { blocks, .. } if blocks.iter().any(|b| matches!(b, Block::Text { text } if !text.trim().is_empty())) => {
            Some(true)
        }
        _ => None,
    }
}

/// The count `find-count` reads ("12 results", "50+ results"), 0 for anything else.
pub fn find_count(tree: &Elements) -> usize {
    let says = tree.text("find-count").unwrap_or_default();
    says.split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// How many session headers global find's results draw.
pub fn hit_sessions(tree: &Elements) -> usize {
    tree.0.iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("hit-session:"))).count()
}
