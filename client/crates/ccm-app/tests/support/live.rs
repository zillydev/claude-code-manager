//! The live walks' streaming spawn: a `--realtime` run of the binary whose stdout is read line by line, so the harness acts at each
//! `rune-mark NAME T` as the script passes it, and whose stderr is too, so a live run notes each process group and session a
//! `ccm-live:` line names for `live-tests.sh` as the line arrives, a walk that fails included; and the checks every live
//! walk ends with: `on_quit` ran once and nothing the run started outlived it. Waiting is reading lines, a child's exit or `ccm_core::timing`; nothing sleeps.
//! Live scripts wait on keys, never on time, so no mark is held to the script's clock.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ccm_core::process::{phys_footprint, wait_group_gone};
pub use ccm_core::real::live_log::{
    FORKED as LIVE_FORKED, GROUP as LIVE_GROUP, REKEYED as LIVE_REKEYED, SESSION as LIVE_SESSION, SHUT_DOWN as LIVE_SHUT_DOWN,
};
use ccm_core::timing::{HOST_END, poll_until};
use ccm_domain::Provider;
use ccm_domain::backend::composer::ComposerDoc;
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::status::StatusDoc;
use ccm_domain::backend::transcript::{Block, Transcript, Turn, TurnKind};
use ccm_domain::rows::row_keys;
use serde_json::json;

use super::live_sandbox::{self, Sandbox};
use super::opencode_kit::model::{Say, script as scripted};
use super::{APP_TESTS_ENV, BIN, Elements, bare, claim, gpu_slot, mark, parse_tree, script};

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
/// The provider whose tab a new session is put on.
pub const TAB: &str = "@TAB@";
/// The prompt whose command needs the user's word.
pub const ASK: &str = "@ASK@";
/// What the walk leaves in the box for the run after it.
pub const DRAFT: &str = "@DRAFT@";
const TOKENS: [&str; 8] = [RUN, CWD, SESSION, FIRST, LAST, TAB, ASK, DRAFT];
/// The status file a run publishes with `integrations.publishStatus` on: a dev build's, which a test run is.
pub const STATUS: &str = "session-status.dev.json";
pub const COMPOSER: &str = "composer.json";
/// The folder name of a live run's settings under `RUNE_DIRS_ROOT`: ccm-app's `live::LIVE_ID`.
const LIVE_ID: &str = "claude-code-manager.live";

/// What the harness does when the script passes a mark.
#[derive(Clone, Copy, Debug)]
pub enum Action {
    /// The running binary's `phys_footprint`, as Activity Monitor's Memory column shows it.
    Footprint,
    /// A file in the run's settings folder, read while the run goes on: the status file is gone once it quits.
    Read(&'static str),
}

/// The backend a run drives: the real one on a test's sandbox (the live walks), or on store fixtures laid out in the
/// run's folder with `ccm-replay` for its CLIs (the dry runs and the footprint walk).
#[derive(Clone, Copy)]
pub enum Backend<'a> {
    Live(&'a Sandbox),
    Fixtures(super::Seed<'a>),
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
    /// `(file, text)` laid in the run's settings folder before it starts: `config.json`, or what an earlier run left
    /// (`Read`), as the app finds its folder again when it restarts.
    pub config: &'a [(&'a str, String)],
    /// Keys whose marks print without waiting for them: a replayed turn can end within one frame, so no frame
    /// draws it running (`activity-line`).
    pub unwaited: &'a [&'a str],
}

pub struct LiveRun {
    pub name: String,
    /// Every mark the script passed, in order, with the wall seconds it printed at from the script's mark at t 0.
    pub marks: Vec<(String, f64)>,
    /// `(mark, bytes)` for each `Footprint` action.
    pub footprints: Vec<(String, u64)>,
    /// `(file, text)` for each `Read` action.
    pub reads: Vec<(String, String)>,
    pub stderr: Vec<String>,
    pub tree: Elements,
}

/// `spawn_live_after` for a job that follows no other.
pub fn spawn_live(job: &LiveJob) -> LiveRun {
    spawn_live_after(job, &[])
}

