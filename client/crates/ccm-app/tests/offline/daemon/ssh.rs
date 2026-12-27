//! A real bridge and two independent helper daemons. Only SSH and the provider processes are test doubles.
use super::*;
use ccm_core::transport::SshBridgeTransport;
use ccm_domain::{Command as Cmd, Event, MachineId, MachineStatus, SessionKey, backend::chat::*};
use std::{collections::VecDeque, fs, os::unix::fs::PermissionsExt, sync::mpsc, time::Instant};

fn fake_ssh(remote: &Sandbox) -> PathBuf {
    let root = remote.dir.path();
    let env: std::collections::BTreeMap<_, _> =
        remote.command().get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.unwrap().to_string_lossy().into_owned())).collect();
    let ssh = root.join("ssh");
    let script = format!(
        r#"#!/usr/bin/python3 -I
import os, sys
from pathlib import Path
root = Path(__file__).parent
os.chdir(root)
args = sys.argv[1:]
assert args[:-1] == ['-o', 'BatchMode=yes', '-T', '-o', 'ServerAliveInterval=10', '-o', 'ServerAliveCountMax=2', '-o', 'ConnectTimeout=10', '--', 'test-box'], args
if (root / 'offline').exists():
    sys.exit(255)
(root / 'ssh.pid').write_text(str(os.getpid()))
os.write(1, b'login banner without newline')
os.write(2, b'diagnostic' * 20000)
os.execve('/bin/sh', ['sh', '-c', args[-1]], {environment})
"#,
        environment = serde_json::to_string(&env).unwrap()
    );
    fs::write(&ssh, script).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
    ssh
}

struct Inbox {
    events: VecDeque<Event>,
    rx: mpsc::Receiver<()>,
}
impl Inbox {
    fn new(backend: &MultiBackend) -> Self {
        let (tx, rx) = mpsc::channel();
        backend.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        Self { events: VecDeque::new(), rx }
    }
    fn until(&mut self, backend: &MultiBackend, f: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + NEVER;
        loop {
            self.events.extend(backend.drain().into_iter().filter_map(|e| match e {
                Event::MachineEvent { machine: MachineId::Remote(_), payload, .. } => Some(payload.0),
                Event::Machine(ref m) if m.label == "test-box" => Some(e),
                _ => None,
            }));
            if let Some(i) = self.events.iter().position(&f) {
                return self.events.remove(i).unwrap();
            }
            assert!(
                Instant::now() < deadline && self.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_ok(),
                "missing event; machines {:?}",
                backend.machines()
            );
        }
    }
}

