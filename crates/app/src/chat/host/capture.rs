//! A chat host's lines in the recording format, so a problem met in the user's app can be replayed: one file per
//! host, `<config-dir>/captures/<sid>.jsonl`, and `<sid>.2.jsonl` and on for later hosts of the same session.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use serde::Serialize;

use crate::config::Config;

/// How big one capture and the whole folder may grow.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub per_file: u64,
    pub total: u64,
}

pub const LIMITS: Limits = Limits { per_file: 2 * 1024 * 1024, total: 50 * 1024 * 1024 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdin,
    Stdout,
    Stderr,
}

impl Stream {
    fn key(self) -> &'static str {
        match self {
            Stream::Stdin => "stdin",
            Stream::Stdout => "stdout",
            Stream::Stderr => "stderr",
        }
    }
}

/// One recorded line, keys in the recordings' order.
fn record(t: u128, stream: Stream, raw: &str) -> String {
    let raw = serde_json::to_string(raw).unwrap_or_default();
    format!("{{\"t\":{t},\"{}\":{raw}}}\n", stream.key())
}

#[derive(Serialize)]
struct Meta<'a> {
    claude: Option<&'a str>,
    scenario: &'static str,
    args: &'a [String],
    env: &'a BTreeMap<String, String>,
}

fn meta_line(claude: Option<&str>, args: &[String], env: &BTreeMap<String, String>) -> String {
    let meta = serde_json::to_string(&Meta { claude, scenario: "capture", args, env }).unwrap_or_default();
    format!("{{\"t\":0,\"meta\":{meta}}}\n")
}

/// The version a stdout line names: the `initialize` answer's, or `system/init`'s.
fn claude_version(raw: &str) -> Option<String> {
    if !raw.contains("claude_code_version") {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let found = [&v["claude_code_version"], &v["response"]["response"]["claude_code_version"]].into_iter().find_map(|x| x.as_str());
    found.map(str::to_string)
}

/// A file in the captures folder, as pruning sees it.
#[derive(Clone, Debug)]
pub struct Kept {
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: SystemTime,
    /// Locked by a host still writing it, in this app or another: never dropped, and counted at its cap.
    pub live: bool,
}

/// The files to drop, oldest first, so what is kept and one new capture at its cap fit in the total; `None` when
/// the live captures alone leave no room.
pub fn to_drop(files: &[Kept], limits: Limits) -> Option<Vec<PathBuf>> {
    let size = |k: &Kept| if k.live { k.bytes.max(limits.per_file) } else { k.bytes };
    let mut used = limits.per_file + files.iter().map(size).sum::<u64>();
    let mut oldest: Vec<&Kept> = files.iter().filter(|k| !k.live).collect();
    oldest.sort_by_key(|k| k.modified);
    let mut dropped = Vec::new();
    for k in oldest {
        if used <= limits.total {
            break;
        }
        used -= k.bytes;
        dropped.push(k.path.clone());
    }
    (used <= limits.total).then_some(dropped)
}

/// Takes `f`'s exclusive lock without waiting: an open capture holds it until its file closes, crash included.
fn try_lock(f: &File) -> bool {
    unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

fn kept(dir: &Path) -> Vec<Kept> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let live = !File::open(e.path()).is_ok_and(|f| try_lock(&f));
            Some(Kept { live, bytes: m.len(), modified: m.modified().ok()?, path: e.path() })
        })
        .collect()
}

/// Makes `dir` readable by this account only: the captures hold prompts, replies and file contents.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// A capture decided on before a host spawns: the folder is ready and has room. `Capture::open` makes its file
/// once the host has started.
pub struct Plan {
    dir: PathBuf,
    sid: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    limits: Limits,
    /// The setting as this app last read or saved it; off stops a running capture.
    switch: &'static AtomicBool,
}

