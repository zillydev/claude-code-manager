//! Debug-only bridge for a coding agent to see and drive the app via `scripts/ui`: a hidden,
//! never-activating copy (`CM_AGENT=1`) or a normal visible window (`CM_GUIDED=1`). One JSON
//! line per request and reply over `agent.sock` in the config dir:
//!
//! - `{"cmd":"windows"}`
//! - `{"cmd":"snap","window":"main","path":"/tmp/x.png","width":800}` (width in points, optional)
//! - `{"cmd":"eval","window":"main","js":"<async function body>"}`
//! - `{"cmd":"click","window":"main","x":10,"y":20,"count":1,"button":"left","mods":["cmd"]}` (CSS px from the top left; "right" opens the page's own menu)
//! - `{"cmd":"hover","window":"main","x":10,"y":20}`
//! - `{"cmd":"key","window":"main","key":"Enter","mods":["cmd"]}`
//! - `{"cmd":"type","window":"main","text":"hello"}`
//! - `{"cmd":"resize","window":"main","width":1200,"height":800}`
//! - `{"cmd":"native","window":"main"}` (AppKit visibility state, for diagnosing a hidden page)
//! - `{"cmd":"focus","window":"main","focused":true}` (the page hears focus or blur; the window stays put)
//! - `{"cmd":"effects","clear":false}` (what `outside_effect` recorded instead of doing)
//! - `{"cmd":"quit"}` (ends the app as Quit anyway does, so what quitting writes gets written)
//! - `scroll` (x, y, dy), `drag` (from, to, steps), `simhover` (points), `unhover`, `compose` (steps, text),
//!   `clipboard` (clear), `pasteboard`, and `snap`'s `rect`: the driver's verbs, each described where `handle` runs it

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use claude_code_manager_core::store::paths;
use claude_code_manager_core::store::Provider;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Off,
    /// The hidden ghost copy, whose `~/.claude` is the user's real one.
    Agent,
    /// A visible window on a sandboxed `~/.claude`.
    Guided,
}

pub fn mode() -> Mode {
    if !cfg!(all(debug_assertions, target_os = "macos")) {
        return Mode::Off;
    }
    mode_from(std::env::var_os("CM_AGENT"), std::env::var_os("CM_GUIDED"))
}

fn mode_from(agent: Option<OsString>, guided: Option<OsString>) -> Mode {
    match (agent, guided) {
        (Some(_), _) => Mode::Agent,
        (None, Some(_)) => Mode::Guided,
        (None, None) => Mode::Off,
    }
}

/// The agent title lets window managers (yabai) be told to leave its windows alone.
pub fn window_title(mode: Mode) -> &'static str {
    match mode {
        Mode::Agent => "CCM Agent",
        Mode::Guided => "Claude Code Manager — guided",
        Mode::Off => "Claude Code Manager",
    }
}

pub fn enabled() -> bool {
    mode() == Mode::Agent
}

/// The WebKit data store a copy's windows share (`CM_DATA_STORE`, a UUID): its own, so no localStorage or IndexedDB
/// crosses from another copy, whose origin may have been this one's port. `prepare` refuses a copy without one.
pub fn data_store() -> Option<[u8; 16]> {
    if mode() == Mode::Off {
        return None;
    }
    data_store_from(std::env::var("CM_DATA_STORE").ok().as_deref())
}

fn data_store_from(var: Option<&str>) -> Option<[u8; 16]> {
    var.and_then(|v| uuid::Uuid::parse_str(v.trim()).ok()).map(|u| *u.as_bytes())
}

/// The account's home directory from the user database. `$HOME` can be pointed anywhere, so the real store is
/// never found from it.
pub fn real_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes only into `pwd` and `buf`, and `found` points at `pwd` or is null.
    let rc = unsafe { libc::getpwuid_r(libc::getuid(), &mut pwd, buf.as_mut_ptr(), buf.len(), &mut found) };
    if rc != 0 || found.is_null() || pwd.pw_dir.is_null() {
        return None;
    }
    // SAFETY: a non-null pw_dir is a NUL-terminated string inside `buf`, which outlives this borrow.
    let dir = unsafe { std::ffi::CStr::from_ptr(pwd.pw_dir) }.to_bytes();
    (!dir.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(dir)))
}

fn real_root(provider: Provider) -> Option<PathBuf> {
    match provider {
        Provider::Claude => paths::claude_root_from(None, real_home()),
        Provider::Agy => paths::agy_root_from(None, real_home()),
        Provider::Codex => paths::codex_root_from(None, real_home()),
    }
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The Claude config dir every `claude` the copy starts must run on: `Ok(None)` outside the copy, the sandbox root in
/// it, or why `CLAUDE_CONFIG_DIR` is not one.
pub fn claude_sandbox() -> Result<Option<PathBuf>, String> {
    if !enabled() {
        return Ok(None);
    }
    sandbox_root(env_dir("CLAUDE_CONFIG_DIR"), real_root(Provider::Claude).as_deref()).map(Some)
}

/// For commands that write a provider's session store: the agent copy's config dir is throwaway, but the store is
/// the user's real one unless a sandbox root was set for it.
pub fn refuse_in_agent_for(provider: Provider, target: &Path, what: &str) -> Result<(), String> {
    if !enabled() {
        return Ok(());
    }
    let var = match provider {
        Provider::Claude => "CLAUDE_CONFIG_DIR",
        Provider::Agy => "CCM_AGY_ROOT",
        Provider::Codex => "CODEX_HOME",
    };
    sandboxed(env_dir(var), real_root(provider).as_deref(), target).map_err(|why| format!("The agent copy of the app can't {what}: {why}"))
}

/// `active` resolved, when it is an absolute path that neither is, holds nor sits inside the real root, and none of
/// its entries leads into it.
fn sandbox_root(active: Option<PathBuf>, real: Option<&Path>) -> Result<PathBuf, String> {
    let real = real.map(canonicalize_with_ancestor).ok_or("there is no home directory to tell the real store by")?;
    let shown = real.display();
    let active = active.ok_or_else(|| format!("it would change the real {shown}"))?;
    // A child resolves a relative root against its own cwd, not the app's.
    if !active.is_absolute() {
        return Err(format!("its sandbox root {} is not an absolute path", active.display()));
    }
    let active = canonicalize_with_ancestor(&active);
    if within(&active, &real) || within(&real, &active) {
        return Err(format!("its sandbox root overlaps the real {shown}"));
    }
    // Two levels down covers what the CLI writes through (`projects/<project>`, `settings.json`, `todos/…`).
    let entries = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    for top in entries(&active) {
        // Through the link too: a linked `projects` is written through as a real one is.
        let below = entries(&top);
        for path in std::iter::once(top).chain(below) {
            if path.canonicalize().is_ok_and(|p| within(&p, &real)) {
                let name = path.strip_prefix(&active).unwrap_or(&path).display().to_string();
                return Err(format!("its sandbox's {name} leads into the real {shown}"));
            }
        }
    }
    Ok(active)
}

/// In the lane the real `claude` runs with every permission, so a session there runs only under the copy's state
/// dir (`CM_LANE_ROOT`), never where project settings and hooks of the user's own would apply.
pub fn refuse_lane_cwd(cwd: &str) -> Result<(), String> {
    if !enabled() {
        return Ok(());
    }
    lane_cwd(env_dir("CM_LANE_ROOT").as_deref(), cwd)
}

fn lane_cwd(root: Option<&Path>, cwd: &str) -> Result<(), String> {
    let Some(root) = root else { return Ok(()) };
    let at = Path::new(cwd);
    if at.is_absolute() && within(at, root) {
        return Ok(());
    }
    Err(format!(
        "The real-claude lane runs sessions only under {} (scripts/lane-fixture.sh writes them there); this one's folder is {cwd}",
        root.display()
    ))
}

/// Whether a write to `target` stays inside the sandbox root `active`, away from the real root.
fn sandboxed(active: Option<PathBuf>, real: Option<&Path>, target: &Path) -> Result<(), String> {
    let active = sandbox_root(active, real)?;
    let target = canonicalize_with_ancestor(target);
    if !within(&target, &active) || same_dir(&target, &active) {
        return Err(format!("{} is outside its sandbox root {}", target.display(), active.display()));
    }
    Ok(())
}

/// Whether `path` is `root` or inside it. A directory has more than one spelling (macOS's firmlinks under
/// `/System/Volumes/Data`, letter case), so the nearest existing ancestor of each is compared by its file identity.
pub(crate) fn within(path: &Path, root: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    let root = canonicalize_with_ancestor(root);
    let Some((base, rest)) = root.ancestors().find_map(|a| Some((id(a)?, root.strip_prefix(a).ok()?.to_path_buf()))) else {
        return canonicalize_with_ancestor(path).starts_with(&root);
    };
    let path = canonicalize_with_ancestor(path);
    path.ancestors().find(|a| id(a) == Some(base)).is_some_and(|a| path.strip_prefix(a).is_ok_and(|tail| tail.starts_with(&rest)))
}

pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    within(a, b) && within(b, a)
}

