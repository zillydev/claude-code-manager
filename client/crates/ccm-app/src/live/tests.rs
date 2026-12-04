use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use ccm_domain::backend::chat::{ChatEnvelope, ChatEvent, HostPhase};
use ccm_domain::{Provider, SessionId};

use super::*;

/// A fresh folder for one test, removed when it ends.
pub(super) struct Temp(pub(super) PathBuf);

impl Temp {
    pub(super) fn new(name: &str) -> Temp {
        Temp::at(std::env::temp_dir().join(format!("ccm-live-{}-{name}", std::process::id())))
    }

    pub(super) fn at(dir: PathBuf) -> Temp {
        fs::remove_dir_all(&dir).ok();
        mkdir(&dir);
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

pub(super) fn mkdir(dir: &Path) {
    fs::create_dir_all(dir).unwrap_or_else(|e| panic!("mkdir {}: {e}", dir.display()));
}

pub(super) fn id(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_scratch_root_lies_inside_the_temp_dir_or_target_and_outside_the_users_stores() {
    let places = scratch_places();
    let temp = Temp::new("root");
    let (home, cfg) = (temp.0.join("home"), temp.0.join("cfg"));
    let root = |dir: &Path| scratch_root(Some(dir.as_os_str()), &home, &cfg, &places);

    let ok = temp.0.join("ok");
    mkdir(&ok);
    assert_eq!(root(&ok), ok.canonicalize().map_err(|_| ROOT), "a temp dir child");
    let checkout = lane_guard::checkout().unwrap_or_else(|| panic!("this crate's checkout does not resolve"));
    let target = Temp::at(checkout.join("client/target/tmp").join(format!("ccm-live-{}-x", std::process::id())));
    assert!(root(&target.0).is_ok(), "a folder in this checkout's client/target");

    let library = home.join("Library/x");
    let refused = [library.clone(), home.join(".claude/x"), home.join(".gemini/x"), cfg.join("claude-code-manager/agents/claude/x")];
    for dir in &refused {
        mkdir(dir);
    }
    std::os::unix::fs::symlink(&library, temp.0.join("link")).unwrap_or_else(|e| panic!("symlink: {e}"));
    fs::write(temp.0.join("file"), "").unwrap_or_else(|e| panic!("write: {e}"));
    let also = [temp.0.join("link"), temp.0.join("missing"), temp.0.join("file"), std::env::temp_dir(), PathBuf::from("/usr")];
    for dir in refused.iter().chain(&also) {
        assert_eq!(root(dir), Err(ROOT), "{}", dir.display());
    }
    assert_eq!(root(Path::new("client/target/tmp")), Err(ROOT), "a relative path");
    assert_eq!(scratch_root(None, &home, &cfg, &places), Err(ROOT), "unset");
    assert_eq!(scratch_root(Some(OsStr::new("")), &home, &cfg, &places), Err(ROOT), "empty");
}

#[test]
fn each_followed_event_has_its_line() {
    let created = |provider| Event::SessionCreated { session: id("s1"), provider, cwd: "/lane/x".into(), branch: None };
    assert_eq!(live_line(&created(Provider::Claude)).as_deref(), Some("ccm-live: session claude s1"));
    assert_eq!(live_line(&created(Provider::Agy)).as_deref(), Some("ccm-live: session agy s1"));
    let rekeyed = Event::SessionRekeyed { from: id("s1"), to: id("s2") };
    assert_eq!(live_line(&rekeyed).as_deref(), Some("ccm-live: rekeyed s1 s2"));
    let forked = |made| Event::Forked { from: id("s1"), ask: 1, made };
    assert_eq!(live_line(&forked(Ok(id("s3")))).as_deref(), Some("ccm-live: forked s3"));
    assert_eq!(live_line(&forked(Err("no such message".into()))), None, "a failed fork made nothing");
    let live = ChatEnvelope { session: id("s1"), host: 1, seq: 1, event: ChatEvent::Phase { phase: HostPhase::Live } };
    assert_eq!(live_line(&Event::Chat(live)), None, "a group line needs the pgid");
    assert_eq!(live_line(&Event::Warnings(Vec::new())), None);
    assert_eq!(group_line(4242, &id("s1")), "ccm-live: group 4242 s1");
    assert_eq!(SHUT_DOWN, "ccm-live: shut down");
}

#[test]
fn a_live_run_needs_a_headless_realtime_run() {
    assert_eq!(live_lanes().err().as_deref(), Some(REALTIME));
}