impl Plan {
    /// A plan when `cfg` turns capturing on and the folder under `config_dir` has room, dropping the oldest
    /// unlocked files to make it.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cfg: &Config,
        config_dir: &Path,
        sid: &str,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        limits: Limits,
        switch: &'static AtomicBool,
    ) -> Option<Plan> {
        if !cfg.sessions.capture_chats || sid.is_empty() || !sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return None;
        }
        let dir = config_dir.join("captures");
        private_dir(&dir).ok()?;
        for path in to_drop(&kept(&dir), limits)? {
            let _ = std::fs::remove_file(path);
        }
        Some(Plan { dir, sid: sid.to_string(), args, env, limits, switch })
    }

    /// The capture a host taps; it holds what it hears until `open`.
    pub fn capture(self) -> Arc<Capture> {
        let state = State { file: None, path: None, bytes: 0, pending: Vec::new(), pending_bytes: 0, claude: None, overflow: false, settled: false, stopped: false };
        Arc::new(Capture { plan: self, started: Instant::now(), state: Mutex::new(state) })
    }
}

struct State {
    file: Option<File>,
    path: Option<PathBuf>,
    bytes: u64,
    /// Lines held until the file is open and the version known, so the meta line comes first.
    pending: Vec<String>,
    pending_bytes: u64,
    claude: Option<String>,
    /// More was held than one file takes: it is written without the version, and the capture ends there.
    overflow: bool,
    /// The meta line is written.
    settled: bool,
    /// Full, switched off or failed: nothing more is written, and the file is closed.
    stopped: bool,
}

impl State {
    fn stop(&mut self) {
        self.stopped = true;
        self.file = None;
        self.pending = Vec::new();
    }
}

/// One host's capture file.
pub struct Capture {
    plan: Plan,
    started: Instant,
    state: Mutex<State>,
}