/// Runs `job` dark in its own claimed folder and Rune root, holding a GPU slot, and fails naming it when the process or an
/// action fails. `after` names the jobs whose end it waited for, whose queueing (`live-queue.sh`) held it up too.
pub fn spawn_live_after(job: &LiveJob, after: &[&str]) -> LiveRun {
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
    typed_in_time(job.name, &text);
    let text = if job.unwaited.is_empty() { text } else { unwait(&text, job.unwaited) };
    std::fs::write(&walk, text).unwrap_or_else(|e| panic!("{}: {e}", walk.display()));
    std::fs::create_dir_all(&root).unwrap_or_else(|e| panic!("{}: {e}", root.display()));
    let mut command = bare();
    let config = match job.backend {
        Backend::Live(sandbox) => {
            // The sandbox's sign-in: a per-test config dir cannot reach the Keychain.
            if let Some(token) = std::env::var_os(live_sandbox::TOKEN_ENV) {
                command.env(live_sandbox::TOKEN_ENV, token);
            }
            command
                .arg("--live")
                .env("PATH", sandbox.path())
                .env("HOME", sandbox.home())
                .env("CLAUDE_CONFIG_DIR", &sandbox.claude)
                .env("CCM_AGY_HOME", &sandbox.agy_home)
                .env("CODEX_HOME", sandbox.codex_root())
                .env("CCM_OPENCODE_HOME", sandbox.opencode_home())
                .env_remove("CCM_AGY_ROOT");
            rune::dirs::AppDirs::rooted(&root, LIVE_ID).config().to_path_buf()
        }
        Backend::Fixtures(seed) => {
            let home = dir.join("home");
            std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{}: {e}", home.display()));
            super::lay(&seed, &dir, &mut command);
            command.env("HOME", &home);
            dir.join("config")
        }
    };
    for (file, text) in job.config {
        std::fs::create_dir_all(&config).unwrap_or_else(|e| panic!("{}: {e}", config.display()));
        std::fs::write(config.join(file), text).unwrap_or_else(|e| panic!("{}: {file}: {e}", config.display()));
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
    let after = if after.is_empty() { "-".to_owned() } else { after.join(",") };
    slot_line(job.name, "asks", &format!(" {after}"));
    let _slot = gpu_slot::take();
    slot_line(job.name, "holds", "");
    let started = Instant::now();
    mark(&mut command);
    let mut child = command.spawn().unwrap_or_else(|e| panic!("{}: {BIN}: {e}", job.name));
    let pid = i32::try_from(child.id()).unwrap_or_else(|e| panic!("{}: pid {}: {e}", job.name, child.id()));
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else { panic!("{}: no stdout or stderr", job.name) };
    let (mut marks, mut footprints, mut reads, mut failed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let noted = match job.backend {
        Backend::Live(_) => Some(live_sandbox::run_dir()),
        Backend::Fixtures(_) => None,
    };
    let stderr = std::thread::scope(|scope| {
        let errors = scope.spawn(move || read_stderr(stderr, noted.as_deref()));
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
                    Action::Read(file) => match std::fs::read_to_string(config.join(file)) {
                        Ok(text) => reads.push(((*file).to_owned(), text)),
                        Err(e) => failed.push(format!("no {file} at {mark}: {e}")),
                    },
                }
            }
            let at = wall - origin.unwrap_or(0.0);
            // As it passes, so a run ended mid-walk (live-tests.sh's deadline) still shows how far it got.
            println!("{}: {mark} {at:.1}s", job.name);
            marks.push((mark.to_owned(), at));
        }
        errors.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
    });
    let status = child.wait().unwrap_or_else(|e| panic!("{}: {e}", job.name));
    slot_line(job.name, "frees", "");
    let said = stderr.join("\n");
    assert!(status.success(), "{} failed ({status}) after marks {marks:?}:\n{said}", job.name);
    assert!(failed.is_empty(), "{} (marks {marks:?}): {failed:?}\n{said}", job.name);
    let raw = std::fs::read_to_string(&tree).unwrap_or_else(|e| panic!("{}: {e}", tree.display()));
    LiveRun { name: job.name.to_owned(), marks, footprints, reads, stderr, tree: parse_tree(&raw) }
}

/// What `live-queue.sh` reads: when, in epoch seconds, job `name` asked for its GPU slot, got it and was done with it.
fn slot_line(name: &str, does: &str, after: &str) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
    println!("ccm-gpu-slot: {name} {does} {now:.3}{after}");
}

