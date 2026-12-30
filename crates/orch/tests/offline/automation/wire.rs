use super::*;
use claude_code_manager_orch::protocol::{AnswerSpec, Envelope, LINE_MAX, WaitSpec};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener},
};

#[test]
fn launch_script_asks_through_a_real_shim_and_waits_across_reload() {
    let mut site = Site::new(
        r#"set -eu
id=$(ccm session spawn --provider claude --parent owner ask)
echo "$id" > session
ccm session wait "$id" --until-done --timeout 30s
ccm automation report --summary answered --quiet
"#,
        "",
    );
    let cli = site._dir.path().join("bin/claude");
    let code = include_str!("../../../../cli/tests/live/stand_in_claude.py");
    fs::write(&cli, format!("#!/usr/bin/python3 -I\n{code}")).unwrap();
    fs::set_permissions(cli, fs::Permissions::from_mode(0o700)).unwrap();
    let owners = site.cfg.claude_root.join("projects/-owner");
    fs::create_dir_all(&owners).unwrap();
    fs::write(owners.join("owner.jsonl"), "").unwrap();
    site.start(None);
    let run = site.run();
    let files = site.running(run, 1);
    site.until(|r| r.active.as_ref().is_some_and(|a| a.phase == Phase::Waiting));
    let session = site.state().active.unwrap().sessions[0].session.clone();
    assert!(poll_until(NEVER, || site.cwd.join("session").is_file()));
    site.reload();
    let Response::Listing(list) = site.one(Request::Ls(Default::default())) else {
        panic!()
    };
    assert_eq!(list.sessions[0].parent.as_deref(), Some("owner"));
    let Response::Waited(report) = site.one(crate::wait(&[&session])) else {
        panic!()
    };
    let request = report.sessions[0].card.as_ref().unwrap().request.clone();
    assert!(matches!(
        files.attach(&site.attempt(run, 1)).unwrap().1,
        RunResponse::Hello { parked: true, .. }
    ));
    assert!(matches!(
        site.one(Request::Answer {
            session: session.clone(),
            request,
            answer: AnswerSpec::Allow
        }),
        Response::Answered { .. }
    ));
    site.until(|r| r.active.is_none());
    let row = site.cli(&["runs"]);
    assert_eq!(
        row[0]["outcome"],
        "quiet",
        "{row:?} {:?}",
        site.cli(&["logs", &run.to_string()])
    );
    assert_eq!(row[0]["reports"][0]["summary"], "answered");
    site.one(Request::Close {
        sessions: vec![session],
        all: false,
    });
}

#[test]
fn only_the_scheduler_lock_owner_may_enable_or_claim() {
    let mut site = Site::new("exit 0", "");
    let lock = fs::File::create(site.cfg.config_dir.join("automations/scheduler.lock")).unwrap();
    lock.lock().unwrap();
    site.start(None);
    assert_eq!(site.cli(&["doctor"])["owner"], false);
    for action in [
        Action::Enable { id: site.id },
        Action::Run {
            id: site.id,
            slot: None,
        },
    ] {
        assert!(
            matches!(site.one(Request::Automation(action)),Response::Error{message,..} if message.contains("ccm daemon install"))
        );
    }
    assert!(!site.state().enabled);
    assert!(site.cli(&["runs"]).as_array().unwrap().is_empty());
}

#[test]
fn v2_peer_rejects_linked_spawn_and_terminal_wait_on_the_request_itself() {
    let site = Site::new("exit 0", "");
    site.cfg.prepare_runtime().unwrap();
    let listener = UnixListener::bind(site.cfg.socket()).unwrap();
    let peer = std::thread::spawn(move || {
        for minimum in [3, 3, 1] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let envelope: Envelope = serde_json::from_str(&line).unwrap();
            assert_eq!(
                (envelope.protocol_min, envelope.protocol_max),
                (minimum, LINE_MAX)
            );
            writeln!(
                stream,
                "{}",
                serde_json::to_string(&Response::error("peer requires v2")).unwrap()
            )
            .unwrap();
        }
    });
    for request in [
        Request::Spawn {
            provider: ccm_domain::Provider::Claude,
            automation: Some(site.attempt(Uuid::now_v7(), 1)),
            cwd: site.cwd.display().to_string(),
            prompt: "spawn".into(),
            parent: None,
            model: None,
            effort: None,
        },
        Request::Wait(WaitSpec {
            until_done: true,
            ..Default::default()
        }),
        crate::wait(&["a"]),
    ] {
        assert!(matches!(site.one(request), Response::Error { .. }));
    }
    peer.join().unwrap();
}

