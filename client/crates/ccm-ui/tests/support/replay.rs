//! The CLIs a `TestApp` runs: `ccm-replay` playing a recorded trace from `ccm-core/tests/fixtures/`, chosen per session
//! (the `--resume`/`--session-id` it is started with), for a run with no session, or for any session, each hold released through its own FIFO and
//! every line it reads kept in `stdin-<who>.log` beside the scripts (`TestApp::wire`). A session no trace names starts
//! nothing (`exit 1`), as `/usr/bin/false` did. A play may hand the runs after its first to another (`Replay::then`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::NEVER;
use super::fixtures::FIXTURES;

#[path = "../../../ccm-core/tests/shared/replay_copy.rs"]
mod replay_copy;

/// One recorded CLI run, with the holds and flags `ccm-replay` plays it under.
#[derive(Clone)]
pub struct Replay {
    trace: String,
    flags: Vec<String>,
    holds: Vec<String>,
    edits: Vec<(String, String)>,
    /// Lines of a companion file appended to the session file before an output line, as the CLI writes it mid-turn.
    parts: Vec<(String, std::ops::Range<usize>, String)>,
    then: Option<Box<Replay>>,
}

impl Replay {
    /// `trace` under the fixture root, without `.jsonl` (`claude-wire/turn-reply`, `agy-wire/acp-session`), or an
    /// absolute path to a trace a test wrote.
    pub fn new(trace: &str) -> Replay {
        Replay { trace: trace.to_owned(), flags: Vec::new(), holds: Vec::new(), edits: Vec::new(), parts: Vec::new(), then: None }
    }

    /// Plays the trace with every `from` made `to`, a copy written beside the scripts: a field the CLI sends but no
    /// prompt makes it set (Codex's `isSecret`) on an otherwise recorded run.
    pub fn edit(mut self, from: &str, to: &str) -> Replay {
        self.edits.push((from.to_owned(), to.to_owned()));
        self
    }

    /// Waits before the output line containing `before` until the test lets hold `name` go (`TestApp::release`).
    pub fn hold(mut self, name: &str, before: &str) -> Replay {
        self.flags.extend(["--hold-before".to_owned(), before.to_owned(), "--release".to_owned(), format!("@{name}")]);
        self.holds.push(name.to_owned());
        self
    }

    /// Plays only the first run of its CLI; every later run plays `next`: Codex's model probe, then its host.
    pub fn then(mut self, next: Replay) -> Replay {
        self.then = Some(Box::new(next));
        self
    }

    /// Appends `lines` of `file` (under the fixture root) to the session file before the output line containing `before`.
    pub fn part(mut self, file: &str, lines: std::ops::Range<usize>, before: &str) -> Replay {
        self.parts.push((file.to_owned(), lines, before.to_owned()));
        self
    }

    /// Whether it writes to the session file (`--append`).
    pub(super) fn appends(&self) -> bool {
        !self.parts.is_empty() || self.flags.iter().any(|f| f == "--append") || self.then.as_ref().is_some_and(|t| t.appends())
    }

    /// `ccm-replay`'s other flags, as its usage names them (`--exit-code 1 --after result`).
    pub fn flags(mut self, flags: &[&str]) -> Replay {
        self.flags.extend(flags.iter().map(|f| (*f).to_owned()));
        self
    }
}

/// Which session a `Replay` plays for.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum For {
    /// A listed session, by its id.
    Session(String),
    /// Any Claude session no other trace names, a new one included.
    AnyClaude,
    /// A Claude run with no session (`--resume`/`--session-id`): a probe or a title's, ahead of `AnyClaude`.
    Hostless,
    /// Every agy session (agy is started without its session id).
    Agy,
    /// `agy usage --json`, ahead of `Agy` so `agy acp` and `agy usage` can replay separate traces.
    AgyUsage,
    /// Every Codex session (`codex app-server` is started without its thread's id).
    Codex,
}

