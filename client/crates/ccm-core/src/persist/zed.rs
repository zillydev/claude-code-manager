//! Opening a project folder, or a remote one by `ssh://` URL, in a new Zed window (`zed -n <target>`), behind `Opener`
//! so tests and headless runs record the effect instead of launching Zed.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, mpsc};

use crate::process::{ChildGroup, Spawned};
use crate::timing;
use crate::util::lock;

/// Opens a folder in Zed.
pub trait Opener: Send + Sync {
    /// Opens `target`, an existing directory or an `ssh://` URL, in a new Zed window; the error says why it did not.
    fn open_zed(&self, target: &str) -> Result<(), String>;
}

/// Answers `Command::OpenInZed`: a local folder that is gone is refused before `opener` is asked. An `ssh://` target
/// names a path on another machine, so only Zed's remote connection can check it.
pub fn open_in_zed(opener: &dyn Opener, dir: &str) -> Result<(), String> {
    if !dir.starts_with("ssh://") && !Path::new(dir).is_dir() {
        return Err(format!("{dir} no longer exists"));
    }
    opener.open_zed(dir)
}

/// The Zed CLI: the app bundle's under `system_root` (`/` outside tests), then under `home`, then `zed` in each
/// non-empty `path_var` entry (an empty entry is not the working directory). The bundle comes first because a Dock
/// launch's PATH has no Homebrew `zed`.
pub fn zed_cli(system_root: &Path, home: Option<&Path>, path_var: Option<&str>, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let bundle = |root: &Path| root.join("Applications/Zed.app/Contents/MacOS/cli");
    let mut candidates = vec![bundle(system_root)];
    candidates.extend(home.map(bundle));
    candidates.extend(path_var.into_iter().flat_map(|p| p.split(':')).filter(|d| !d.is_empty()).map(|d| Path::new(d).join("zed")));
    candidates.into_iter().find(|p| exists(p))
}

/// Runs the real Zed CLI, found by `zed_cli`, as a `ChildGroup` child.
#[derive(Clone, Debug)]
pub struct ZedOpener {
    system_root: PathBuf,
    home: Option<PathBuf>,
    login_path: Option<String>,
}

impl ZedOpener {
    /// `login_path` is the login shell's PATH, which a Dock launch's own environment lacks.
    pub fn new(home: Option<PathBuf>, login_path: Option<String>) -> ZedOpener {
        ZedOpener::with_system_root("/", home, login_path)
    }

    /// Looks for `/Applications/Zed.app` under `system_root` instead of `/`, so a test never finds the real Zed.
    pub fn with_system_root(system_root: impl Into<PathBuf>, home: Option<PathBuf>, login_path: Option<String>) -> ZedOpener {
        ZedOpener { system_root: system_root.into(), home, login_path }
    }

    /// The CLI `open_zed` would run, if Zed is installed.
    pub fn cli(&self) -> Option<PathBuf> {
        zed_cli(&self.system_root, self.home.as_deref(), self.login_path.as_deref(), Path::is_file)
    }
}

impl Opener for ZedOpener {
    fn open_zed(&self, target: &str) -> Result<(), String> {
        let cli = self.cli().ok_or("Zed isn't installed: no Zed.app in /Applications or ~/Applications, and no zed on PATH")?;
        let mut command = Command::new(&cli);
        command.arg("-n").arg(target);
        let Spawned { group, stdin, stdout, stderr } =
            ChildGroup::spawn(command, |_| {}).map_err(|e| format!("couldn't run {}: {e}", cli.display()))?;
        drop(stdin);
        let drained = drain(stdout, stderr).map_err(|e| format!("couldn't read {}: {e}", cli.display()))?;
        let Some(status) = group.wait_timeout(timing::ZED_OPEN_DEADLINE) else {
            group.terminate();
            return Err(format!("Zed didn't answer within {} s", timing::ZED_OPEN_DEADLINE.as_secs()));
        };
        if status.success() {
            return Ok(());
        }
        // The group is killed once the CLI exits, so stderr closes; a descendant that left the group could hold it.
        let text = drained.recv_timeout(timing::KILL_REAP).unwrap_or_default();
        Err(format!("Zed couldn't open {target}: {}", text.trim()))
    }
}

/// Reads stdout to nowhere and stderr into the returned channel, each on its own thread, so neither pipe fills.
fn drain(mut stdout: impl Read + Send + 'static, mut stderr: impl Read + Send + 'static) -> io::Result<mpsc::Receiver<String>> {
    std::thread::Builder::new().name("ccm-zed-stdout".to_owned()).spawn(move || io::copy(&mut stdout, &mut io::sink()))?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().name("ccm-zed-stderr".to_owned()).spawn(move || {
        let mut text = String::new();
        stderr.read_to_string(&mut text).ok();
        tx.send(text).ok();
    })?;
    Ok(rx)
}

/// Records each open as `("zed", target)` and opens nothing: tests and headless runs use it.
#[derive(Debug, Default)]
pub struct RecordingOpener {
    effects: Mutex<Vec<(String, String)>>,
}

impl RecordingOpener {
    /// An opener with nothing recorded.
    pub fn new() -> RecordingOpener {
        RecordingOpener::default()
    }

    /// Every effect recorded so far, oldest first.
    pub fn effects(&self) -> Vec<(String, String)> {
        lock(&self.effects).clone()
    }
}

impl Opener for RecordingOpener {
    fn open_zed(&self, target: &str) -> Result<(), String> {
        lock(&self.effects).push(("zed".to_owned(), target.to_owned()));
        Ok(())
    }
}