/// `stderr`'s lines, read to its end; with `run` (`$CCM_LIVE_RUN`), each line's process group and sessions (`named`) are
/// noted there as it arrives.
pub fn read_stderr(stderr: impl Read, run: Option<&Path>) -> Vec<String> {
    let mut lines = Vec::new();
    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
        if let Some(run) = run {
            let (group, sessions) = named(&line);
            live_sandbox::record_in(run, "groups", &group.iter().map(i32::to_string).collect::<Vec<_>>());
            live_sandbox::record_in(run, "sessions", &sessions.into_iter().map(str::to_owned).collect::<Vec<_>>());
        }
        lines.push(line);
    }
    lines
}

/// The process group and the session ids a `ccm-live:` line names: `session <id>`, `rekeyed <from> <to>`, `forked <id>`
/// and `group <pgid> <id>`.
fn named(line: &str) -> (Option<i32>, Vec<&str>) {
    let words = |prefix: &str| line.strip_prefix(prefix)?.strip_prefix(' ').map(|rest| rest.split_whitespace().collect::<Vec<_>>());
    if let Some(words) = words(LIVE_GROUP) {
        return (words.first().and_then(|pgid| pgid.parse().ok()), words.into_iter().skip(1).collect());
    }
    let ids = [LIVE_SESSION, LIVE_REKEYED, LIVE_FORKED].into_iter().find_map(words);
    (None, ids.unwrap_or_default())
}