/// `path` with its longest existing prefix resolved (symlinks, `..`) and the rest appended, so a path that does not
/// exist yet compares the same way as one that does. A `..` after a missing component cancels it.
pub(crate) fn canonicalize_with_ancestor(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut real = PathBuf::new();
    let mut missing: Vec<&std::ffi::OsStr> = Vec::new();
    for part in path.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => real.push(part.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if missing.pop().is_none() {
                    real.pop();
                }
            }
            Component::Normal(name) if missing.is_empty() => match real.join(name).canonicalize() {
                Ok(next) => real = next,
                Err(_) => missing.push(name),
            },
            Component::Normal(name) => missing.push(name),
        }
    }
    missing.iter().fold(real, |p, c| p.join(c))
}

/// For an action that reaches another app on the user's screen: the agent copy records it for
/// `scripts/ui effects` instead. `true` means go ahead.
pub fn outside_effect(kind: &str, detail: &str) -> bool {
    if !enabled() {
        return true;
    }
    record_effect(&EFFECTS, kind, detail);
    false
}

static EFFECTS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// What the agent copy would have put on the pasteboard, kept for `scripts/ui clipboard` with the page's own writes.
pub fn record_clipboard(entry: serde_json::Value) {
    let mut entry = entry;
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    entry["at"] = at.into();
    let mut log = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    log.push(entry);
    if log.len() > 200 {
        log.remove(0);
    }
}

static CLIPBOARD: std::sync::Mutex<Vec<serde_json::Value>> = std::sync::Mutex::new(Vec::new());

