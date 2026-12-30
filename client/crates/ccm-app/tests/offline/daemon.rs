//! Real bundled-helper startup, daemon and Rune input with only provider processes replaced by recorded traces.
#[path = "../../../ccm-core/tests/shared/append.rs"]
mod append;
mod ssh;
use crate::{
    local,
    support::{self, NEVER, Replay, Seed, Who, fixtures, replay},
};
use ccm_core::{Backend, MultiBackend, persist::ReturnedStore};
use ccm_domain::{SessionId, SessionState, backend::chat::ReturnedPrompt};
use ccm_ui::{
    WindowShell,
    state::State,
    state::{on_quit, quit_request},
};
use rune::{Env, Key, KeyEvent, QuitResponse, Runtime, Shell};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

struct Sandbox {
    dir: tempfile::TempDir,
    helper: PathBuf,
    ids: support::Ids,
}

fn held(_: &Path) -> Replay {
    Replay::new("claude-wire/turn-reply").hold("reply", "\"type\":\"result\"")
}
fn running(_: &Path) -> Replay {
    Replay::new("claude-wire/turn-interrupt-text")
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let helper = root.join("ccm");
        std::os::unix::fs::symlink(std::env::var_os("CCM_TEST_HELPER").expect("run client/scripts/app-tests.sh"), &helper).unwrap();
        std::fs::create_dir(root.join("home")).unwrap();
        let seed = Seed::FIXTURES.plays(&[
            (Who::Fixture("inbox/login"), held),
            (Who::Fixture("inbox/store"), running),
            (Who::Fixture("inbox/dark"), running),
        ]);
        let ids = support::lay(&seed, root, &mut Command::new(&helper));
        Self { dir, helper, ids }
    }
    fn id(&self, name: &str) -> SessionId {
        SessionId::new(&self.ids[name]).unwrap()
    }
    fn command(&self) -> Command {
        let root = self.dir.path();
        let mut cmd = local::helper(&root.join("ClaudeCodeManager"), false).unwrap();
        assert_eq!(cmd.get_program(), self.helper);
        cmd.env_clear().env("SHELL", "/bin/false").current_dir(root).env("PATH", format!("{}:/usr/bin:/bin", root.join("cli").display()));
        for (key, folder) in [
            ("HOME", "home"),
            ("CCM_ORCH_RUNTIME_DIR", "run"),
            ("CCM_ORCH_STATE_DIR", "state"),
            ("CLAUDE_CODE_MANAGER_CONFIG_DIR", "config"),
            ("CLAUDE_CONFIG_DIR", "claude"),
            ("CCM_AGY_HOME", "agy-home"),
            ("CODEX_HOME", "codex"),
            ("CCM_OPENCODE_HOME", "opencode"),
        ] {
            cmd.env(key, root.join(folder));
        }
        cmd
    }
    fn cli(&self, args: &[&str]) -> Value {
        let out = self.command().arg("session").args(args).arg("--json").output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn app(&self) -> (Arc<MultiBackend>, Runtime<WindowShell>) {
        let backend = Arc::new(local::attach(self.command(), self.dir.path().join("cache"), Default::default()).unwrap());
        let mut rt = ccm_ui::app(backend.clone()).headless_runtime((1280., 2000.), Env::new(true, 2.));
        until(&mut rt, |s| !s.rows().is_empty() && s.data().settings.is_some());
        (backend, rt)
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        self.terminate();
    }
}
impl Sandbox {
    fn terminate(&self) {
        let Some(index) =
            std::fs::read(self.dir.path().join("state/live.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            return;
        };
        if let Some(pid) = index["pid"].as_u64().and_then(|n| i32::try_from(n).ok()).filter(|p| *p > 1) {
            // SAFETY: the index belongs to the private TempDir of this test's daemon.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
}

fn until(rt: &mut Runtime<WindowShell>, ready: impl Fn(&State) -> bool) {
    assert!(
        ccm_core::timing::poll_until(NEVER, || {
            rt.frame(0.01);
            ready(rt.state.session())
        }),
        "UI did not settle: {:?}",
        rt.state.session().load_error()
    );
}
fn tap(rt: &mut Runtime<WindowShell>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(rt.double_click_interval + 0.01);
}
fn key(rt: &mut Runtime<WindowShell>, key: Key) {
    rt.key(KeyEvent::from(key));
    rt.frame(0.);
}
fn quit(rt: &mut Runtime<WindowShell>) {
    rt.update(|s, tx| assert_eq!(quit_request(s, tx), QuitResponse::Defer));
    rt.frame(0.);
}
fn finish(rt: &mut Runtime<WindowShell>) {
    assert_eq!(rt.shell_request, Some(Shell::Quit));
    rt.update(on_quit);
}
fn busy(rt: &mut Runtime<WindowShell>, id: &SessionId) {
    until(rt, |s| s.activity(id).is_some_and(|a| a.state == SessionState::Running));
}

#[test]
fn keep_detaches_and_the_reply_is_unread_on_relaunch() {
    let sandbox = Sandbox::new();
    let id = sandbox.id("inbox/login");
    let (first, mut rt) = sandbox.app();
    rt.update(|s, _| s.session_mut().save_settings(|settings| settings.theme = "light".into()));
    tap(&mut rt, &format!("session:{id}"));
    until(&mut rt, |s| s.active_id() == Some(&id) && !s.transcript_view().turns().is_empty());
    tap(&mut rt, "composer");
    key(&mut rt, Key::Text("Fix it without a retry.".into()));
    key(&mut rt, Key::Enter);
    busy(&mut rt, &id);
    let release = replay::at_hold(&sandbox.dir.path().join("cli/hold-reply"));
    quit(&mut rt);
    key(&mut rt, Key::Enter);
    finish(&mut rt);
    let list = sandbox.cli(&["ls"]);
    assert_eq!(list["sessions"][0]["state"], "running", "{list}");
    let row = rt.state.session().data().row(&id).unwrap();
    let time = fixtures::iso(first.now_ms() + 1000);
    let reply = serde_json::json!({"type":"assistant","sessionId":id,"cwd":row.cwd,"uuid":"aabbccdd-0000-4000-8000-000000000011","timestamp":time,"isSidechain":false,"message":{"id":"detached","role":"assistant","model":"m","content":[{"type":"text","text":"Finished while detached"}]}});
    append::append(Path::new(&row.file_path), &format!("{reply}\n"));
    drop(release);
    sandbox.cli(&["wait", id.as_str(), "--timeout", "10s"]);
    let (second, mut rt) = sandbox.app();
    assert_eq!(first.local().welcome().daemon_epoch, second.local().welcome().daemon_epoch);
    assert_eq!(rt.state.session().config().theme, "light", "desktop preferences survive a daemon attachment");
    let data = rt.state.session().data();
    assert!(data.unread(data.row(&id).unwrap()), "read the durable watermark before seeding the first list");
    let returned = ReturnedStore::new(sandbox.dir.path().join("config/returned.json"));
    returned.keep(&id, vec![ReturnedPrompt::from("recover me".to_owned())]).unwrap();
    tap(&mut rt, &format!("session:{id}"));
    until(&mut rt, |s| s.chat.draft.text == "recover me");
    second.local().ping().unwrap();
    assert!(returned.delivery(&id).unwrap().is_empty());
    assert_eq!(rt.state.shared().composer_doc().draft(id.as_str()), "recover me");
    second.stop_sessions(&[id]).unwrap();
    rt.update(on_quit);
}

#[test]
fn stop_and_quit_uses_the_confirmed_list_even_if_a_cli_session_starts_later() {
    let sandbox = Sandbox::new();
    let listed = sandbox.id("inbox/store");
    let later = sandbox.id("inbox/dark");
    let (backend, mut rt) = sandbox.app();
    rt.update(|s, tx| ccm_ui::state::open_url(s, &format!("ccm://session/{listed}"), tx));
    until(&mut rt, |s| s.active_id() == Some(&listed));
    sandbox.cli(&["send", listed.as_str(), "start one"]);
    busy(&mut rt, &listed);
    quit(&mut rt);
    sandbox.cli(&["send", later.as_str(), "start two"]);
    busy(&mut rt, &later);
    assert_eq!(rt.state.guard().unwrap().reason.running, [listed]);
    tap(&mut rt, "guard-stop");
    finish(&mut rt);
    let live: Value = serde_json::from_slice(&std::fs::read(sandbox.dir.path().join("state/live.json")).unwrap()).unwrap();
    assert_eq!(live["sessions"].as_array().unwrap().len(), 1, "{live}");
    assert_eq!(live["sessions"][0]["session"], later.as_str());
    assert!(backend.local().ping().is_err(), "quit must detach the UI");
    sandbox.cli(&["close", later.as_str()]);
}

#[test]
fn a_restarted_daemon_restores_the_open_view_and_window_without_relaunch() {
    let sandbox = Sandbox::new();
    let id = sandbox.id("inbox/store");
    let (backend, mut rt) = sandbox.app();
    tap(&mut rt, &format!("session:{id}"));
    until(&mut rt, |s| s.active_id() == Some(&id) && !s.transcript_view().turns().is_empty() && s.chat().is_some());
    let old = backend.local().welcome().daemon_epoch;
    let before = rt.state.session().transcript_view().version();
    let rev = rt.state.session().chat().unwrap().rev;
    sandbox.terminate();
    until(&mut rt, |s| {
        backend.local().welcome().daemon_epoch != old && s.transcript_view().version() > before && s.chat().is_some_and(|c| c.rev > rev)
    });
    assert_eq!(rt.state.session().active_id(), Some(&id));
    tap(&mut rt, "composer");
    key(&mut rt, Key::Text("after restart".into()));
    key(&mut rt, Key::Enter);
    busy(&mut rt, &id);
    backend.stop_sessions(&[id]).unwrap();
    rt.update(on_quit);
}