/// Fails when a `type` event of `script` (its tokens replaced) still types at the next event's time: an Enter there would
/// send the text cut short and leave the rest in the box.
fn typed_in_time(name: &str, script: &str) {
    let events: Vec<serde_json::Value> = serde_json::from_str(script).unwrap_or_else(|e| panic!("{name}: script: {e}"));
    for (typed, next) in events.iter().zip(events.iter().skip(1)).filter(|(e, _)| e["type"] == "type") {
        let (at, every, next_at) = (typed["t"].as_f64(), typed["every"].as_f64().unwrap_or(0.0), next["t"].as_f64());
        let chars = typed["text"].as_str().map_or(0, |t| t.chars().count()) as f64;
        if let (Some(at), Some(next_at)) = (at, next_at) {
            let done = at + chars * every;
            assert!(
                done < next_at,
                "{name}: typing from t {at} ends at t {done:.3}, past the next event at t {next_at}: start that event later"
            );
        }
    }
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

    /// The session this run made, under the id its CLI settled on: an Agy or Codex session is renamed by its first send.
    pub fn session(&self) -> Option<String> {
        self.rekeys().pop().map(|(_, to)| to).or_else(|| self.created())
    }

    /// The id the run's new session was made under.
    pub fn created(&self) -> Option<String> {
        self.said(LIVE_SESSION).into_iter().find_map(|w| w.first().map(|id| (*id).to_owned()))
    }

    /// Every rekey, `(from, to)`, in order.
    pub fn rekeys(&self) -> Vec<(String, String)> {
        self.said(LIVE_REKEYED).into_iter().filter_map(|w| Some(((*w.first()?).to_owned(), (*w.get(1)?).to_owned()))).collect()
    }

    /// What a `Read` action read of `file`.
    pub fn read(&self, file: &str) -> &str {
        let read = self.reads.iter().find(|(f, _)| f == file).map(|(_, text)| text.as_str());
        read.unwrap_or_else(|| panic!("{}: no Read of {file}: {:?}", self.name, self.reads))
    }

    /// The sessions this run's forks made.
    pub fn forked(&self) -> Vec<String> {
        self.said(LIVE_FORKED).into_iter().filter_map(|w| w.first().map(|id| (*id).to_owned())).collect()
    }

    /// Every session id a `ccm-live:` line names.
    fn sessions_named(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.stderr.iter().flat_map(|l| named(l).1).map(str::to_owned).collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// The process groups the run's CLIs led.
    fn groups(&self) -> Vec<i32> {
        self.stderr.iter().filter_map(|l| named(l).0).collect()
    }
}

/// A run's token, which its prompts and the global find carry: a dry run's `run_token(0)` is as long as a live run's, so
/// a script's typing takes as long in both (`typed_in_time`).
pub fn run_token(seed: u32) -> String {
    format!("live{seed:08x}")
}

/// The asking walk's `config.json`: Auto-approve off, and Codex in its sandbox, so a write outside the session's folder asks,
/// and the status file published.
pub fn asking_settings() -> (&'static str, String) {
    let mut settings = Config::default();
    settings.sessions.codex.auto_approve = false;
    settings.sessions.codex.sandbox = true;
    settings.sessions.opencode.auto_approve = false;
    settings.integrations.publish_status = true;
    ("config.json", serde_json::to_string(&settings).unwrap_or_else(|e| panic!("settings: {e}")))
}

/// The file the asking walk's command makes, from the session's folder. Codex asks for one outside it, and OpenCode for any,
/// where one outside would ask twice.
pub fn asked_file(provider: Provider, run: &str) -> String {
    let outside = if provider == Provider::OpenCode { "" } else { "../" };
    format!("{outside}asked-{run}.txt")
}

/// The asking walk's prompt.
pub fn ask(provider: Provider, run: &str) -> String {
    let (command, ok) = (format!("touch {}", asked_file(provider, run)), format!("ok {run}"));
    let call = Say::call("shell", json!({ "command": command, "description": "As told" }));
    let prompt = format!("Run the shell command `{command}` (it needs approval), then reply with exactly: {ok}");
    told(provider, prompt, &[&[call], &[Say::text(&ok)]])
}

/// The draft the asking walk leaves in the box, which its reopening run sends.
pub fn again(provider: Provider, run: &str) -> String {
    let again = format!("again {run}");
    // Slow enough that a frame draws the turn running.
    told(provider, format!("Reply with exactly: {again}"), &[&[Say::Slow { parts: 5, gap_ms: 100 }, Say::text(&again)]])
}

/// `prompt` for `provider`'s model. To OpenCode's, which is scripted, it says what to answer.
fn told(provider: Provider, prompt: String, answers: &[&[Say]]) -> String {
    if provider == Provider::OpenCode { format!("{prompt}{}", scripted(answers)) } else { prompt }
}

/// The one rekey a new Codex or OpenCode session's first send makes, from the id the run made it under to the one the CLI
/// knows it by, `(provisional, minted)`; everything that names the session follows it: the sidebar lists the minted id
/// alone, Details (opened by the walk) names it, and the published status and `composer.json`, holding `draft` under
/// it, never name the provisional id.
pub fn minted_once(run: &LiveRun, draft: &str) -> (String, String) {
    let name = &run.name;
    let made = run.created().unwrap_or_else(|| panic!("{name}: no ccm-live: session line:\n{}", run.stderr.join("\n")));
    let rekeys = run.rekeys();
    let [(from, minted)] = rekeys.as_slice() else { panic!("{name}: one rekey, not {rekeys:?}") };
    assert!(from == &made && minted != &made, "{name}: the rekey {from} -> {minted} moves the session made as {made}");
    let (row, gone) = (format!("session:{minted}"), format!("session:{made}"));
    assert!(run.tree.has(&row) && !run.tree.has(&gone), "{name}: the sidebar lists {minted} alone: {:?}", run.tree.session_rows());
    assert_eq!(run.tree.text("details-session"), Some(minted.as_str()), "{name}: the selection follows the rekey");
    let status: StatusDoc = serde_json::from_str(run.read(STATUS)).unwrap_or_else(|e| panic!("{name}: {STATUS}: {e}"));
    let published: Vec<&String> = status.sessions.keys().collect();
    assert!(published.contains(&minted) && !published.contains(&&made), "{name}: {STATUS} names {minted} alone: {published:?}");
    let composer: ComposerDoc = serde_json::from_str(run.read(COMPOSER)).unwrap_or_else(|e| panic!("{name}: {COMPOSER}: {e}"));
    assert_eq!(composer.drafts.get(minted).map(|d| d.text.as_str()), Some(draft), "{name}: the draft is kept under {minted}");
    let stale: Vec<&String> = composer.drafts.keys().chain(composer.picks.keys()).filter(|k| k.contains(&made)).collect();
    assert!(stale.is_empty(), "{name}: {COMPOSER} still names {made}: {stale:?}");
    (made, minted.clone())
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

/// What each of global find's hit cards says (`role: snippet`), in tree order.
pub fn hit_cards(tree: &Elements) -> Vec<&str> {
    let cards = tree.0.iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("hit:")));
    cards.filter_map(|e| e.label.as_deref()).collect()
}
