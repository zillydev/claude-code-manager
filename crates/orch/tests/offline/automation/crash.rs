use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    process::{Child, Stdio},
};

#[test]
fn process() {
    let Ok(value) = std::env::var("CCM_TEST_SCHEDULER") else {
        return;
    };
    let (cfg, env): (OrchConfig, Vec<(String, String)>) = serde_json::from_str(&value).unwrap();
    let harness = scheduler::Sandbox {
        controlled: true,
        full_wake: Arc::new(|| true),
        env,
    };
    daemon::start_isolated(cfg, Arc::new(SystemClock::new()), None, harness)
        .unwrap()
        .join()
        .unwrap();
}

struct ChildDaemon(Child);
impl Drop for ChildDaemon {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

fn start(site: &Site) -> ChildDaemon {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "automation::crash::process", "--nocapture"])
        .env_clear()
        .envs(site.env())
        .env(
            "CCM_TEST_SCHEDULER",
            serde_json::to_string(&(&site.cfg, site.env())).unwrap(),
        )
        .current_dir(&site.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let guard = ChildDaemon(child);
    assert!(poll_until(NEVER, || client::running(&site.cfg).unwrap()));
    guard
}

fn crash_at(stage: &str, kill_supervisor: bool) {
    let site = Site::new(
        "echo start >> starts\nccm automation report --summary done --quiet || :\nexit 0",
        "",
    );
    site.cfg.prepare_runtime().unwrap();
    let socket = site.cfg.runtime_dir.join("test.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let daemon = start(&site);
    let _caller = client::request(
        &site.cfg,
        &Request::Automation(Action::Run {
            id: site.id,
            slot: None,
        }),
        None,
    )
    .unwrap();
    let mut stopped = false;
    assert!(
        poll_until(NEVER, || {
            let Ok((mut stream, _)) = listener.accept() else {
                return false;
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(NEVER)).unwrap();
            let mut message = String::new();
            BufReader::new(&stream).read_line(&mut message).unwrap();
            let (step, pid) = message.trim().split_once(' ').unwrap();
            if step != stage {
                stream.write_all(b".").ok();
                return false;
            }
            fs::remove_file(&socket).unwrap();
            if kill_supervisor {
                let pid = pid.parse::<i32>().unwrap();
                assert!(pid > 1 && pid as u32 != daemon.0.id());
                // SAFETY: the isolated supervisor identifies itself over the private checkpoint socket.
                assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
            } else {
                let pid = daemon.0.id() as i32;
                // SAFETY: only the daemon child started by this test receives the signal.
                assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
                stopped = true;
            }
            true
        }),
        "{stage} never reached"
    );
    let _daemon = if stopped {
        drop(daemon);
        start(&site)
    } else {
        daemon
    };
    site.until(|r| r.active.is_none());
    let history = site.db.history(site.id).entries().unwrap();
    let rows = history
        .iter()
        .filter(|e| e.transition == "settled")
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 1, "{stage}: {history:?}");
    let lost = kill_supervisor && stage == "marker";
    let expected = if lost {
        Outcome::Failed
    } else {
        Outcome::Quiet
    };
    assert_eq!(rows[0].outcome, Some(expected), "{stage}: {history:?}");
    let starts = fs::read_to_string(site.cwd.join("starts")).unwrap_or_default();
    assert_eq!(starts.lines().count(), usize::from(!lost), "{stage}");
    if lost {
        assert_eq!(rows[0].extra["reason"], "supervisor lost");
    }
    if stage == "report" {
        assert_eq!(rows[0].extra["reports"][0]["summary"], "done");
    }
}

#[test]
fn daemon_death_at_every_publication_preserves_one_attempt() {
    for step in [
        "claim", "locked", "marker", "report", "receipt", "settling", "history", "cleared",
    ] {
        crash_at(step, false);
    }
}

#[test]
fn supervisor_death_before_marker_after_marker_and_after_receipt() {
    for step in ["locked", "marker", "receipt"] {
        crash_at(step, true);
    }
}