/// The wrapper programs under `dir`: `claude` (the backend's `claude_binary`), `agy`, `codex` and `opencode` (Settings'
/// binaries), the per-session scripts they pick from, and a FIFO per hold. Returns each hold's FIFO by name. A `codex` no
/// play names exits at once, as `opencode` does until a test says what it does, so none ever reaches the installed one.
pub fn install(dir: &Path, plays: &BTreeMap<For, Replay>) -> BTreeMap<String, PathBuf> {
    let scripts = dir.join("plays");
    std::fs::create_dir_all(&scripts).unwrap_or_else(|e| panic!("{}: {e}", scripts.display()));
    let mut fifos = BTreeMap::new();
    for (who, play) in plays {
        let name = match who {
            For::Session(id) => id.clone(),
            For::AnyClaude => "any-claude".to_owned(),
            For::Hostless => "hostless".to_owned(),
            For::Agy => "agy".to_owned(),
            For::AgyUsage => "agy-usage".to_owned(),
            For::Codex => "codex".to_owned(),
        };
        let log = dir.join(format!("stdin-{name}.log"));
        let first = replay_args(play, dir, &name, &log, &mut fifos);
        let run = match &play.then {
            // Each run claims `<name>.run.<n>/` with `mkdir`, which only one run can win, and notes its replay's exit
            // status there; it ignores the host's SIGTERM, as a strict replay does, to outlive the replay.
            Some(next) => {
                let later = replay_args(next, dir, &format!("{name}-then"), &log, &mut fifos);
                let run = quote(&scripts.join(format!("{name}.run.")).display().to_string());
                format!(
                    "n=0\nwhile ! mkdir {run}\"$n\" 2>/dev/null; do n=$((n + 1)); done\ntrap '' TERM\n\
                     if [ \"$n\" = 0 ]; then {first} \"$@\"; else {later} \"$@\"; fi\necho $? > {run}\"$n/exit\""
                )
            }
            None => format!("exec {first} \"$@\""),
        };
        executable(&scripts.join(name), &format!("#!/bin/sh\n{run}\n"));
    }
    let plays_dir = quote(&scripts.display().to_string());
    let claude = format!(
        "#!/bin/sh\nprev=\nfor a in \"$@\"; do\n  case \"$prev\" in --resume|--session-id) id=$a ;; esac\n  prev=$a\ndone\nd={plays_dir}\n\
         [ -n \"${{id:-}}\" ] && [ -x \"$d/$id\" ] && exec \"$d/$id\" \"$@\"\n\
         [ -z \"${{id:-}}\" ] && [ -x \"$d/hostless\" ] && exec \"$d/hostless\" \"$@\"\n[ -x \"$d/any-claude\" ] && exec \"$d/any-claude\" \"$@\"\nexit 1\n"
    );
    executable(&dir.join("claude"), &claude);
    let agy = format!(
        "#!/bin/sh\nd={plays_dir}\n[ \"$1\" = usage ] && [ -x \"$d/agy-usage\" ] && exec \"$d/agy-usage\" \"$@\"\n\
         [ -x \"$d/agy\" ] && exec \"$d/agy\" \"$@\"\nexit 1\n"
    );
    executable(&dir.join("agy"), &agy);
    executable(&dir.join("codex"), &format!("#!/bin/sh\nd={plays_dir}\n[ -x \"$d/codex\" ] && exec \"$d/codex\" \"$@\"\nexit 1\n"));
    opencode(dir, "echo 'the test starts no service' >&2; exit 1");
    fifos
}

/// `opencode` under `dir` does `what`: all that ccm runs it for is to start its service.
pub fn opencode(dir: &Path, what: &str) {
    executable(&dir.join("opencode"), &format!("#!/bin/sh\n{what}\n"));
}

/// `ccm-replay` and its arguments for `play` (its trace, edited under `dir` as `trace-<name>.jsonl`), each hold's FIFO
/// made and kept in `fifos`, logging what it reads to `log`; shell-quoted.
fn replay_args(play: &Replay, dir: &Path, name: &str, log: &Path, fifos: &mut BTreeMap<String, PathBuf>) -> String {
    let trace = if play.trace.starts_with('/') { play.trace.clone() } else { format!("{FIXTURES}/{}.jsonl", play.trace) };
    let trace = if play.edits.is_empty() { trace } else { edited(&trace, &play.edits, &dir.join(format!("trace-{name}.jsonl"))) };
    let mut args = vec![quote(&replay_bin().display().to_string()), quote(&trace)];
    for flag in &play.flags {
        let hold = flag.strip_prefix('@').filter(|h| play.holds.iter().any(|n| n == h));
        let arg = match hold {
            Some(hold) => {
                let fifo = dir.join(format!("hold-{hold}"));
                mkfifo(&fifo);
                fifos.insert(hold.to_owned(), fifo.clone());
                fifo.display().to_string()
            }
            None => flag.clone(),
        };
        args.push(quote(&arg));
    }
    for (i, (file, lines, before)) in play.parts.iter().enumerate() {
        let whole = std::fs::read_to_string(format!("{FIXTURES}/{file}")).unwrap_or_else(|e| panic!("{file}: {e}"));
        let part: String = whole.lines().skip(lines.start).take(lines.len()).map(|l| format!("{l}\n")).collect();
        let to = dir.join(format!("part-{name}-{i}.jsonl"));
        std::fs::write(&to, part).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
        args.extend(["--append".to_owned(), quote(&to.display().to_string()), "--before".to_owned(), quote(before)]);
    }
    args.extend(["--log".to_owned(), quote(&log.display().to_string())]);
    args.join(" ")
}

