use std::os::unix::process::CommandExt;
use std::process::Child;

use tempfile::TempDir;

use super::*;

fn script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// An `opencode` that only prints its environment, laid out in a folder with a quote in its name.
fn laid_out() -> (TempDir, Installed) {
    let dir = TempDir::new().unwrap();
    let root = dir.path().canonicalize().unwrap().join("it's here");
    std::fs::create_dir_all(root.join("bin")).unwrap();
    script(&root.join("program"), "/usr/bin/env; echo \"args $*\"");
    let installed = Installed::new(&root.join("program"), &root.join("oc"), &root.join("bin"), Some(&json!({ "username": "me" }))).unwrap();
    (dir, installed)
}

/// Killed when dropped, in a test that fails too.
struct Program(Child);

impl Program {
    /// It closes its files a moment before it is gone.
    fn ended(&mut self) -> bool {
        until(Duration::from_secs(10), || self.0.try_wait().unwrap().is_some())
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

/// A program called `name` that has the database open, and does `body` first.
fn program(installed: &Installed, name: &str, body: &str) -> Program {
    let db = &installed.home.db;
    std::fs::write(db, "").unwrap();
    let line = format!("{body}\nexec 3<{}; echo up; while :; do read _; done", quoted(db.display()));
    let mut command = Command::new("/bin/sh");
    command.arg0(format!("/opt/bin/{name}")).args(["-c", &line]).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut up = [0; 3];
    child.stdout.as_mut().unwrap().read_exact(&mut up).unwrap();
    Program(child)
}

#[test]
fn the_launcher_moves_what_ccm_leaves_and_keeps_what_it_says() {
    let (_dir, installed) = laid_out();
    let at = |name: &str| installed.dir.join(name).display().to_string();
    let mut run = Command::new(&installed.launcher);
    run.args(["service", "a b"]).env("HOME", "/users/own").env("XDG_CONFIG_HOME", "/users/own/config").env("XDG_DATA_HOME", "/ccm/says");
    let out = String::from_utf8(run.output().unwrap().stdout).unwrap();
    for (key, value) in [("HOME", at("home")), ("XDG_CONFIG_HOME", at("config")), ("XDG_CACHE_HOME", at("cache")), ("XDG_DATA_HOME", "/ccm/says".into())] {
        assert!(out.lines().any(|line| line == format!("{key}={value}")), "{key}: {out}");
    }
    assert!(out.contains("OPENCODE_DISABLE_AUTOUPDATE=1") && out.contains("args service a b"), "{out}");
    let settings = std::fs::read_to_string(installed.home.config.join("opencode.json")).unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    assert_eq!((&settings["username"], &settings["model"]), (&json!("me"), &json!("stub/m")));
}

/// A private server has no state file, and a stopped service's is gone before it is.
#[test]
fn every_opencode_on_its_folders_ends_with_it_and_nothing_else_does() {
    let (_dir, installed) = laid_out();
    let mut server = program(&installed, "opencode", "");
    let mut other = program(&installed, "sqlite3", "");
    drop(installed);
    assert!(server.ended());
    assert!(other.0.try_wait().unwrap().is_none());
}

#[test]
fn one_that_tidies_up_for_long_is_told_twice_and_one_that_does_not_listen_is_killed() {
    let (_dir, installed) = laid_out();
    let soon = Duration::from_millis(300);
    let mut slow = program(&installed, "opencode", "trap 'trap - TERM' TERM");
    assert_eq!(installed.end(soon), Ok(()));
    assert!(slow.ended());
    let mut deaf = program(&installed, "opencode", "trap '' TERM");
    let named = installed.end(soon).unwrap_err();
    assert!(named.contains(&format!("{} /opt/bin/opencode", deaf.0.id())), "{named}");
    assert!(deaf.ended());
}