#[test]
fn failed_exit_beats_quiet_and_attention_is_per_run_and_key() {
    let mut site = Site::new(
        r#"set -eu
ccm automation report --attention --key same --summary "notice"
ccm automation report --quiet --summary "ok"
if [ -f fail ]; then exit 7; fi
"#,
        "[policy]\nstale_after='1m'",
    );
    site.start(None);
    for _ in 0..2 {
        site.run();
        site.until(|r| r.active.is_none());
    }
    let first = site.state().unresolved[0].run_id;
    assert_eq!(site.state().unresolved.len(), 1);
    fs::write(site.cwd.join("fail"), "").unwrap();
    site.run();
    site.until(|r| r.active.is_none());
    assert_eq!(site.state().unresolved.len(), 2);
    fs::remove_file(site.cwd.join("fail")).unwrap();
    site.run();
    site.until(|r| r.active.is_none());
    assert_eq!(site.state().unresolved.len(), 1);
    site.db
        .transition(site.id, |r| {
            r.resolve_finding(first);
            Ok(())
        })
        .unwrap();
    site.run();
    site.until(|r| r.active.is_none());
    assert!(site.state().unresolved.is_empty());
    site.cli(&["enable"]);
    let record = site.state();
    let enabled = record.last_enabled_at.unwrap();
    assert!(!record.stale(enabled + 59_999));
    assert!(record.stale(enabled + 60_000));
    site.cli(&["pause"]);
    assert!(!site.state().stale(enabled + 60_000));
}

#[test]
fn question_first_asked_while_detached_parks_on_recovery() {
    let mut site = Site::new(
        r#"set -eu
ccm session spawn --provider claude ask > session
while [ ! -f finish ]; do /bin/sleep 0.05; done
"#,
        "",
    );
    let cli = site._dir.path().join("bin/claude");
    let code=include_str!("../../../../cli/tests/live/stand_in_claude.py").replace(
        "elif text == \"ask\":",
        "elif text == \"ask\":\n            import time\n            while not Path('ask-now').exists(): time.sleep(0.02)"
    ).replace("asked = uid","asked = uid\n            Path('asked').touch()");
    fs::write(&cli, format!("#!/usr/bin/python3 -I\n{code}")).unwrap();
    fs::set_permissions(cli, fs::Permissions::from_mode(0o700)).unwrap();
    site.start(None);
    let run = site.run();
    let files = site.running(run, 1);
    assert!(poll_until(NEVER, || fs::read_to_string(
        site.cwd.join("session")
    )
    .is_ok_and(|s| !s.trim().is_empty())));
    let session = fs::read_to_string(site.cwd.join("session"))
        .unwrap()
        .trim()
        .to_owned();
    assert_eq!(site.one(Request::Reload), Response::Reloading);
    site.handle.take().unwrap().join().unwrap();
    fs::write(site.cwd.join("ask-now"), "").unwrap();
    assert!(poll_until(NEVER, || site.cwd.join("asked").exists()));
    site.start(None);
    site.until(|r| r.active.as_ref().is_some_and(|a| a.phase == Phase::Waiting));
    assert!(matches!(
        files.attach(&site.attempt(run, 1)).unwrap().1,
        RunResponse::Hello { parked: true, .. }
    ));
    site.cli(&["cancel", &run.to_string()]);
    site.until(|r| r.active.is_none());
    assert!(
        claude_code_manager_orch::lock::sessions(&site.cfg)
            .holder(&session)
            .is_none()
    );
}