#[test]
fn ssh_loss_preserves_the_driver_and_reconnects_to_the_unread_reply() {
    let local = Sandbox::new();
    let remote = Sandbox::new();
    let root = remote.dir.path();
    let helper = root.join("CCM's test helper");
    std::os::unix::fs::symlink(&remote.helper, &helper).unwrap();
    let added = local.command().args(["machine", "add", "test-box", "--ccm-path"]).arg(&helper).output().unwrap();
    assert!(added.status.success(), "{added:?}");
    fs::create_dir_all(root.join("home/project")).unwrap();
    let backend = local::attach(local.command(), local.dir.path().join("cache"), SshBridgeTransport::new(fake_ssh(&remote))).unwrap();
    let mut inbox = Inbox::new(&backend);
    let Event::Machine(online) =
        inbox.until(&backend, |e| matches!(e,Event::Machine(m) if matches!(m.status,MachineStatus::Connected{..})))
    else {
        panic!()
    };
    let machine = online.id.unwrap();
    let session = remote.id("inbox/login");
    let Event::Sessions(rows) = inbox.until(&backend, |e| matches!(e,Event::Sessions(r) if r.iter().any(|row|row.id==session))) else {
        panic!()
    };
    let row = rows.iter().find(|r| r.id == session).unwrap();
    backend.send_to(&machine, Cmd::ListDirs { path: "~".into() });
    inbox.until(&backend, |e| matches!(e,Event::DirListing{listing:Ok(list),..} if list.entries.iter().any(|entry|entry.name=="project")));
    let key = "main#1".to_string();
    backend.send(Cmd::WindowOpened { key: key.clone(), window_number: None });
    backend.send_to(&machine, Cmd::OpenTranscript { session: session.clone(), branch: None, view: 17 });
    inbox.until(&backend, |e| matches!(e, Event::Transcript { view: 17, .. }));
    // The window is at the session's bottom without focus, having read all that is there.
    let read = row.last_event_ms.unwrap();
    backend.send_to(&machine, Cmd::WindowShows { key: key.clone(), session: Some(session.clone()) });
    backend.send_to(&machine, Cmd::WindowReading { key: key.clone(), session: session.clone(), at_bottom: true, seen_ms: read });
    backend.chat(
        &SessionKey { machine: machine.clone(), id: session.clone() },
        key,
        ChatCommand::Send {
            prompt: ccm_core::hosts::new_prompt_id(),
            text: "Fix it without a retry.".into(),
            images: vec![],
            mode: SendMode::Queue,
        },
    );
    let release = replay::at_hold(&root.join("cli/hold-reply"));
    inbox.until(&backend, |e| matches!(e,Event::Chat(c) if matches!(c.event,ChatEvent::Run{run:RunState::Running})));
    let index = || serde_json::from_slice::<Value>(&fs::read(root.join("state/live.json")).unwrap()).unwrap();
    let before = index();
    let watermarks = || serde_json::from_slice::<Value>(&fs::read(root.join("config/viewed.json")).unwrap()).unwrap();
    let seen = watermarks()[session.as_str()].as_i64().unwrap();
    assert_eq!(seen, read, "a prompt reads nothing");
    fs::write(root.join("offline"), "").unwrap();
    let pid = fs::read_to_string(root.join("ssh.pid")).unwrap().parse::<i32>().unwrap();
    assert!(pid > 1);
    // SAFETY: this PID belongs to the bridge process launched in the test's private directory.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    inbox.until(&backend, |e| matches!(e,Event::Machine(m) if matches!(m.status,MachineStatus::Offline{..})));
    assert_eq!(remote.cli(&["ls"])["sessions"][0]["state"], "running");
    let reply = serde_json::json!({"type":"assistant","sessionId":session,"cwd":row.cwd,"uuid":"aabbccdd-0000-4000-8000-000000000021","timestamp":fixtures::iso(backend.now_ms()+1000),"isSidechain":false,"message":{"id":"remote","role":"assistant","model":"m","content":[{"type":"text","text":"Finished over SSH"}]}});
    append::append(Path::new(&row.file_path), &format!("{reply}\n"));
    drop(release);
    remote.cli(&["wait", session.as_str(), "--timeout", "10s"]);
    assert_eq!(index()["pid"], before["pid"]);
    assert!(before["sessions"][0]["pgid"].is_number());
    assert_eq!(index()["sessions"][0]["pgid"], before["sessions"][0]["pgid"]);
    fs::remove_file(root.join("offline")).unwrap();
    backend.wake();
    inbox.until(&backend, |e| matches!(e, Event::Reattached { epoch_changed: false }));
    inbox.until(&backend,|e|matches!(e,Event::Transcript{view:17,transcript} if transcript.machine==machine && transcript.turns.iter().any(|t|t.uuids.iter().any(|id|id=="aabbccdd-0000-4000-8000-000000000021"))));
    inbox.until(
        &backend,
        |e| matches!(e,Event::Chat(c) if matches!(&c.event,ChatEvent::Snapshot{snapshot} if snapshot.run==RunState::Idle)),
    );
    let viewed = backend.viewed_on(&machine);
    assert_eq!(viewed[&session], seen);
    assert_eq!(watermarks()[session.as_str()], seen);
    inbox.until(
        &backend,
        |e| matches!(e,Event::Sessions(rows) if rows.iter().any(|r|r.id==session && ccm_ui::list::unread::is_unread(r,Some(seen)))),
    );
    assert!(local.cli(&["ls"])["sessions"].as_array().unwrap().is_empty());
    remote.cli(&["close", session.as_str()]);
    backend.detach();
}