/// The window `scripts/ui focus` last focused: every agent-copy window answers `isKeyWindow`, so AppKit's own
/// answer cannot pick one.
pub fn focused_label() -> Option<String> {
    FOCUSED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

static FOCUSED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn record_effect(log: &std::sync::Mutex<Vec<(String, String)>>, kind: &str, detail: &str) {
    let mut log = log.lock().unwrap_or_else(|e| e.into_inner());
    log.push((kind.to_string(), detail.to_string()));
    if log.len() > 500 {
        log.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use std::path::Path;

    use super::{
        canonicalize_with_ancestor, claude_sandbox, data_store_from, lane_cwd, mode_from, real_home, record_effect, sandbox_root, sandboxed, window_title, Mode,
    };

    fn set() -> Option<OsString> {
        Some("1".into())
    }

    #[test]
    fn agent_wins_over_guided() {
        assert_eq!(mode_from(None, None), Mode::Off);
        assert_eq!(mode_from(set(), None), Mode::Agent);
        assert_eq!(mode_from(None, set()), Mode::Guided);
        assert_eq!(mode_from(set(), set()), Mode::Agent);
    }

    #[test]
    fn a_data_store_is_named_by_a_uuid_or_not_at_all() {
        let id = data_store_from(Some("5A0D3C1E-9F1B-4C2A-8E7D-0123456789AB\n")).unwrap();
        assert_eq!(id[0], 0x5a);
        assert_eq!(id[15], 0xab);
        assert_eq!(data_store_from(Some("not-a-uuid")), None);
        assert_eq!(data_store_from(None), None);
    }

    #[test]
    fn guided_window_is_titled_for_people() {
        assert_eq!(window_title(Mode::Guided), "Claude Code Manager — guided");
    }

    #[test]
    fn recorded_effects_keep_the_newest_500() {
        let log = std::sync::Mutex::new(Vec::new());
        for i in 0..501 {
            record_effect(&log, "zed", &i.to_string());
        }
        let log = log.into_inner().unwrap();
        assert_eq!(log.len(), 500);
        assert_eq!(log[0], ("zed".to_string(), "1".to_string()));
    }

    #[test]
    fn a_store_write_is_allowed_only_inside_a_separate_sandbox_root() {
        let tmp = std::env::temp_dir().join(format!("ccm-sandbox-{}", uuid::Uuid::new_v4()));
        let (real, sandbox) = (tmp.join("home/.claude"), tmp.join("sandbox"));
        std::fs::create_dir_all(&real).unwrap();
        std::fs::create_dir_all(&sandbox).unwrap();
        let inside = sandbox.join("projects/-work/new.jsonl");

        assert!(sandboxed(Some(sandbox.clone()), Some(&real), &inside).is_ok(), "a file not created yet");
        let err = sandboxed(None, Some(&real), &inside).unwrap_err();
        assert!(err.contains("would change the real"), "{err}");
        assert!(sandboxed(Some(real.clone()), Some(&real), &real.join("x.jsonl")).is_err(), "the real root as sandbox");
        assert!(sandboxed(Some(real.join("sub")), Some(&real), &real.join("sub/x")).is_err(), "inside the real root");
        assert!(sandboxed(Some(tmp.join("home")), Some(&real), &tmp.join("home/x")).is_err(), "around the real root");
        assert!(sandboxed(Some(sandbox.clone()), Some(&real), &real.join("x.jsonl")).is_err(), "a target outside");
        assert!(sandboxed(Some(sandbox.clone()), Some(&real), &sandbox).is_err(), "the root itself");
        let escape = sandbox.join("projects/../../home/.claude/x.jsonl");
        assert!(sandboxed(Some(sandbox.clone()), Some(&real), &escape).is_err(), "a `..` out of it");
        assert!(sandboxed(Some(sandbox.clone()), None, &inside).is_err(), "no home to compare with");

        #[cfg(unix)]
        {
            let link = tmp.join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert!(sandboxed(Some(link.clone()), Some(&real), &link.join("x")).is_err(), "a link to the real root");
        }
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_sandbox_is_set_and_apart_from_the_real_root() {
        let tmp = std::env::temp_dir().join(format!("ccm-sandbox-{}", uuid::Uuid::new_v4()));
        let (real, sandbox) = (tmp.join("home/.claude"), tmp.join("sandbox"));
        std::fs::create_dir_all(&real).unwrap();
        std::fs::create_dir_all(&sandbox).unwrap();

        assert_eq!(sandbox_root(Some(sandbox.clone()), Some(&real)), Ok(sandbox.canonicalize().unwrap()));
        let err = sandbox_root(None, Some(&real)).unwrap_err();
        assert!(err.contains("would change the real"), "no sandbox: {err}");
        assert!(sandbox_root(Some(real.clone()), Some(&real)).is_err(), "the real root as sandbox");
        assert!(sandbox_root(Some(real.join("sub")), Some(&real)).is_err(), "inside the real root");
        assert!(sandbox_root(Some(tmp.join("home")), Some(&real)).is_err(), "around the real root");
        assert!(sandbox_root(Some(sandbox.join("../home/.claude")), Some(&real)).is_err(), "a `..` to the real root");
        assert!(sandbox_root(Some(sandbox.clone()), None).is_err(), "no home to compare with");
        let err = sandbox_root(Some("relative/sandbox".into()), Some(&real)).unwrap_err();
        assert!(err.contains("not an absolute path"), "a relative root: {err}");
        #[cfg(unix)]
        {
            let linked = tmp.join("linked");
            std::fs::create_dir_all(real.join("projects")).unwrap();
            std::fs::create_dir_all(&linked).unwrap();
            std::os::unix::fs::symlink(real.join("projects"), linked.join("projects")).unwrap();
            let err = sandbox_root(Some(linked), Some(&real)).unwrap_err();
            assert!(err.contains("projects leads into the real"), "an entry linked into the real root: {err}");
            let deeper = tmp.join("deeper");
            std::fs::create_dir_all(real.join("projects/-work")).unwrap();
            std::fs::create_dir_all(deeper.join("projects")).unwrap();
            std::os::unix::fs::symlink(real.join("projects/-work"), deeper.join("projects/-work")).unwrap();
            let err = sandbox_root(Some(deeper), Some(&real)).unwrap_err();
            assert!(err.contains("projects/-work leads into the real"), "a project linked into the real root: {err}");
            let (via, elsewhere) = (tmp.join("via"), tmp.join("elsewhere"));
            std::fs::create_dir_all(&via).unwrap();
            std::fs::create_dir_all(&elsewhere).unwrap();
            std::os::unix::fs::symlink(real.join("projects/-work"), elsewhere.join("-work")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, via.join("projects")).unwrap();
            let err = sandbox_root(Some(via), Some(&real)).unwrap_err();
            assert!(err.contains("projects/-work leads into the real"), "through a linked projects dir: {err}");
            let link = tmp.join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert!(sandbox_root(Some(link), Some(&real)).is_err(), "a link to the real root");
            let real_link = tmp.join("real-link");
            std::os::unix::fs::symlink(&real, &real_link).unwrap();
            assert!(sandbox_root(Some(real.clone()), Some(&real_link)).is_err(), "the real root reached through a link");
        }
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The same directory under another spelling: macOS's firmlink to the data volume, or other letter case on a
    /// case-insensitive volume. `realpath` keeps both, so only the files' identity tells.
    fn spellings(path: &Path) -> Vec<std::path::PathBuf> {
        let real = path.canonicalize().unwrap();
        let firm = Path::new("/System/Volumes/Data").join(real.strip_prefix("/").unwrap());
        let name = real.file_name().unwrap().to_string_lossy();
        let upper = real.with_file_name(name.to_uppercase());
        [firm, upper].into_iter().filter(|p| p.exists() && p.as_os_str() != real.as_os_str()).collect()
    }

    #[test]
    fn another_spelling_of_the_real_root_is_still_the_real_root() {
        let tmp = std::env::temp_dir().join(format!("ccm-spell-{}", uuid::Uuid::new_v4()));
        let (real, sandbox) = (tmp.join("home/.claude"), tmp.join("sandbox"));
        std::fs::create_dir_all(real.join("sub")).unwrap();
        std::fs::create_dir_all(&sandbox).unwrap();
        let others = spellings(&real);
        assert!(!others.is_empty(), "this volume has neither a firmlink nor case-insensitive spelling to test");
        for other in &others {
            assert!(sandbox_root(Some(other.clone()), Some(&real)).is_err(), "the real root as {}", other.display());
            assert!(sandbox_root(Some(other.join("sub")), Some(&real)).is_err(), "inside it as {}", other.display());
            assert!(sandbox_root(Some(real.clone()), Some(other)).is_err(), "the real root named as {}", other.display());
        }
        for other in spellings(&tmp.join("home")) {
            assert!(sandbox_root(Some(other.clone()), Some(&real)).is_err(), "around it as {}", other.display());
        }
        for other in spellings(&sandbox) {
            assert!(sandboxed(Some(sandbox.clone()), Some(&real), &other.join("x.jsonl")).is_ok(), "inside the sandbox as {}", other.display());
            assert_eq!(lane_cwd(Some(&sandbox), other.join("a").to_str().unwrap()), Ok(()), "a lane cwd as {}", other.display());
        }
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_lane_session_runs_only_under_the_copys_state_dir() {
        let tmp = std::env::temp_dir().join(format!("ccm-lane-{}", uuid::Uuid::new_v4()));
        let state = tmp.join("state");
        std::fs::create_dir_all(state.join("lane/a")).unwrap();
        assert_eq!(lane_cwd(None, "/anywhere"), Ok(()), "outside the lane");
        assert_eq!(lane_cwd(Some(&state), state.join("lane/a").to_str().unwrap()), Ok(()));
        let err = lane_cwd(Some(&state), tmp.to_str().unwrap()).unwrap_err();
        assert!(err.contains("under"), "{err}");
        assert!(lane_cwd(Some(&state), state.join("lane/../..").to_str().unwrap()).is_err(), "a `..` out of it");
        assert!(lane_cwd(Some(&state), "lane/a").is_err(), "a relative cwd");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn outside_the_copy_there_is_no_sandbox_to_judge() {
        if std::env::var_os("CM_AGENT").is_none() {
            assert_eq!(claude_sandbox(), Ok(None));
        }
    }

    /// Re-run as a child with `$HOME` pointed elsewhere: the real root is still found, so the copy still refuses it.
    #[test]
    fn the_real_root_is_found_from_the_account_not_home() {
        const CHILD: &str = "CCM_TEST_REAL_HOME_CHILD";
        let elsewhere = Path::new("/nonexistent-ccm-home");
        if std::env::var_os(CHILD).is_some() {
            let home = real_home().expect("the account has a home");
            assert_ne!(home, elsewhere);
            let err = claude_sandbox().unwrap_err();
            assert!(err.contains("overlaps the real"), "{err}");
            let target = home.join(".claude/projects/x.jsonl");
            assert!(super::refuse_in_agent_for(claude_code_manager_core::store::Provider::Claude, &target, "write").is_err());
            assert!(crate::agy_terminal::spawn_home().is_err(), "agy under the real home");
            println!("real_home={}", home.display());
            return;
        }
        let home = real_home().expect("the account has a home");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "agent_bridge::tests::the_real_root_is_found_from_the_account_not_home", "--nocapture"])
            .env(CHILD, "1")
            .env("HOME", elsewhere)
            .env("CM_AGENT", "1")
            .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
            .env("CCM_AGY_HOME", &home)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains(&format!("real_home={}", home.display())), "{stdout}");
    }

    #[test]
    fn a_missing_path_resolves_through_its_nearest_ancestor() {
        let tmp = std::env::temp_dir().canonicalize().unwrap();
        let missing = tmp.join("ccm-no-such-dir/a/b.db");
        assert_eq!(canonicalize_with_ancestor(&missing), missing);
    }
}

#[cfg(all(debug_assertions, target_os = "macos"))]
pub use imp::*;

#[cfg(not(all(debug_assertions, target_os = "macos")))]
mod stub {
    use super::Mode;

    pub fn prepare(_: &mut tauri::Context<tauri::Wry>, _: Mode) {}
    pub fn plugin(_: Mode) -> tauri::plugin::TauriPlugin<tauri::Wry> {
        tauri::plugin::Builder::new("agent-bridge").build()
    }
    pub fn start(_: &mut tauri::App, _: Mode) {}
}
#[cfg(not(all(debug_assertions, target_os = "macos")))]
pub use stub::*;

#[cfg(all(debug_assertions, target_os = "macos"))]
mod imp {
    use std::ffi::{c_void, CStr};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::encode::{Encode, Encoding};
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
    use objc2::{msg_send, sel};
    use serde_json::{json, Value};
    use tauri::{AppHandle, Emitter, EventTarget, Manager, WebviewWindow};

    use super::{window_title, Mode, CLIPBOARD, EFFECTS, FOCUSED};

    /// Console capture: `window.__cmAgentLog` holds the page's console errors and warnings,
    /// uncaught errors and rejections, for `scripts/ui logs`.
    const CONSOLE_SCRIPT: &str = r#"(() => {
      if (window.__cmAgentLog) return;
      const log = (window.__cmAgentLog = []);
      const push = (level, args) => {
        log.push({ level, at: Date.now(), text: args.map((a) => {
          if (a instanceof Error) return a.stack || String(a);
          if (typeof a === "string") return a;
          try { return JSON.stringify(a); } catch { return String(a); }
        }).join(" ") });
        if (log.length > 500) log.shift();
      };
      for (const level of ["error", "warn"]) {
        const orig = console[level].bind(console);
        console[level] = (...args) => { push(level, args); orig(...args); };
      }
      window.addEventListener("error", (e) => push("uncaught", [e.error || e.message]));
      window.addEventListener("unhandledrejection", (e) => push("unhandled", [e.reason]));
      window.addEventListener("keydown", (e) => { window.__cmAgentLastKey = e; }, true);
    })();"#;

    /// The agent copy only: the page's clipboard writes go to `window.__cmAgentClipboard` for `scripts/ui clipboard`
    /// and reads are refused, and the page's dates are in UTC (and format in en-US unless a call names its own
    /// locale or zone), so screens match.
    const AGENT_SCRIPT: &str = r#"(() => {
      if (window.__cmAgentClipboard) return;
      const log = (window.__cmAgentClipboard = []);
      const record = (entry) => { log.push({ at: Date.now(), ...entry }); if (log.length > 200) log.shift(); };
      const bytes = (text) => new TextEncoder().encode(text).length;
      if (window.Clipboard) {
        const refuse = async () => { throw new DOMException("the agent copy never reads the clipboard: use scripts/ui paste", "NotAllowedError"); };
        Clipboard.prototype.writeText = async function (text) {
          text = String(text);
          record({ via: "writeText", types: ["text/plain"], text, bytes: bytes(text) });
        };
        Clipboard.prototype.write = async function (items) {
          const types = [];
          let text = null, size = 0;
          for (const item of items) for (const type of item.types) {
            const blob = await item.getType(type);
            types.push(type);
            size += blob.size;
            if (type.startsWith("text/")) text = (text ?? "") + (await blob.text());
          }
          record({ via: "write", types, text, bytes: size });
        };
        Clipboard.prototype.readText = refuse;
        Clipboard.prototype.read = refuse;
      }
      // The page's zone is UTC throughout: the WebContent process is launchd's child, so the app's TZ never reaches
      // it, and a formatter in one zone beside local getters in another shows dates a day off east of UTC.
      const D = Date, P = D.prototype, machineOffset = P.getTimezoneOffset;
      const offsetIn = /(Z|[+-]\d\d:?\d\d|\b(GMT|UTC)\b)\s*(\(.*\))?$|^\d{4}(-\d\d){0,2}$/i;
      const parse = (s) => {
        const t = D.parse(s);
        return Number.isNaN(t) || offsetIn.test(String(s).trim()) ? t : t - machineOffset.call(new D(t)) * 60000;
      };
      const UTCDate = function Date(...a) {
        if (!new.target) return new UTCDate().toString();
        if (a.length >= 2) return new D(D.UTC(...a));
        if (a.length === 1 && typeof a[0] === "string") return new D(parse(a[0]));
        return new D(...a);
      };
      Object.setPrototypeOf(UTCDate, D);
      Object.assign(UTCDate, { prototype: P, now: D.now, UTC: D.UTC, parse });
      P.constructor = UTCDate;
      globalThis.Date = UTCDate;
      for (const part of ["FullYear", "Month", "Date", "Day", "Hours", "Minutes", "Seconds", "Milliseconds"]) {
        P["get" + part] = P["getUTC" + part];
        if (part !== "Day") P["set" + part] = P["setUTC" + part];
      }
      P.getTimezoneOffset = function () { return Number.isNaN(this.getTime()) ? NaN : 0; };
      const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
      const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
      const two = (n) => String(n).padStart(2, "0");
      P.toDateString = function () {
        if (Number.isNaN(this.getTime())) return "Invalid Date";
        return `${DAYS[this.getUTCDay()]} ${MONTHS[this.getUTCMonth()]} ${two(this.getUTCDate())} ${String(this.getUTCFullYear()).padStart(4, "0")}`;
      };
      P.toTimeString = function () {
        if (Number.isNaN(this.getTime())) return "Invalid Date";
        return `${two(this.getUTCHours())}:${two(this.getUTCMinutes())}:${two(this.getUTCSeconds())} GMT+0000 (Coordinated Universal Time)`;
      };
      P.toString = function () { return Number.isNaN(this.getTime()) ? "Invalid Date" : `${this.toDateString()} ${this.toTimeString()}`; };
      // [] means "the default locale" as undefined does.
      const locale = (l) => (l == null || (Array.isArray(l) && l.length === 0) ? "en-US" : l);
      const pin = (options) => ({ ...options, timeZone: options?.timeZone ?? "UTC" });
      const DTF = Intl.DateTimeFormat;
      const Pinned = function DateTimeFormat(locales, options) { return new DTF(locale(locales), pin(options)); };
      Pinned.prototype = DTF.prototype;
      Pinned.supportedLocalesOf = DTF.supportedLocalesOf.bind(DTF);
      Intl.DateTimeFormat = Pinned;
      for (const name of ["toLocaleString", "toLocaleDateString", "toLocaleTimeString"]) {
        const orig = Date.prototype[name];
        Date.prototype[name] = function (locales, options) { return orig.call(this, locale(locales), pin(options)); };
      }
      // The page reads as active for hover; whether it has focus is what `scripts/ui focus` last said.
      Document.prototype.hasFocus = function () { try { return sessionStorage.getItem("cmAgentFocused") === "1"; } catch { return false; } };
      // Copy and cut record what they would have put on the pasteboard; cut then deletes, as it does.
      const exec = Document.prototype.execCommand;
      window.__cmAgentCutCopy = (kind, via) => {
        const el = document.activeElement;
        const field = el && (el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && typeof el.selectionStart === "number"));
        const selected = field ? el.value.slice(el.selectionStart, el.selectionEnd) : String(window.getSelection() ?? "");
        const dt = new DataTransfer();
        const target = el && el !== document.body ? el : (window.getSelection()?.anchorNode?.parentElement ?? document.body);
        const plain = target.dispatchEvent(new ClipboardEvent(kind, { clipboardData: dt, bubbles: true, cancelable: true, composed: true }));
        const types = plain ? (selected ? ["text/plain"] : []) : [...dt.types];
        const text = plain ? selected : dt.getData("text/plain");
        const entry = { at: Date.now(), via, types, text, bytes: bytes(text) };
        record(entry);
        if (kind === "cut" && plain && selected && (field || el?.isContentEditable)) exec.call(document, "delete");
        return entry;
      };
      Document.prototype.execCommand = function (command, ...rest) {
        const c = String(command).toLowerCase();
        if (c === "copy" || c === "cut") {
          window.__cmAgentCutCopy(c, `execCommand ${c}`);
          return true;
        }
        if (c === "paste") return false;
        return exec.call(this, command, ...rest);
      };
      // A real drag session would end at the user's pointer: the copy never starts one.
      addEventListener("dragstart", (e) => { if (e.isTrusted) e.preventDefault(); }, true);
    })();"#;


    const TIMEOUT: Duration = Duration::from_secs(15);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        width: f64,
        height: f64,
    }
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Insets {
        top: f64,
        left: f64,
        bottom: f64,
        right: f64,
    }
    unsafe impl Encode for Insets {
        const ENCODING: Encoding =
            Encoding::Struct("NSEdgeInsets", &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING]);
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        origin: Point,
        size: Size,
    }
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Range {
        location: usize,
        length: usize,
    }
    unsafe impl Encode for Range {
        const ENCODING: Encoding = Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
    }
    /// NSNotFound: "no replacement range", so marked and inserted text go where the selection is.
    const NOT_FOUND: Range = Range { location: isize::MAX as usize, length: 0 };

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreateScrollWheelEvent2(source: *const c_void, units: u32, count: u32, wheel1: i32, wheel2: i32, wheel3: i32) -> *mut c_void;
        fn CGEventSetLocation(event: *mut c_void, location: Point);
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    /// Every window is titled for its mode and loads that copy's own Vite server
    /// (`CM_DEV_URL`) so the binary stays the one `make dev` builds; agent windows start hidden.
    pub fn prepare(context: &mut tauri::Context<tauri::Wry>, mode: Mode) {
        // WebKit's shared default store holds what every earlier copy wrote, at origins this one's port may reuse.
        if super::data_store().is_none() {
            eprintln!("agent bridge: CM_DATA_STORE names no data store (a UUID); scripts/agent-app.sh and scripts/guided.sh name one");
            std::process::exit(1);
        }
        let config = context.config_mut();
        for w in config.app.windows.iter_mut() {
            if mode == Mode::Agent {
                w.visible = false;
                w.focus = false;
            }
            w.title = window_title(mode).into();
            // Tauri drops a config window's dataStoreIdentifier, so `start` builds a copy's windows on its own store.
            w.create = false;
        }
        if let Some(url) = std::env::var("CM_DEV_URL").ok().and_then(|u| u.parse().ok()) {
            config.build.dev_url = Some(url);
        }
    }

    /// In agent mode, ghosts each window as its page finishes loading: ordered in any
    /// earlier, during launch, AppKit takes the order back.
    pub fn plugin(mode: Mode) -> tauri::plugin::TauriPlugin<tauri::Wry> {
        let init = if mode == Mode::Agent { format!("{CONSOLE_SCRIPT}\n{AGENT_SCRIPT}") } else { CONSOLE_SCRIPT.to_string() };
        let builder = tauri::plugin::Builder::new("agent-bridge").js_init_script(init);
        if mode != Mode::Agent {
            return builder.build();
        }
        builder
            .on_page_load(|webview, payload| {
                if payload.event() == tauri::webview::PageLoadEvent::Finished {
                    if let Some(w) = webview.app_handle().get_webview_window(webview.label()) {
                        ghost(&w);
                    }
                }
            })
            .build()
    }

    /// Runs in `setup`, before tao's launch-time activate, which Prohibited then ignores.
    pub fn start(app: &mut tauri::App, mode: Mode) {
        if mode == Mode::Agent {
            app.set_activation_policy(tauri::ActivationPolicy::Prohibited);
        }
        if let Some(store) = super::data_store() {
            for config in app.config().app.windows.clone() {
                let built = tauri::WebviewWindowBuilder::from_config(app.handle(), &config).and_then(|b| b.data_store_identifier(store).build());
                if let Err(e) = built {
                    eprintln!("agent bridge: cannot open window {:?}: {e}", config.label);
                }
            }
        }
        let path = socket_path();
        let _ = std::fs::remove_file(&path);
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("agent bridge: cannot bind {}: {e}", path.display());
                return;
            }
        };
        eprintln!("agent bridge: listening on {}", path.display());
        unsafe { watch_menu_actions() };
        let handle = app.handle().clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let handle = handle.clone();
                std::thread::spawn(move || serve(&handle, stream));
            }
        });
    }

    /// Set when a menu item with its own target sends its action, by `watch_menu_actions`.
    static MENU_ACTED: AtomicBool = AtomicBool::new(false);

    /// WebKit hands a command key the page leaves alone to the main menu, which runs a targeted item
    /// (New Window) but sends an untargeted one (Select All) to a key window the ghost never is.
    unsafe fn watch_menu_actions() {
        let center: *mut AnyObject = msg_send![AnyClass::get(c"NSNotificationCenter").unwrap(), defaultCenter];
        let name = nsstring("NSMenuDidSendActionNotification");
        let block = RcBlock::new(|note: *mut AnyObject| {
            let info: *mut AnyObject = msg_send![note, userInfo];
            if info.is_null() {
                return;
            }
            let item: *mut AnyObject = msg_send![info, objectForKey: &*nsstring("MenuItem")];
            if !item.is_null() {
                let target: *mut AnyObject = msg_send![item, target];
                if !target.is_null() {
                    MENU_ACTED.store(true, Ordering::SeqCst);
                }
            }
        });
        let _: *mut AnyObject = msg_send![center, addObserverForName: &*name, object: std::ptr::null::<AnyObject>(),
            queue: std::ptr::null::<AnyObject>(), usingBlock: &*block];
    }

    fn socket_path() -> PathBuf {
        crate::config::config_dir().join("agent.sock")
    }

    /// Transparent, mouse-blind, behind everything, on every Space (a Space switch would
    /// otherwise occlude it and stop rAF), and out of the ⌘` cycle.
    fn ghost(win: &WebviewWindow) {
        let _ = win.set_title(window_title(Mode::Agent));
        let label = win.label().to_string();
        let _ = win.with_webview(move |pw| unsafe {
            let ns_window = pw.ns_window() as *mut AnyObject;
            let wv = pw.inner() as *mut AnyObject;
            if ns_window.is_null() {
                return;
            }
            let _: () = msg_send![ns_window, setAlphaValue: 0.0f64];
            let _: () = msg_send![ns_window, setIgnoresMouseEvents: Bool::YES];
            let _: () = msg_send![ns_window, setHasShadow: Bool::NO];
            // CanJoinAllSpaces | IgnoresCycle
            let _: () = msg_send![ns_window, setCollectionBehavior: (1usize << 0) | (1usize << 6)];
            // WebKit reads the page as visible only once the window has been ordered front.
            let _: () = msg_send![ns_window, orderFrontRegardless];
            let _: () = msg_send![ns_window, orderBack: std::ptr::null::<AnyObject>()];
            if !wv.is_null() {
                let _: Bool = msg_send![ns_window, makeFirstResponder: wv];
                activate_once(&label, ns_window, wv);
                // Private WebKit switch; keeps the page "visible" even when covered.
                let s: Sel = sel!(_setWindowOcclusionDetectionEnabled:);
                let responds: Bool = msg_send![wv, respondsToSelector: s];
                if responds.as_bool() {
                    let _: () = msg_send![wv, _setWindowOcclusionDetectionEnabled: Bool::NO];
                }
            }
        });
    }

    fn serve(app: &AppHandle, stream: UnixStream) {
        let mut writer = match stream.try_clone() {
            Ok(w) => w,
            Err(_) => return,
        };
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { return };
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(req) => handle(app, &req).unwrap_or_else(|e| json!({ "ok": false, "error": e })),
                Err(e) => json!({ "ok": false, "error": format!("bad request: {e}") }),
            };
            if writeln!(writer, "{reply}").is_err() {
                return;
            }
        }
    }

    fn handle(app: &AppHandle, req: &Value) -> Result<Value, String> {
        let cmd = req["cmd"].as_str().ok_or("missing cmd")?;
        if cmd == "windows" {
            return Ok(windows(app));
        }
        if cmd == "effects" {
            let mut log = EFFECTS.lock().unwrap_or_else(|e| e.into_inner());
            let list: Vec<Value> = log.iter().map(|(kind, detail)| json!({ "kind": kind, "detail": detail })).collect();
            if req["clear"].as_bool() == Some(true) {
                log.clear();
            }
            return Ok(json!({ "ok": true, "effects": list }));
        }
        if cmd == "pasteboard" {
            return pasteboard_change_count();
        }
        if cmd == "quit" {
            app.exit(0);
            return Ok(json!({ "ok": true }));
        }
        let label = req["window"].as_str().unwrap_or("main");
        let win = app.get_webview_window(label).ok_or_else(|| format!("no window {label:?}"))?;
        let num = |k: &str| req[k].as_f64().ok_or_else(|| format!("missing {k}"));
        let pair = |k: &str| -> Result<(f64, f64), String> {
            match req[k].as_array().map(|a| (a.first().and_then(Value::as_f64), a.get(1).and_then(Value::as_f64))) {
                Some((Some(x), Some(y))) => Ok((x, y)),
                _ => Err(format!("missing {k}: [x, y]")),
            }
        };
        match cmd {
            "snap" => {
                let path = req["path"].as_str().ok_or("missing path")?.to_string();
                let rect = match req["rect"].as_array() {
                    Some(r) if r.len() == 4 => {
                        let v: Vec<f64> = r.iter().filter_map(Value::as_f64).collect();
                        (v.len() == 4).then(|| Rect { origin: Point { x: v[0], y: v[1] }, size: Size { width: v[2], height: v[3] } })
                    }
                    _ => None,
                };
                snap(&win, path, req["width"].as_f64(), rect)
            }
            "scroll" => scroll(&win, num("x")?, num("y")?, num("dy")?),
            "drag" => drag(&win, pair("from")?, pair("to")?, req["steps"].as_u64().unwrap_or(8).max(1) as usize),
            "simhover" => simulate_moves(&win, req["points"].as_array().ok_or("missing points")?.iter().map(|p| {
                let a = p.as_array().ok_or("a point is [x, y]")?;
                match (a.first().and_then(Value::as_f64), a.get(1).and_then(Value::as_f64)) {
                    (Some(x), Some(y)) => Ok((x, y)),
                    _ => Err("a point is [x, y]".to_string()),
                }
            }).collect::<Result<Vec<_>, _>>()?),
            "unhover" => unhover(&win),
            "compose" => {
                let steps: Vec<String> =
                    req["steps"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default();
                compose(&win, steps, req["text"].as_str().ok_or("missing text")?.to_string())
            }
            "clipboard" => clipboard(&win, req["clear"].as_bool() == Some(true)),
            "eval" => eval(&win, req["js"].as_str().ok_or("missing js")?.to_string()),
            "click" => {
                let count = req["count"].as_u64().unwrap_or(1).max(1) as isize;
                let right = req["button"].as_str() == Some("right");
                let mods: Vec<&str> =
                    req["mods"].as_array().map(|a| a.iter().filter_map(|m| m.as_str()).collect()).unwrap_or_default();
                mouse(&win, num("x")?, num("y")?, Some(count), right, modifier_flags(&mods)?)
            }
            "hover" => mouse(&win, num("x")?, num("y")?, None, false, 0),
            "key" => {
                let key = req["key"].as_str().ok_or("missing key")?;
                let mods: Vec<&str> =
                    req["mods"].as_array().map(|a| a.iter().filter_map(|m| m.as_str()).collect()).unwrap_or_default();
                let (chars, code) = key_spec(key)?;
                let flags = modifier_flags(&mods)?;
                if flags & (CMD | CTRL) == 0 {
                    return keys(&win, vec![(chars, code)], flags);
                }
                eval(&win, "window.__cmAgentLastKey = null".into())?;
                MENU_ACTED.store(false, Ordering::SeqCst);
                keys(&win, vec![(chars.clone(), code)], flags)?;
                let prevented = eval(&win, "return !!window.__cmAgentLastKey?.defaultPrevented".into())?;
                if prevented["value"].as_bool() == Some(true) || MENU_ACTED.load(Ordering::SeqCst) {
                    return Ok(json!({ "ok": true }));
                }
                let reply = menu_equivalent(&win, chars, flags)?;
                match reply["refused"].as_str() {
                    Some("copy:") => eval(&win, "return window.__cmAgentCutCopy('copy', '⌘C')".into()),
                    Some("cut:") => eval(&win, "return window.__cmAgentCutCopy('cut', '⌘X')".into()),
                    Some(_) => Err("the agent copy never reads the system pasteboard: paste with scripts/ui paste".into()),
                    None => Ok(reply),
                }
            }
            "type" => {
                let text = req["text"].as_str().ok_or("missing text")?;
                let strokes = text
                    .chars()
                    .map(|c| match c {
                        '\n' => key_spec("Enter").unwrap(),
                        '\t' => key_spec("Tab").unwrap(),
                        c => (c.to_string(), 0),
                    })
                    .collect();
                keys(&win, strokes, 0)
            }
            "native" => native(&win),
            // The ghost never takes real focus, so send the event Tauri sends when the OS gives it.
            "focus" => {
                let focused = req["focused"].as_bool().unwrap_or(true);
                let event = if focused { "tauri://focus" } else { "tauri://blur" };
                let label = win.label().to_string();
                {
                    let mut at = FOCUSED.lock().unwrap_or_else(|e| e.into_inner());
                    if focused {
                        *at = Some(label.clone());
                    } else if at.as_deref() == Some(label.as_str()) {
                        *at = None;
                    }
                }
                // One window has focus at a time: focusing this one blurs the rest, as AppKit would.
                if focused {
                    for (other, w) in app.webview_windows() {
                        if other == label {
                            continue;
                        }
                        eval(&w, "try { sessionStorage.setItem('cmAgentFocused', '0'); } catch {}".into())?;
                        w.emit_filter("tauri://blur", (), |t| match t {
                            EventTarget::Window { label: l } | EventTarget::WebviewWindow { label: l } => *l == other,
                            _ => false,
                        })
                        .map_err(|e| e.to_string())?;
                    }
                }
                eval(&win, format!("try {{ sessionStorage.setItem('cmAgentFocused', '{}'); }} catch {{}}", if focused { 1 } else { 0 }))?;
                win.emit_filter(event, (), |t| match t {
                    EventTarget::Window { label: l } | EventTarget::WebviewWindow { label: l } => *l == label,
                    _ => false,
                })
                .map_err(|e| e.to_string())?;
                Ok(json!({ "ok": true }))
            }
            "resize" => {
                win.set_size(tauri::LogicalSize::new(num("width")?, num("height")?)).map_err(|e| e.to_string())?;
                Ok(json!({ "ok": true }))
            }
            other => Err(format!("unknown cmd {other:?}")),
        }
    }

    fn windows(app: &AppHandle) -> Value {
        let list: Vec<Value> = app
            .webview_windows()
            .iter()
            .map(|(label, w)| {
                let scale = w.scale_factor().unwrap_or(1.0);
                let size = w.inner_size().map(|s| s.to_logical::<f64>(scale)).ok();
                json!({
                    "label": label,
                    "url": w.url().map(|u| u.to_string()).ok(),
                    "width": size.map(|s| s.width),
                    "height": size.map(|s| s.height),
                    "scale": scale,
                })
            })
            .collect();
        json!({ "ok": true, "windows": list })
    }

    /// Runs `f` on the main thread with the window's NSWindow and WKWebView; `f` replies
    /// through the sender, possibly later from a WebKit completion handler.
    fn on_main(
        win: &WebviewWindow,
        f: impl FnOnce(*mut AnyObject, *mut AnyObject, mpsc::Sender<Result<Value, String>>) + Send + 'static,
    ) -> Result<Value, String> {
        let (tx, rx) = mpsc::channel();
        win.with_webview(move |pw| f(pw.ns_window() as *mut AnyObject, pw.inner() as *mut AnyObject, tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(TIMEOUT).map_err(|_| "timed out waiting for the webview".to_string())?
    }

    fn snap(win: &WebviewWindow, path: String, width: Option<f64>, rect: Option<Rect>) -> Result<Value, String> {
        on_main(win, move |_, wv, tx| unsafe {
            let config: Option<Retained<AnyObject>> = match AnyClass::get(c"WKSnapshotConfiguration") {
                Some(cls) => msg_send![msg_send![cls, alloc], init],
                None => None,
            };
            if let Some(c) = &config {
                // The default rect is the bounds, which run under the title bar, measured
                // from the page's origin: that leaves a blank strip the inset's height.
                let bounds: Rect = msg_send![wv, bounds];
                let insets: Insets = msg_send![wv, safeAreaInsets];
                let rect = rect.unwrap_or(Rect {
                    origin: Point { x: 0.0, y: 0.0 },
                    size: Size { width: bounds.size.width, height: bounds.size.height - insets.top },
                });
                let _: () = msg_send![&**c, setRect: rect];
                if let Some(w) = width {
                    let n: Retained<AnyObject> = msg_send![AnyClass::get(c"NSNumber").unwrap(), numberWithDouble: w];
                    let _: () = msg_send![&**c, setSnapshotWidth: &*n];
                }
            }
            let block = RcBlock::new(move |image: *mut AnyObject, error: *mut AnyObject| {
                let _ = tx.send(if image.is_null() {
                    Err(format!("snapshot failed: {}", describe(error)))
                } else {
                    write_png(image, &path)
                });
            });
            let config_ptr = config.as_deref().map_or(std::ptr::null(), |c| c as *const AnyObject);
            let _: () = msg_send![wv, takeSnapshotWithConfiguration: config_ptr, completionHandler: &*block];
        })
    }

    unsafe fn write_png(image: *mut AnyObject, path: &str) -> Result<Value, String> {
        let tiff: *mut AnyObject = msg_send![image, TIFFRepresentation];
        let rep: *mut AnyObject = msg_send![AnyClass::get(c"NSBitmapImageRep").unwrap(), imageRepWithData: tiff];
        if rep.is_null() {
            return Err("could not read the snapshot".into());
        }
        let props: *mut AnyObject = msg_send![AnyClass::get(c"NSDictionary").unwrap(), dictionary];
        // NSBitmapImageFileTypePNG
        let png: *mut AnyObject = msg_send![rep, representationUsingType: 4usize, properties: props];
        if png.is_null() {
            return Err("could not encode PNG".into());
        }
        let bytes: *const c_void = msg_send![png, bytes];
        let len: usize = msg_send![png, length];
        let data = std::slice::from_raw_parts(bytes as *const u8, len);
        std::fs::write(path, data).map_err(|e| format!("write {path}: {e}"))?;
        let w: isize = msg_send![rep, pixelsWide];
        let h: isize = msg_send![rep, pixelsHigh];
        Ok(json!({ "ok": true, "path": path, "width": w, "height": h }))
    }

    /// `js` is an async function body; its return value comes back JSON-encoded, and a
    /// throw comes back as the error.
    fn eval(win: &WebviewWindow, js: String) -> Result<Value, String> {
        let wrapped = format!(
            "try {{ const __v = await (async () => {{ {js}\n}})(); \
             return JSON.stringify({{ ok: true, value: __v === undefined ? null : __v }}); }} \
             catch (e) {{ return JSON.stringify({{ ok: false, error: String(e) + (e && e.stack ? \"\\n\" + e.stack : \"\") }}); }}"
        );
        on_main(win, move |_, wv, tx| unsafe {
            let source = nsstring(&wrapped);
            let args: *mut AnyObject = msg_send![AnyClass::get(c"NSDictionary").unwrap(), dictionary];
            let world: *mut AnyObject = msg_send![AnyClass::get(c"WKContentWorld").unwrap(), pageWorld];
            let block = RcBlock::new(move |result: *mut AnyObject, error: *mut AnyObject| {
                let reply = if result.is_null() {
                    Err(format!("eval failed: {}", describe(error)))
                } else {
                    let text = rust_string(result);
                    serde_json::from_str::<Value>(&text).map_err(|e| format!("bad eval result: {e}")).and_then(|v| {
                        if v["ok"].as_bool() == Some(true) {
                            Ok(v)
                        } else {
                            Err(v["error"].as_str().unwrap_or("eval threw").to_string())
                        }
                    })
                };
                let _ = tx.send(reply);
            });
            let _: () = msg_send![
                wv,
                callAsyncJavaScript: &*source,
                arguments: args,
                inFrame: std::ptr::null::<AnyObject>(),
                inContentWorld: world,
                completionHandler: &*block
            ];
        })
    }

    /// The window's AppKit state, for diagnosing a page that reads hidden.
    fn native(win: &WebviewWindow) -> Result<Value, String> {
        on_main(win, move |ns_window, wv, tx| unsafe {
            let visible: Bool = msg_send![ns_window, isVisible];
            let occlusion: usize = msg_send![ns_window, occlusionState];
            let alpha: f64 = msg_send![ns_window, alphaValue];
            let frame: Rect = msg_send![ns_window, frame];
            let on_space: Bool = msg_send![ns_window, isOnActiveSpace];
            let s: Sel = sel!(_setWindowOcclusionDetectionEnabled:);
            let private_switch: Bool = msg_send![wv, respondsToSelector: s];
            let insets: Insets = msg_send![wv, safeAreaInsets];
            let bounds: Rect = msg_send![wv, bounds];
            let flipped: Bool = msg_send![wv, isFlipped];
            // The web content process is launchd's child, not the app's: only WebKit can name it.
            let web: Sel = sel!(_webProcessIdentifier);
            let responds: Bool = msg_send![wv, respondsToSelector: web];
            let web_pid: Option<i32> = responds.as_bool().then(|| msg_send![wv, _webProcessIdentifier]);
            let _ = tx.send(Ok(json!({
                "webProcess": web_pid,
                "ok": true,
                "isVisible": visible.as_bool(),
                // NSWindowOcclusionStateVisible = 1 << 1
                "occlusionVisible": occlusion & 2 != 0,
                "alpha": alpha,
                "frame": [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height],
                "onActiveSpace": on_space.as_bool(),
                "occlusionSwitch": private_switch.as_bool(),
                "safeArea": [insets.top, insets.left, insets.bottom, insets.right],
                "bounds": [bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height],
                "flipped": flipped.as_bool(),
            })));
        })
    }

    /// CSS px → the event's point in window coordinates. The page starts below the
    /// title bar, which the webview reports as its top safe-area inset.
    unsafe fn window_point(wv: *mut AnyObject, x: f64, y: f64) -> Point {
        let bounds: Rect = msg_send![wv, bounds];
        let flipped: Bool = msg_send![wv, isFlipped];
        let insets: Insets = msg_send![wv, safeAreaInsets];
        let (x, y) = (x + insets.left, y + insets.top);
        let local = Point { x, y: if flipped.as_bool() { y } else { bounds.size.height - y } };
        msg_send![wv, convertPoint: local, toView: std::ptr::null::<AnyObject>()]
    }

    unsafe fn uptime() -> f64 {
        let info: *mut AnyObject = msg_send![AnyClass::get(c"NSProcessInfo").unwrap(), processInfo];
        msg_send![info, systemUptime]
    }

    /// `count` None moves the pointer only (hover); Some(n) clicks with clickCount n.
    fn mouse(win: &WebviewWindow, x: f64, y: f64, count: Option<isize>, right: bool, flags: usize) -> Result<Value, String> {
        on_main(win, move |ns_window, wv, tx| unsafe {
            let at = window_point(wv, x, y);
            let number: isize = msg_send![ns_window, windowNumber];
            let event = |kind: usize, clicks: isize| -> *mut AnyObject {
                msg_send![
                    AnyClass::get(c"NSEvent").unwrap(),
                    mouseEventWithType: kind,
                    location: at,
                    modifierFlags: flags,
                    timestamp: uptime(),
                    windowNumber: number,
                    context: std::ptr::null::<AnyObject>(),
                    eventNumber: 0isize,
                    clickCount: clicks,
                    pressure: 1.0f32
                ]
            };
            // NSEventTypeMouseMoved, LeftMouseDown/Up (1, 2), RightMouseDown/Up (3, 4)
            let _: () = msg_send![wv, mouseMoved: event(5, 0)];
            if let Some(n) = count {
                for i in 1..=n {
                    if right {
                        let _: () = msg_send![wv, rightMouseDown: event(3, i)];
                        let _: () = msg_send![wv, rightMouseUp: event(4, i)];
                    } else {
                        let _: () = msg_send![wv, mouseDown: event(1, i)];
                        let _: () = msg_send![wv, mouseUp: event(2, i)];
                    }
                }
            }
            reply_when_drained(wv, sel!(_doAfterProcessingAllPendingMouseEvents:), tx);
        })
    }

    /// Replies once the web process has handled the queued input, so the caller's next
    /// eval can't overtake it; WebKit sends input one event at a time, eval at once.
    unsafe fn reply_when_drained(wv: *mut AnyObject, drained: Sel, tx: mpsc::Sender<Result<Value, String>>) {
        let responds: Bool = msg_send![wv, respondsToSelector: drained];
        if !responds.as_bool() {
            let _ = tx.send(Ok(json!({ "ok": true })));
            return;
        }
        let block = RcBlock::new(move || {
            let _ = tx.send(Ok(json!({ "ok": true })));
        });
        let _: () = msg_send![wv, performSelector: drained, withObject: &*block as *const _ as *const AnyObject];
    }

    unsafe fn mouse_event(ns_window: *mut AnyObject, kind: usize, at: Point, clicks: isize) -> *mut AnyObject {
        let number: isize = msg_send![ns_window, windowNumber];
        msg_send![
            AnyClass::get(c"NSEvent").unwrap(),
            mouseEventWithType: kind,
            location: at,
            modifierFlags: 0usize,
            timestamp: uptime(),
            windowNumber: number,
            context: std::ptr::null::<AnyObject>(),
            eventNumber: 0isize,
            clickCount: clicks,
            pressure: if clicks > 0 { 1.0f32 } else { 0.0f32 }
        ]
    }

    /// Wheel events made as the hardware's are: a `CGEvent` turned into an `NSEvent`. Such an event has no window,
    /// so its location is the window point, given in the flipped global space the `CGEvent` keeps.
    fn scroll(win: &WebviewWindow, x: f64, y: f64, dy: f64) -> Result<Value, String> {
        on_main(win, move |_, wv, tx| unsafe {
            let at = window_point(wv, x, y);
            let screens: *mut AnyObject = msg_send![AnyClass::get(c"NSScreen").unwrap(), screens];
            let primary: *mut AnyObject = msg_send![screens, firstObject];
            if primary.is_null() {
                let _ = tx.send(Err("no screen to place a wheel event on".into()));
                return;
            }
            let frame: Rect = msg_send![primary, frame];
            // A positive wheel delta scrolls up; `dy` is how far down to go.
            let mut left = -dy;
            let mut sent = 0;
            while left.abs() >= 0.5 {
                let step = left.clamp(-120.0, 120.0).round();
                left -= step;
                // kCGScrollEventUnitPixel
                let cg = CGEventCreateScrollWheelEvent2(std::ptr::null(), 0, 1, step as i32, 0, 0);
                if cg.is_null() {
                    let _ = tx.send(Err("could not create a wheel event".into()));
                    return;
                }
                CGEventSetLocation(cg, Point { x: at.x, y: frame.size.height - at.y });
                let event: *mut AnyObject = msg_send![AnyClass::get(c"NSEvent").unwrap(), eventWithCGEvent: cg];
                CFRelease(cg);
                if event.is_null() {
                    let _ = tx.send(Err("could not make an NSEvent from the wheel event".into()));
                    return;
                }
                let _: () = msg_send![wv, scrollWheel: event];
                sent += 1;
            }
            let _ = tx.send(Ok(json!({ "ok": true, "events": sent })));
        })
    }

    fn drag(win: &WebviewWindow, from: (f64, f64), to: (f64, f64), steps: usize) -> Result<Value, String> {
        on_main(win, move |ns_window, wv, tx| unsafe {
            let at = |t: f64| window_point(wv, from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            // NSEventTypeLeftMouseDown, LeftMouseDragged, LeftMouseUp
            let _: () = msg_send![wv, mouseMoved: mouse_event(ns_window, 5, at(0.0), 0)];
            let _: () = msg_send![wv, mouseDown: mouse_event(ns_window, 1, at(0.0), 1)];
            for i in 1..=steps {
                let _: () = msg_send![wv, mouseDragged: mouse_event(ns_window, 6, at(i as f64 / steps as f64), 1)];
            }
            let _: () = msg_send![wv, mouseUp: mouse_event(ns_window, 2, at(1.0), 1)];
            reply_when_drained(wv, sel!(_doAfterProcessingAllPendingMouseEvents:), tx);
        })
    }

    /// The ghost window answers `isKeyWindow` with YES, so WebKit treats its page as active: an inactive page's
    /// mouse moves reach its scrollbars only, so hover could not work. AppKit's key window stays the user's.
    extern "C-unwind" fn is_key_window(_: *mut AnyObject, _: Sel) -> Bool {
        Bool::YES
    }

    /// On the window's own class, not a subclass: tao's event handling sends to the superclass of the window's
    /// class, which a subclass would make its own. Only agent-copy windows exist in this process.
    unsafe fn answer_key(ns_window: *mut AnyObject) {
        static DONE: std::sync::Once = std::sync::Once::new();
        DONE.call_once(|| {
            let cls = (*ns_window).class() as *const AnyClass as *mut AnyClass;
            let imp: objc2::runtime::Imp =
                std::mem::transmute(is_key_window as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool);
            let sel = sel!(isKeyWindow);
            if !objc2::ffi::class_addMethod(cls, sel, imp, c"B@:".as_ptr()).as_bool() {
                let method = objc2::ffi::class_getInstanceMethod(cls, sel);
                objc2::ffi::method_setImplementation(method as *mut _, imp);
            }
        });
    }

    /// Makes a window's page active once (by label, retried until the title bar's strip is laid out); WebKit then
    /// hit-tests at the user's real pointer, so a move into that strip follows at once.
    unsafe fn activate_once(label: &str, ns_window: *mut AnyObject, wv: *mut AnyObject) {
        static DONE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
        if done.iter().any(|l| l == label) {
            return;
        }
        let insets: Insets = msg_send![wv, safeAreaInsets];
        let responds: Bool = msg_send![wv, respondsToSelector: sel!(_simulateMouseMove:)];
        if insets.top < 2.0 || !responds.as_bool() {
            return;
        }
        done.push(label.to_string());
        answer_key(ns_window);
        let _: () = msg_send![wv, viewDidMoveToWindow];
        for x in [3.0, 1.0] {
            let at = window_point(wv, x, -insets.top / 2.0);
            let _: () = msg_send![wv, _simulateMouseMove: mouse_event(ns_window, 5, at, 0)];
        }
    }

    /// `points` as simulated pointer moves: WebKit's own test hook, which updates `:hover` and sends trusted enter
    /// and leave events. A move only counts when it goes somewhere new.
    unsafe fn simulate(ns_window: *mut AnyObject, wv: *mut AnyObject, points: Vec<Point>, tx: mpsc::Sender<Result<Value, String>>) {
        let hook = sel!(_simulateMouseMove:);
        let responds: Bool = msg_send![wv, respondsToSelector: hook];
        if !responds.as_bool() {
            let _ = tx.send(Err("this WebKit has no _simulateMouseMove:".into()));
            return;
        }
        for at in points {
            let _: () = msg_send![wv, _simulateMouseMove: mouse_event(ns_window, 5, at, 0)];
        }
        reply_when_drained(wv, sel!(_doAfterProcessingAllPendingMouseEvents:), tx);
    }

    fn simulate_moves(win: &WebviewWindow, points: Vec<(f64, f64)>) -> Result<Value, String> {
        on_main(win, move |ns_window, wv, tx| unsafe {
            let at = points.iter().map(|(x, y)| window_point(wv, *x, *y)).collect();
            simulate(ns_window, wv, at, tx);
        })
    }

    /// Takes the simulated pointer off every element: a move into the strip under the title bar, inside the view
    /// (WebKit drops its first responder's moves outside it) but above the page.
    fn unhover(win: &WebviewWindow) -> Result<Value, String> {
        on_main(win, move |ns_window, wv, tx| unsafe {
            let insets: Insets = msg_send![wv, safeAreaInsets];
            if insets.top < 2.0 {
                let _ = tx.send(Err("the page has no strip above it to move the pointer to".into()));
                return;
            }
            let strip = |x: f64| window_point(wv, x, -insets.top / 2.0);
            simulate(ns_window, wv, vec![strip(3.0), strip(1.0)], tx);
        })
    }

    /// Input-method typing: each step is the marked (composing) text, then `text` is committed.
    fn compose(win: &WebviewWindow, steps: Vec<String>, text: String) -> Result<Value, String> {
        on_main(win, move |_, wv, tx| unsafe {
            for step in &steps {
                let s = nsstring(step);
                let len = step.encode_utf16().count();
                let _: () = msg_send![wv, setMarkedText: &*s, selectedRange: Range { location: len, length: 0 }, replacementRange: NOT_FOUND];
            }
            let _: () = msg_send![wv, insertText: &*nsstring(&text), replacementRange: NOT_FOUND];
            reply_when_drained(wv, sel!(_doAfterProcessingAllPendingKeyEvents:), tx);
        })
    }

    /// The page's own clipboard writes and the app's (⌘C, ⌘X, Copy as image), oldest first.
    fn clipboard(win: &WebviewWindow, clear: bool) -> Result<Value, String> {
        let body = format!("const l = window.__cmAgentClipboard || []; const out = l.slice(); {} return out;", if clear { "l.length = 0;" } else { "" });
        let page = eval(win, body)?;
        let mut all: Vec<Value> = page["value"].as_array().cloned().unwrap_or_default();
        let mut native = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
        all.extend(native.iter().cloned());
        if clear {
            native.clear();
        }
        all.sort_by_key(|e| e["at"].as_u64().unwrap_or(0));
        Ok(json!({ "ok": true, "clipboard": all }))
    }

    fn pasteboard_change_count() -> Result<Value, String> {
        unsafe {
            let board: *mut AnyObject = msg_send![AnyClass::get(c"NSPasteboard").ok_or("no NSPasteboard")?, generalPasteboard];
            let count: isize = msg_send![board, changeCount];
            Ok(json!({ "ok": true, "changeCount": count }))
        }
    }

    fn keys(win: &WebviewWindow, strokes: Vec<(String, u16)>, flags: usize) -> Result<Value, String> {
        on_main(win, move |ns_window, wv, tx| unsafe {
            let number: isize = msg_send![ns_window, windowNumber];
            for (chars, code) in &strokes {
                let s = nsstring(chars);
                let typed = nsstring(&option_chars(chars, flags));
                let event = |kind: usize| -> *mut AnyObject {
                    msg_send![
                        AnyClass::get(c"NSEvent").unwrap(),
                        keyEventWithType: kind,
                        location: Point { x: 0.0, y: 0.0 },
                        modifierFlags: flags,
                        timestamp: uptime(),
                        windowNumber: number,
                        context: std::ptr::null::<AnyObject>(),
                        characters: &*typed,
                        charactersIgnoringModifiers: &*s,
                        isARepeat: Bool::NO,
                        keyCode: *code
                    ]
                };
                // NSEventTypeKeyDown, KeyUp
                let _: () = msg_send![wv, keyDown: event(10)];
                let _: () = msg_send![wv, keyUp: event(11)];
            }
            reply_when_drained(wv, sel!(_doAfterProcessingAllPendingKeyEvents:), tx);
        })
    }

    /// What ⌥ alone makes a digit key type on the ABC layout (¡, ™, …), as the keyboard sends it; anything else as given.
    fn option_chars(chars: &str, flags: usize) -> String {
        const SYMBOLS: [&str; 10] = ["º", "¡", "™", "£", "¢", "∞", "§", "¶", "•", "ª"];
        match chars.as_bytes() {
            [d @ b'0'..=b'9'] if flags == ALT => SYMBOLS[(d - b'0') as usize].into(),
            _ => chars.into(),
        }
    }

    /// A key name → (characters, macOS virtual key code). A single character types itself.
    fn key_spec(key: &str) -> Result<(String, u16), String> {
        let fkey = |c: u32| char::from_u32(c).unwrap().to_string();
        Ok(match key {
            "Enter" | "Return" => ("\r".into(), 36),
            "Tab" => ("\t".into(), 48),
            "Space" => (" ".into(), 49),
            "Backspace" => ("\u{7f}".into(), 51),
            "Escape" => ("\u{1b}".into(), 53),
            "Delete" => (fkey(0xF728), 117),
            "ArrowLeft" => (fkey(0xF702), 123),
            "ArrowRight" => (fkey(0xF703), 124),
            "ArrowDown" => (fkey(0xF701), 125),
            "ArrowUp" => (fkey(0xF700), 126),
            "Home" => (fkey(0xF729), 115),
            "End" => (fkey(0xF72B), 119),
            "PageUp" => (fkey(0xF72C), 116),
            "PageDown" => (fkey(0xF72D), 121),
            k if k.chars().count() == 1 => (k.to_lowercase(), letter_code(k.chars().next().unwrap())),
            other => return Err(format!("unknown key {other:?}")),
        })
    }

    /// ANSI virtual key codes for letters and digits, so `event.code` reads right for shortcuts.
    fn letter_code(c: char) -> u16 {
        const LETTERS: [u16; 26] =
            [0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6];
        const DIGITS: [u16; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
        match c.to_ascii_lowercase() {
            l @ 'a'..='z' => LETTERS[(l as u8 - b'a') as usize],
            d @ '0'..='9' => DIGITS[(d as u8 - b'0') as usize],
            ',' => 43,
            '.' => 47,
            '/' => 44,
            '[' => 33,
            ']' => 30,
            _ => 0,
        }
    }

    const SHIFT: usize = 1 << 17;
    const CTRL: usize = 1 << 18;
    const ALT: usize = 1 << 19;
    const CMD: usize = 1 << 20;

    fn modifier_flags(mods: &[&str]) -> Result<usize, String> {
        mods.iter().try_fold(0usize, |acc, m| {
            Ok(acc
                | match *m {
                    "shift" => SHIFT,
                    "ctrl" | "control" => CTRL,
                    "alt" | "opt" | "option" => ALT,
                    "cmd" | "meta" | "command" => CMD,
                    other => return Err(format!("unknown modifier {other:?}")),
                })
        })
    }

    /// Runs the menu item bound to a shortcut the page didn't consume, as AppKit does; a nil
    /// target means the webview, since a Prohibited app never has the key window AppKit uses.
    fn menu_equivalent(win: &WebviewWindow, chars: String, flags: usize) -> Result<Value, String> {
        on_main(win, move |_, wv, tx| unsafe {
            let app: *mut AnyObject = msg_send![AnyClass::get(c"NSApplication").unwrap(), sharedApplication];
            let menu: *mut AnyObject = msg_send![app, mainMenu];
            let Some(item) = find_menu_item(menu, &chars, flags) else {
                let _ = tx.send(Ok(json!({ "ok": true, "menu": null })));
                return;
            };
            let title = rust_string(msg_send![item, title]);
            let action: Option<Sel> = msg_send![item, action];
            let target: *mut AnyObject = msg_send![item, target];
            // The agent copy's clipboard is a recorder: these would reach the user's pasteboard.
            if let Some(name) = action.map(|a| a.name().to_string_lossy().into_owned()) {
                if super::enabled() && matches!(name.as_str(), "copy:" | "cut:" | "paste:") {
                    let _ = tx.send(Ok(json!({ "ok": true, "menu": title, "refused": name })));
                    return;
                }
            }
            if let Some(action) = action {
                let _: Bool = if target.is_null() {
                    msg_send![wv, tryToPerform: action, with: item]
                } else {
                    msg_send![app, sendAction: action, to: target, from: item]
                };
            }
            let _ = tx.send(Ok(json!({ "ok": true, "menu": title })));
        })
    }

    unsafe fn find_menu_item(menu: *mut AnyObject, chars: &str, flags: usize) -> Option<*mut AnyObject> {
        if menu.is_null() {
            return None;
        }
        let count: isize = msg_send![menu, numberOfItems];
        for i in 0..count {
            let item: *mut AnyObject = msg_send![menu, itemAtIndex: i];
            let submenu: *mut AnyObject = msg_send![item, submenu];
            if let Some(found) = find_menu_item(submenu, chars, flags) {
                return Some(found);
            }
            let key = rust_string(msg_send![item, keyEquivalent]);
            if key.is_empty() {
                continue;
            }
            let mut mask: usize = msg_send![item, keyEquivalentModifierMask];
            // An uppercase key equivalent ("Z" for Redo) implies Shift.
            if key.chars().any(|c| c.is_uppercase()) {
                mask |= SHIFT;
            }
            if key.to_lowercase() == chars && mask & (SHIFT | CTRL | ALT | CMD) == flags {
                return Some(item);
            }
        }
        None
    }

    unsafe fn nsstring(s: &str) -> Retained<AnyObject> {
        let cls = AnyClass::get(c"NSString").unwrap();
        let obj: Allocated<AnyObject> = msg_send![cls, alloc];
        // NSUTF8StringEncoding
        msg_send![obj, initWithBytes: s.as_ptr() as *const c_void, length: s.len(), encoding: 4usize]
    }

    unsafe fn rust_string(ns: *mut AnyObject) -> String {
        let utf8: *const std::ffi::c_char = msg_send![ns, UTF8String];
        if utf8.is_null() {
            return String::new();
        }
        CStr::from_ptr(utf8).to_string_lossy().into_owned()
    }

    unsafe fn describe(error: *mut AnyObject) -> String {
        if error.is_null() {
            return "unknown error".into();
        }
        let desc: *mut AnyObject = msg_send![error, localizedDescription];
        rust_string(desc)
    }
}
