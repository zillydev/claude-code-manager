//! The CLIs a `TestApp` runs: `ccm-replay` playing a recorded trace from `ccm-core/tests/fixtures/`, chosen per session
//! (the `--resume`/`--session-id` it is started with), for a run with no session, or for any session, each hold released through its own FIFO and
//! every line it reads kept in `stdin-<who>.log` beside the scripts (`TestApp::wire`). A session no trace names starts
//! nothing (`exit 1`), as `/usr/bin/false` did.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::NEVER;
use super::fixtures::FIXTURES;

/// One recorded CLI run, with the holds and flags `ccm-replay` plays it under.
#[derive(Clone)]
pub struct Replay {
    trace: String,
    flags: Vec<String>,
    holds: Vec<String>,
    edits: Vec<(String, String)>,
}

impl Replay {
    /// `trace` under the fixture root, without `.jsonl` (`claude-wire/turn-reply`, `agy-wire/acp-session`), or an
    /// absolute path to a trace a test wrote.
    pub fn new(trace: &str) -> Replay {
        Replay { trace: trace.to_owned(), flags: Vec::new(), holds: Vec::new(), edits: Vec::new() }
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

    /// Whether it writes to the session file (`--append`).
    pub(super) fn appends(&self) -> bool {
        self.flags.iter().any(|f| f == "--append")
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
    /// Every Codex session (`codex app-server` is started without its thread's id).
    Codex,
}

/// The wrapper programs under `dir`: `claude` (the backend's `claude_binary`), `agy` and `codex` (Settings' binaries),
/// the per-session scripts they pick from, and a FIFO per hold. Returns each hold's FIFO by name. A `codex` no play
/// names exits at once, so no test ever reaches the installed one.
pub fn install(dir: &Path, plays: &BTreeMap<For, Replay>) -> BTreeMap<String, PathBuf> {
    let bin = replay_bin();
    let scripts = dir.join("plays");
    std::fs::create_dir_all(&scripts).unwrap_or_else(|e| panic!("{}: {e}", scripts.display()));
    let mut fifos = BTreeMap::new();
    for (who, play) in plays {
        let name = match who {
            For::Session(id) => id.clone(),
            For::AnyClaude => "any-claude".to_owned(),
            For::Hostless => "hostless".to_owned(),
            For::Agy => "agy".to_owned(),
            For::Codex => "codex".to_owned(),
        };
        let trace = if play.trace.starts_with('/') { play.trace.clone() } else { format!("{FIXTURES}/{}.jsonl", play.trace) };
        let trace = if play.edits.is_empty() { trace } else { edited(&trace, &play.edits, &dir.join(format!("trace-{name}.jsonl"))) };
        let mut args = vec![quote(&trace)];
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
        args.extend(["--log".to_owned(), quote(&dir.join(format!("stdin-{name}.log")).display().to_string())]);
        let run = format!("exec {} {} \"$@\"", quote(&bin.display().to_string()), args.join(" "));
        executable(&scripts.join(name), &format!("#!/bin/sh\n{run}\n"));
    }
    let plays_dir = quote(&scripts.display().to_string());
    let claude = format!(
        "#!/bin/sh\nprev=\nfor a in \"$@\"; do\n  case \"$prev\" in --resume|--session-id) id=$a ;; esac\n  prev=$a\ndone\nd={plays_dir}\n\
         [ -n \"${{id:-}}\" ] && [ -x \"$d/$id\" ] && exec \"$d/$id\" \"$@\"\n\
         [ -z \"${{id:-}}\" ] && [ -x \"$d/hostless\" ] && exec \"$d/hostless\" \"$@\"\n[ -x \"$d/any-claude\" ] && exec \"$d/any-claude\" \"$@\"\nexit 1\n"
    );
    executable(&dir.join("claude"), &claude);
    for cli in ["agy", "codex"] {
        executable(&dir.join(cli), &format!("#!/bin/sh\nd={plays_dir}\n[ -x \"$d/{cli}\" ] && exec \"$d/{cli}\" \"$@\"\nexit 1\n"));
    }
    fifos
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

/// `ccm-replay`, built once per test process by cargo itself, so it is never older than its source. `CARGO_BIN_EXE_*`
/// names only a test's own package's binaries, and the build is a no-op when it is current.
fn replay_bin() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let out = std::process::Command::new(cargo)
            .args(["build", "-p", "ccm-core", "--bin", "ccm-replay", "--locked", "--message-format=json-render-diagnostics"])
            .current_dir(&workspace)
            .output()
            .unwrap_or_else(|e| panic!("cargo build ccm-replay: {e}"));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "cargo build ccm-replay:\n{stderr}");
        let found = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find_map(|v| (v["target"]["name"] == "ccm-replay").then(|| v["executable"].as_str().map(PathBuf::from)).flatten());
        found.unwrap_or_else(|| panic!("cargo built no ccm-replay:\n{stderr}"))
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