impl Capture {
    /// Makes this host's file, private and locked, under the first free name for its session.
    pub fn open(&self) {
        let Ok(mut s) = self.state.lock() else { return };
        if s.stopped || s.file.is_some() {
            return;
        }
        let made = (1..).find_map(|n| {
            let sid = &self.plan.sid;
            let path = self.plan.dir.join(if n == 1 { format!("{sid}.jsonl") } else { format!("{sid}.{n}.jsonl") });
            match File::options().write(true).create_new(true).mode(0o600).open(&path) {
                Ok(f) => Some(Some((path, f))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(_) => Some(None),
            }
        });
        match made.flatten() {
            Some((path, file)) if try_lock(&file) => {
                s.file = Some(file);
                s.path = Some(path);
                self.settle(&mut s, false);
            }
            _ => s.stop(),
        }
    }

    #[cfg(test)]
    pub fn path(&self) -> Option<PathBuf> {
        self.state.lock().ok()?.path.clone()
    }

    pub fn line(&self, stream: Stream, raw: &str) {
        let Ok(mut s) = self.state.lock() else { return };
        if s.stopped {
            return;
        }
        if !self.plan.switch.load(Ordering::SeqCst) {
            s.stop();
            return;
        }
        // Stamped under the lock, so the file's times never run backwards between threads.
        let rec = record(self.started.elapsed().as_millis(), stream, raw);
        if s.settled {
            self.write(&mut s, &rec);
            return;
        }
        if s.claude.is_none() && stream == Stream::Stdout {
            s.claude = claude_version(raw);
        }
        if s.pending_bytes + rec.len() as u64 > self.plan.limits.per_file {
            s.overflow = true;
        } else {
            s.pending_bytes += rec.len() as u64;
            s.pending.push(rec);
        }
        self.settle(&mut s, false);
    }

    /// Writes the meta line and the held lines once the file is open and the version known (or will never be).
    fn settle(&self, s: &mut State, ending: bool) {
        if s.settled || s.stopped || s.file.is_none() || !(s.claude.is_some() || s.overflow || ending) {
            return;
        }
        s.settled = true;
        let meta = meta_line(s.claude.as_deref(), &self.plan.args, &self.plan.env);
        self.write(s, &meta);
        for rec in std::mem::take(&mut s.pending) {
            self.write(s, &rec);
        }
        if s.overflow {
            s.stop();
        }
    }

    fn write(&self, s: &mut State, rec: &str) {
        let len = rec.len() as u64;
        let fits = s.bytes + len <= self.plan.limits.per_file;
        let written = fits && s.file.as_mut().is_some_and(|f| f.write_all(rec.as_bytes()).is_ok());
        if written {
            s.bytes += len;
        } else {
            s.stop();
        }
    }
}

impl Drop for Capture {
    /// A host that ended before Claude said its version still leaves what it saw, under a meta without one.
    fn drop(&mut self) {
        if let Ok(mut s) = self.state.lock() {
            self.settle(&mut s, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const MB: u64 = 1024 * 1024;
    static ON: AtomicBool = AtomicBool::new(true);

    fn kept(name: &str, mb: u64, age: u64, live: bool) -> Kept {
        Kept { path: PathBuf::from(name), bytes: mb * MB, modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1000 - age), live }
    }

    #[test]
    fn nothing_is_dropped_while_a_new_capture_fits() {
        let files = [kept("a", 2, 3, false), kept("b", 2, 2, false)];
        assert_eq!(to_drop(&files, LIMITS), Some(vec![]));
        assert_eq!(to_drop(&[], LIMITS), Some(vec![]));
    }

    #[test]
    fn the_oldest_files_are_dropped_until_a_new_capture_fits() {
        // 50 MB used: 2 MB must go for the next capture's 2, and the oldest goes first.
        let mut files: Vec<Kept> = (0..25).map(|i| kept(&format!("f{i}"), 2, 100 - i, false)).collect();
        files.reverse();
        assert_eq!(to_drop(&files, LIMITS), Some(vec![PathBuf::from("f0")]));
        // Small old files go one by one until there is room.
        let files = [kept("big", 47, 1, false), kept("old1", 1, 9, false), kept("old2", 1, 8, false), kept("old3", 1, 7, false)];
        assert_eq!(to_drop(&files, LIMITS), Some(vec![PathBuf::from("old1"), PathBuf::from("old2")]));
    }

    #[test]
    fn a_live_capture_is_never_dropped_and_counts_at_its_cap() {
        // 24 live ones, each counted at 2 MB though nearly empty: 48 + 2 for the new one fills the total.
        let mut files: Vec<Kept> = (0..24).map(|i| Kept { bytes: 10, ..kept(&format!("live{i}"), 0, 200, true) }).collect();
        files.push(kept("done", 1, 1, false));
        assert_eq!(to_drop(&files, LIMITS), Some(vec![PathBuf::from("done")]));
        files.push(Kept { bytes: 10, ..kept("live24", 0, 0, true) });
        assert_eq!(to_drop(&files, LIMITS), None, "no room without dropping a live capture");
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cm-capture-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn on() -> Config {
        let mut c = Config::default();
        c.sessions.capture_chats = true;
        c
    }

    fn plan(config_dir: &Path, sid: &str, limits: Limits, switch: &'static AtomicBool) -> Option<Plan> {
        Plan::new(&on(), config_dir, sid, vec!["-p".into()], BTreeMap::new(), limits, switch)
    }

    /// An open capture of session `sid` in `config_dir`.
    fn opened(config_dir: &Path, sid: &str, limits: Limits) -> Arc<Capture> {
        let c = plan(config_dir, sid, limits, &ON).expect("room for it").capture();
        c.open();
        c
    }

    const INIT: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ccm-1","response":{"claude_code_version":"2.1.332"}}}"#;

    fn lines(path: &Path) -> Vec<serde_json::Value> {
        std::fs::read_to_string(path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_folder_and_its_files_are_this_accounts_alone() {
        let dir = scratch("modes");
        let c = opened(&dir, "s0", LIMITS);
        assert_eq!(mode(&dir.join("captures")), 0o700);
        assert_eq!(mode(&c.path().unwrap()), 0o600);
        drop(c);
        // A folder made open by anything else is closed again.
        std::fs::set_permissions(dir.join("captures"), std::fs::Permissions::from_mode(0o755)).unwrap();
        drop(opened(&dir, "s0", LIMITS));
        assert_eq!(mode(&dir.join("captures")), 0o700);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_file_is_made_until_the_host_has_started() {
        let dir = scratch("unopened");
        let c = plan(&dir, "s9", LIMITS, &ON).unwrap().capture();
        c.line(Stream::Stdout, INIT);
        drop(c);
        assert_eq!(std::fs::read_dir(dir.join("captures")).unwrap().count(), 0, "a host that failed to start leaves nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_capture_at_its_cap_stops_growing_and_keeps_its_beginning() {
        let dir = scratch("cap");
        let c = opened(&dir, "s1", Limits { per_file: 1024, total: MB });
        c.line(Stream::Stdin, "initialize");
        c.line(Stream::Stdout, INIT);
        for i in 0..100 {
            c.line(Stream::Stdout, &format!("line {i:03}"));
        }
        let path = c.path().unwrap();
        drop(c);
        let size = std::fs::metadata(&path).unwrap().len();
        assert!(size <= 1024 && size > 900, "{size} bytes");
        let got = lines(&path);
        assert_eq!(got[0]["meta"]["claude"], "2.1.332");
        assert_eq!(got[1]["stdin"], "initialize");
        assert_eq!(got[2]["stdout"], INIT);
        assert_eq!(got[3]["stdout"], "line 000");
        let last = got.last().unwrap()["stdout"].as_str().unwrap().to_string();
        assert!(last.as_str() < "line 099", "the end is what was dropped, the beginning kept: {last}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lines_held_for_a_version_that_never_comes_stop_at_a_files_worth() {
        let dir = scratch("overflow");
        let c = opened(&dir, "s5", Limits { per_file: 1024, total: MB });
        for i in 0..100 {
            c.line(Stream::Stdout, &format!("no version yet {i:03}"));
        }
        let path = c.path().unwrap();
        let got = lines(&path);
        assert_eq!(got[0]["meta"]["claude"], serde_json::Value::Null, "written without the version once a file's worth is held");
        assert!(std::fs::metadata(&path).unwrap().len() <= 1024);
        assert!(c.state.lock().unwrap().stopped, "and nothing after the lines that did not fit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_capture_drops_the_oldest_files_to_stay_under_the_total() {
        let dir = scratch("total");
        let captures = dir.join("captures");
        std::fs::create_dir_all(&captures).unwrap();
        let at = |secs| std::fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs));
        for (name, secs) in [("old.jsonl", 10), ("mid.jsonl", 20), ("new.jsonl", 30)] {
            let mut f = File::create(captures.join(name)).unwrap();
            f.write_all(&[b'x'; 90]).unwrap();
            f.set_times(at(secs)).unwrap();
        }
        let c = opened(&dir, "s2", Limits { per_file: 100, total: 300 });
        let mut names: Vec<String> = std::fs::read_dir(&captures).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["mid.jsonl", "new.jsonl", "s2.jsonl"], "the oldest went, and only it");
        // A second host for the same session keeps the first's capture and writes its own beside it.
        let again = opened(&dir, "s2", Limits { per_file: 100, total: 1000 });
        assert_eq!(again.path().unwrap(), captures.join("s2.2.jsonl"));
        // Open captures are locked: counted at their cap, so with no room beside them nothing starts.
        assert!(plan(&dir, "s3", Limits { per_file: 100, total: 250 }, &ON).is_none());
        assert!(captures.join("s2.jsonl").exists(), "a locked capture is never dropped");
        drop((c, again));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_host_that_never_said_its_version_still_leaves_its_lines() {
        let dir = scratch("noversion");
        let c = opened(&dir, "s4", LIMITS);
        c.line(Stream::Stdin, "initialize");
        c.line(Stream::Stderr, "boom");
        let path = c.path().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "", "held for the meta line");
        drop(c);
        let got = lines(&path);
        assert_eq!(got[0]["meta"]["claude"], serde_json::Value::Null);
        assert_eq!((got[1]["stdin"].as_str(), got[2]["stderr"].as_str()), (Some("initialize"), Some("boom")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn switched_off_a_running_capture_stops_at_once_and_closes_its_file() {
        static SWITCH: AtomicBool = AtomicBool::new(true);
        let dir = scratch("off");
        let c = plan(&dir, "s6", LIMITS, &SWITCH).unwrap().capture();
        c.open();
        c.line(Stream::Stdout, INIT);
        let path = c.path().unwrap();
        SWITCH.store(false, Ordering::SeqCst);
        c.line(Stream::Stdout, "after off");
        SWITCH.store(true, Ordering::SeqCst);
        c.line(Stream::Stdout, "on again");
        assert_eq!(lines(&path).len(), 2, "the meta and the line before off");
        assert!(c.state.lock().unwrap().file.is_none(), "its file, and with it its lock, closed");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lines_from_several_threads_keep_their_times_in_order() {
        let dir = scratch("order");
        let c = opened(&dir, "s7", LIMITS);
        c.line(Stream::Stdout, INIT);
        std::thread::scope(|scope| {
            for stream in [Stream::Stdin, Stream::Stdout, Stream::Stderr] {
                let c = &c;
                scope.spawn(move || (0..300).for_each(|i| c.line(stream, &format!("{i}"))));
            }
        });
        let times: Vec<u64> = lines(&c.path().unwrap()).iter().map(|v| v["t"].as_u64().unwrap()).collect();
        assert_eq!(times.len(), 902);
        assert!(times.windows(2).all(|w| w[0] <= w[1]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn off_or_an_id_that_is_not_a_plain_name_plans_no_capture() {
        let dir = scratch("odd");
        for sid in ["", "../x", "a/b", "a.b"] {
            assert!(plan(&dir, sid, LIMITS, &ON).is_none(), "{sid}");
        }
        assert!(Plan::new(&Config::default(), &dir, "s8", Vec::new(), BTreeMap::new(), LIMITS, &ON).is_none());
        assert!(!dir.exists());
    }

    #[test]
    fn the_version_comes_from_initialize_or_init() {
        assert_eq!(claude_version(INIT).as_deref(), Some("2.1.332"));
        let system = r#"{"type":"system","subtype":"init","claude_code_version":"2.1.333"}"#;
        assert_eq!(claude_version(system).as_deref(), Some("2.1.333"));
        assert_eq!(claude_version(r#"{"type":"assistant","text":"claude_code_version"}"#), None);
        assert_eq!(claude_version("not json claude_code_version"), None);
    }

    #[test]
    fn a_record_keeps_the_raw_line_and_the_recordings_key_order() {
        assert_eq!(record(12, Stream::Stdin, r#"{"a":"b"}"#), "{\"t\":12,\"stdin\":\"{\\\"a\\\":\\\"b\\\"}\"}\n");
        assert_eq!(record(0, Stream::Stderr, "warn: x"), "{\"t\":0,\"stderr\":\"warn: x\"}\n");
        let env = BTreeMap::from([("CLAUDE_CONFIG_DIR".to_string(), "/c".to_string())]);
        assert_eq!(
            meta_line(Some("2.1.332"), &["-p".to_string()], &env),
            "{\"t\":0,\"meta\":{\"claude\":\"2.1.332\",\"scenario\":\"capture\",\"args\":[\"-p\"],\"env\":{\"CLAUDE_CONFIG_DIR\":\"/c\"}}}\n"
        );
    }
}