/// `trace` with `edits` made, written to `to`; an edit that finds nothing fails the test.
fn edited(trace: &str, edits: &[(String, String)], to: &Path) -> String {
    let mut text = std::fs::read_to_string(trace).unwrap_or_else(|e| panic!("{trace}: {e}"));
    for (from, with) in edits {
        assert!(text.contains(from.as_str()), "{trace} has no `{from}` to edit");
        text = text.replace(from.as_str(), with);
    }
    std::fs::write(to, text).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    to.display().to_string()
}

/// The exit status run `n` (from 0) of the `then` play for `cli` (`codex`) ended with, once it exited, waiting up to
/// `NEVER`; `None` if it never did.
pub fn run_ended(cli_dir: &Path, cli: &str, n: usize) -> Option<i32> {
    let exit = cli_dir.join("plays").join(format!("{cli}.run.{n}")).join("exit");
    let mut status = None;
    ccm_core::timing::poll_until(NEVER, || {
        status = std::fs::read_to_string(&exit).ok().and_then(|s| s.trim().parse().ok());
        status.is_some()
    });
    status
}

/// Whether run `n` of the `then` play for `cli` started.
pub fn run_started(cli_dir: &Path, cli: &str, n: usize) -> bool {
    cli_dir.join("plays").join(format!("{cli}.run.{n}")).exists()
}

/// A replay waiting at a hold; dropping this writes the byte that releases it. A replay that left the hold another way
/// has closed the FIFO, and the write fails unread.
pub struct Release(std::fs::File);

impl Drop for Release {
    fn drop(&mut self) {
        use std::io::Write;
        drop(self.0.write_all(b"\n"));
    }
}

/// The hold at `fifo`, once the replay waits there. The writer opens without blocking (ENXIO until the replay opens its
/// end), so a replay that never gets there fails the test rather than hanging it.
pub fn at_hold(fifo: &Path) -> Release {
    use std::os::unix::fs::OpenOptionsExt;
    let mut writer = None;
    let open = || std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(fifo);
    let reached = ccm_core::timing::poll_until(NEVER, || {
        writer = open().ok();
        writer.is_some()
    });
    match writer {
        Some(writer) if reached => Release(writer),
        _ => panic!("the replay never reached its hold at {}", fifo.display()),
    }
}

/// `ccm-replay`'s copy (`replay_copy.rs`), built once per test process by cargo itself, so it is never older than its
/// source. `CARGO_BIN_EXE_*` names only a test's own package's binaries; `cargo build` would compile ccm-core again without
/// its test features, while this selection is what the workspace's tests build, a no-op when it is current.
fn replay_bin() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let out = std::process::Command::new(cargo)
            .args(["test", "-p", "ccm-core", "-p", "ccm-ui", "--test", "integration", "--no-run", "--locked"])
            .arg("--message-format=json-render-diagnostics")
            .current_dir(&workspace)
            .output()
            .unwrap_or_else(|e| panic!("building ccm-replay: {e}"));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "building ccm-replay:\n{stderr}");
        let found = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find_map(|v| (v["target"]["name"] == "ccm-replay").then(|| v["executable"].as_str().map(PathBuf::from)).flatten());
        let built = found.unwrap_or_else(|| panic!("cargo built no ccm-replay:\n{stderr}"));
        replay_copy::copy_of(&built, Path::new(env!("CARGO_TARGET_TMPDIR")))
    })
    .clone()
}

fn mkfifo(path: &Path) {
    let made = std::process::Command::new("mkfifo").arg(path).status().unwrap_or_else(|e| panic!("mkfifo: {e}"));
    assert!(made.success(), "mkfifo {}", path.display());
}

fn executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// `s` as one single-quoted shell word.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}
