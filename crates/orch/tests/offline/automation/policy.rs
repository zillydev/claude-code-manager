use super::*;
use std::time::Duration;

#[test]
fn reservation_blocks_manual_and_scheduled_claims_and_overlap_replaces_only_after_exit() {
    let mut site = Site::new(
        "echo \"$CCM_AUTOMATION_RUN_ID\" >> starts\nexec /bin/sleep 90",
        "[[schedule]]\ncron='* * * * *'\ntimezone='UTC'\n[policy]\noverlap='cancel_previous'",
    );
    let clock = Arc::new(VirtualClock::new());
    site.clock = clock.clone();
    site.start(None);
    let lease = client::reserve_workspace(&site.cfg, site.id.to_string(), None).unwrap();
    for action in [
        Action::Enable { id: site.id },
        Action::Run {
            id: site.id,
            slot: None,
        },
    ] {
        assert!(
            matches!(site.one(Request::Automation(action)),Response::Error{message,..} if message.contains("reserved"))
        );
    }
    site.db.enable(site.id, 0).unwrap();
    clock.advance_wall(60_000);
    site.cli(&["doctor"]);
    assert!(site.state().active.is_none());
    drop(lease);
    assert!(poll_until(NEVER, || {
        clock.advance(300);
        site.cwd.join("starts").is_file()
    }));
    let first = site.state().active.unwrap().run_id;
    let f = site.running(first, 1);
    let m = Files::read::<Marker>(&f.marker).unwrap().unwrap();
    assert!(client::reserve_workspace(&site.cfg, site.id.to_string(), None).is_err());
    clock.advance_wall(60_000);
    assert!(poll_until(NEVER, || {
        clock.advance(300);
        fs::read_to_string(site.cwd.join("starts"))
            .unwrap()
            .lines()
            .count()
            == 2
    }));
    assert!(!m.group_alive());
    let second = site.state().active.unwrap().run_id;
    assert_ne!(first, second);
    assert!(
        site.db
            .history(site.id)
            .entries()
            .unwrap()
            .iter()
            .any(|e| e.run_id == first && e.outcome == Some(Outcome::Canceled))
    );
    site.cli(&["pause"]);
    site.cli(&["cancel", &second.to_string()]);
    assert!(poll_until(NEVER, || {
        clock.advance(300);
        site.state().active.is_none()
    }));
}

#[test]
fn cancellation_recovers_a_stopped_supervisor_and_leaves_no_live_group() {
    let mut site = Site::new("exec /bin/sleep 90", "[policy]\nretries=1");
    site.start(None);
    let run = site.run();
    let f = site.running(run, 1);
    let marker = Files::read::<Marker>(&f.marker).unwrap().unwrap();
    assert!(marker.supervisor.alive());
    // SAFETY: this site's attempt marker identifies its own helper by PID and start time.
    assert_eq!(
        unsafe { libc::kill(marker.supervisor.pid, libc::SIGSTOP) },
        0
    );
    site.cli(&["cancel", &run.to_string()]);
    site.until(|r| r.active.is_none());
    assert!(!marker.group_alive());
    assert!(!marker.supervisor.alive());
    assert_eq!(site.cli(&["runs"])[0]["outcome"], "canceled");
}

#[test]
fn a_history_that_cannot_be_written_never_holds_up_a_cancel() {
    use claude_code_manager_core::automations::{history::Entry, plan::Slot};
    let mut site = Site::new("exec /bin/sleep 90", "");
    site.start(None);
    let run = site.run();
    let files = site.running(run, 1);
    site.until(|r| {
        r.active
            .as_ref()
            .is_some_and(|a| a.extra.contains_key("started_at"))
    });
    let history = site.db.history(site.id);
    let held = fs::read_to_string(history.path()).unwrap();
    fs::write(history.path(), format!("{held}not a row\n")).unwrap();
    let missed = Uuid::now_v7();
    site.db
        .transition(site.id, |r| {
            let slot = Slot::new(site.id, r.generation, 60_000, None);
            r.unwritten
                .push(Entry::unrun(missed, slot, Outcome::Missed, 60_000));
            Ok(())
        })
        .unwrap();
    site.cli(&["cancel", &run.to_string()]);
    let ended = poll_until(NEVER, || !files.held().unwrap());
    let kept = site.state().unwritten;
    // Restored before any assertion, so a failure still leaves a run that can be cleaned up.
    fs::write(history.path(), held).unwrap();
    assert!(ended, "the supervisor never heard of the cancel");
    assert_eq!(kept.iter().map(|e| e.run_id).collect::<Vec<_>>(), [missed]);
    site.until(|r| r.unwritten.is_empty() && r.active.is_none());
    let rows = history.entries().unwrap();
    let landed: Vec<_> = rows.iter().filter(|e| e.run_id == missed).collect();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].outcome, Some(Outcome::Missed));
}

#[test]
fn lost_supervisor_after_quiet_does_not_count_as_success() {
    let mut site = Site::new(
        "ccm automation report --quiet --summary ready\nexec /bin/sleep 90",
        "",
    );
    site.start(None);
    let run = site.run();
    site.until(|r| r.active.as_ref().is_some_and(|a| !a.reports.is_empty()));
    let f = site.files(run, 1);
    let marker = Files::read::<Marker>(&f.marker).unwrap().unwrap();
    marker.supervisor.kill();
    site.until(|r| r.active.is_none());
    assert!(!marker.group_alive());
    assert!(site.state().last_success_at.is_none());
    let row = site.cli(&["runs"]);
    assert_eq!(row[0]["reason"], "supervisor lost");
    assert_eq!(row[0]["outcome"], "failed");
}

#[test]
fn an_unreachable_socket_with_a_held_lock_never_relaunches_the_attempt() {
    let mut site = Site::new("echo once >> count\nexec /bin/sleep 90", "");
    site.start(None);
    let run = site.run();
    let f = site.running(run, 1);
    let away = f.socket.with_extension("away");
    fs::rename(&f.socket, &away).unwrap();
    site.reload();
    assert!(f.held().unwrap());
    assert!(!poll_until(Duration::from_millis(550), || site
        .state()
        .active
        .is_none()));
    fs::rename(away, &f.socket).unwrap();
    site.cli(&["cancel", &run.to_string()]);
    site.until(|r| r.active.is_none());
    assert_eq!(
        fs::read_to_string(site.cwd.join("count")).unwrap(),
        "once\n"
    );
}

#[test]
fn cancellation_during_backoff_supersedes_the_failed_attempt_in_history() {
    let mut site = Site::new(
        "echo failed >&2; exit 9",
        "[policy]\nretries=1\nretry_delay='1h'",
    );
    site.start(None);
    let id = site.run();
    site.until(|r| {
        r.active
            .as_ref()
            .is_some_and(|a| a.phase == Phase::RetryWait)
    });
    site.cli(&["cancel", &id.to_string()]);
    site.until(|r| r.active.is_none());
    let last = site.cli(&["runs", "--limit", "1"]);
    assert_eq!(last[0]["outcome"], "canceled", "{last:?}");
    let log = site.cli(&["logs", &id.to_string(), "--attempt", "1"]);
    assert!(log["log"].as_str().unwrap().contains("stderr failed"));
}

#[test]
fn a_wait_times_out_during_an_outage_without_replaying_the_command() {
    use claude_code_manager_orch::protocol::WaitSpec;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;
    let site = Site::new("exit 0", "");
    site.cfg.prepare_runtime().unwrap();
    let server = UnixListener::bind(site.cfg.socket()).unwrap();
    let request = Request::Wait(WaitSpec {
        until_done: true,
        timeout_ms: Some(80),
        sessions: vec!["a".into()],
        ..Default::default()
    });
    let mut replies = client::request(&site.cfg, &request, None).unwrap();
    let (peer, _) = server.accept().unwrap();
    drop(server);
    BufReader::new(peer).read_line(&mut String::new()).unwrap();
    assert!(matches!(replies.next(),Some(Ok(Response::Waited(w))) if w.code==124));
    assert!(replies.next().is_none());
}

#[test]
fn manual_cancel_previous_runs_the_acknowledged_id_and_slot_while_paused() {
    let mut site = Site::new(
        "echo \"$CCM_AUTOMATION_RUN_ID $CCM_AUTOMATION_SLOT\" >> starts\nexec /bin/sleep 90",
        "[policy]\noverlap='cancel_previous'",
    );
    site.start(None);
    let first = site.run();
    let files = site.running(first, 1);
    let marker = Files::read::<Marker>(&files.marker).unwrap().unwrap();
    let starts = site.cwd.join("starts");
    assert!(poll_until(NEVER, || fs::read_to_string(&starts)
        .is_ok_and(|s| s.contains("east"))));
    let next = site.cli(&["run", "--slot", "west"]);
    let second: Uuid = next["run_id"].as_str().unwrap().parse().unwrap();
    assert_ne!(first, second);
    site.running(second, 1);
    assert!(
        !marker.group_alive(),
        "teardown must complete before replacement"
    );
    assert!(!site.state().enabled);
    assert!(poll_until(NEVER, || fs::read_to_string(&starts)
        .unwrap()
        .contains("west")));
    assert_eq!(
        fs::read_to_string(starts).unwrap(),
        format!("{first} east\n{second} west\n")
    );
    assert!(
        site.db
            .history(site.id)
            .entries()
            .unwrap()
            .iter()
            .any(|row| row.run_id == first && row.outcome == Some(Outcome::Canceled))
    );
    site.cli(&["cancel", &second.to_string()]);
    site.until(|r| r.active.is_none());
}
