//! The desktop beside the scheduler works automations over the duplex socket. One that never declared them, or is on
//! another machine, hears nothing of them.
use super::*;
use ccm_core::{
    Backend,
    transport::{DaemonBackend, LocalSocketTransport, framing},
};
use ccm_domain::{
    Command as Ask, Event, SessionRow,
    backend::{automations::*, projects::*, wire::*},
};
use std::{
    os::unix::{fs::PermissionsExt, net::UnixStream},
    sync::mpsc,
};

pub(super) struct Desktop {
    backend: DaemonBackend,
    heard: Vec<Event>,
    wake: mpsc::Receiver<()>,
}

impl Desktop {
    pub(super) fn attach(site: &Site) -> Self {
        let attach = Attach {
            local_preferences: true,
            ..Attach::default()
        };
        let socket = LocalSocketTransport(site.cfg.socket());
        let backend = DaemonBackend::connect(&socket, "test".into(), attach).unwrap();
        let (tx, wake) = mpsc::channel();
        backend.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        Self {
            backend,
            heard: Vec::new(),
            wake,
        }
    }
    fn until<T>(&mut self, what: &str, f: impl Fn(&Event) -> Option<T>) -> T {
        loop {
            self.heard.extend(self.backend.drain());
            if let Some(at) = self.heard.iter().position(|e| f(e).is_some()) {
                return f(&self.heard.remove(at)).unwrap();
            }
            let heard = &self.heard;
            self.wake
                .recv_timeout(NEVER)
                .unwrap_or_else(|_| panic!("no {what} in {heard:#?}"));
        }
    }
    pub(super) fn doc(
        &mut self,
        what: &str,
        f: impl Fn(&AutomationView) -> bool,
    ) -> AutomationView {
        self.until(what, |e| match e {
            Event::Automations(doc) => doc.automations.iter().find(|a| f(a)).cloned(),
            _ => None,
        })
    }
    fn act(&mut self, ask: u64, action: AutomationAction) -> AutomationOutcome {
        let act = AutomationsCommand::Act { ask, action };
        self.backend.send(Ask::Automations(act));
        self.until("action's answer", |e| match e {
            Event::AutomationAction { ask: got, outcome } if *got == ask => Some(outcome.clone()),
            _ => None,
        })
    }
    /// Follows the attempt's output until it says `last` or ends.
    fn log(&mut self, mut at: LogAt, last: Option<&str>) -> (String, bool) {
        let mut text = String::new();
        loop {
            let follow = Some(at.clone());
            let ask = AutomationsCommand::Log { view: 7, follow };
            self.backend.send(Ask::Automations(ask));
            let chunk = self.until("log chunk", |e| match e {
                Event::AutomationLog(chunk) if chunk.at == at => Some(chunk.clone()),
                _ => None,
            });
            assert_eq!(chunk.error, None);
            text += &chunk.text;
            at.from = chunk.next;
            if !chunk.live || last.is_some_and(|last| text.contains(last)) {
                return (text, chunk.live);
            }
        }
    }
}

fn row<'a>(event: &'a Event, session: &str) -> Option<&'a SessionRow> {
    let Event::Sessions(rows) = event else {
        return None;
    };
    rows.iter().find(|r| r.id.as_str() == session)
}

#[test]
fn a_local_desktop_starts_follows_and_opens_a_run_and_its_session() {
    let mut site = Site::new(
        r#"set -eu
echo first
ccm session spawn --provider claude hello > session
ccm automation report --attention --summary "v7.1.2 merged"
while [ ! -f release ]; do /bin/sleep 0.05; done
echo last >&2
"#,
        "",
    );
    let cli = site._dir.path().join("bin/claude");
    let code = include_str!("../../../../cli/tests/live/stand_in_claude.py");
    fs::write(&cli, format!("#!/usr/bin/python3 -I\n{code}")).unwrap();
    fs::set_permissions(cli, fs::Permissions::from_mode(0o700)).unwrap();
    site.start(None);
    let mut desktop = Desktop::attach(&site);
    let id = site.id.to_string();
    let idle = desktop.doc("automation", |a| a.id == id);
    assert!(!idle.enabled && idle.applied.is_some() && idle.active.is_none());
    let run = AutomationAction::Run {
        automation: id.clone(),
        slot: Some("east".into()),
    };
    let AutomationOutcome::Started { run } = desktop.act(1, run) else {
        panic!("not started")
    };
    let AutomationOutcome::Failed { error } = desktop.act(
        2,
        AutomationAction::Run {
            automation: id.clone(),
            slot: None,
        },
    ) else {
        panic!("two runs at once")
    };
    assert!(error.contains("active run"), "{error}");
    let at = LogAt {
        automation: id.clone(),
        run: run.clone(),
        attempt: 1,
        from: 0,
    };
    let (first, live) = desktop.log(at.clone(), Some("first"));
    assert!(live && !first.contains("last"), "{first}");
    let active = desktop.doc("the run's session", |a| {
        a.active.as_ref().is_some_and(|r| r.sessions().count() == 1)
    });
    let active = active.active.unwrap();
    assert_eq!((active.number, active.slot.as_deref()), (1, Some("east")));
    let session = active.sessions().next().unwrap().to_string();
    let linked = desktop.until("the session's row", |e| {
        row(e, &session)?.automation.clone()
    });
    assert_eq!(linked.id, id);
    assert_eq!(linked.run.map(|r| (r.id, r.number)), Some((run.clone(), 1)));

    let mut from = at.clone();
    from.from = first.len() as u64;
    fs::write(site.cwd.join("release"), "").unwrap();
    let (rest, live) = desktop.log(from, None);
    assert!(!live && rest.contains(" stderr last"), "{rest}");
    let settled = desktop.doc("the finding", |a| {
        a.active.is_none() && a.unresolved.len() == 1
    });
    assert_eq!(settled.unresolved[0].says(), Some("v7.1.2 merged"));
    assert_eq!(settled.latest.unwrap().status, RunStatus::Attention);
    desktop
        .backend
        .send(Ask::Automations(AutomationsCommand::Runs {
            automation: id.clone(),
            wanted: RunsWanted::Page { before: None },
        }));
    let page = desktop.until("a page", |e| match e {
        Event::AutomationRuns(page) => Some(page.clone()),
        _ => None,
    });
    assert_eq!((page.runs.len(), page.more), (1, false));
    let open = AutomationAction::Open {
        automation: id.clone(),
        run,
    };
    assert_eq!(desktop.act(3, open), AutomationOutcome::Done);
    desktop.doc("nothing left to open", |a| a.unresolved.is_empty());
    site.one(Request::Close {
        sessions: vec![session],
        all: false,
    });
}

/// A peer speaking frames by hand, attached as `attach` says.
fn peer(site: &Site, attach: Attach) -> UnixStream {
    use std::io::Write;
    let mut s = UnixStream::connect(site.cfg.socket()).unwrap();
    s.set_read_timeout(Some(NEVER)).unwrap();
    s.write_all(framing::PREFACE).unwrap();
    let hello = Hello {
        protocol_min: PROTOCOL,
        protocol_max: PROTOCOL,
        build_id: "peer".into(),
    };
    framing::write(&mut s, &ClientFrame::Hello(hello)).unwrap();
    let ServerFrame::Welcome(welcome) = framing::read(&mut s).unwrap() else {
        panic!("no Welcome")
    };
    assert!(welcome.capabilities.iter().any(|c| c == AUTOMATIONS));
    framing::write(&mut s, &ClientFrame::Attach(attach)).unwrap();
    s
}

fn send(s: &mut UnixStream, op_id: u64, command: Ask) {
    let command = Box::new(WireCommand(command));
    framing::write(s, &ClientFrame::Command { op_id, command }).unwrap();
}

/// What the peer hears until `done`.
fn hear(s: &mut UnixStream, done: impl Fn(&Event) -> bool) -> Vec<Event> {
    let mut heard = Vec::new();
    loop {
        if let ServerFrame::Event { event, .. } = framing::read(&mut *s).unwrap() {
            heard.push(event.0);
            if done(&heard[heard.len() - 1]) {
                return heard;
            }
        }
    }
}

#[test]
fn a_desktop_without_the_capability_or_on_another_machine_hears_of_no_automation() {
    let mut site = Site::new("exit 0", "");
    let session = "aaccccdd-0000-4000-8000-000000000002";
    let cwd = site.cwd.canonicalize().unwrap().display().to_string();
    crate::verbs::claude_session_file(&site.cfg, &cwd, session);
    site.start(None);
    site.cli(&["enable"]);
    let here = site.id.to_string();
    let mut desktop = Desktop::attach(&site);
    let known = desktop.until("the marked row", |e| row(e, session)?.automation.clone());
    assert_eq!((known.id, known.run), (here.clone(), None));
    let archive = |pause| ProjectAction::Archive {
        workspace: here.clone(),
        force: true,
        pause,
    };
    let act = |ask, action| Ask::Projects(ProjectsCommand::Act { ask, action });
    desktop.backend.send(act(1, archive(false)));
    let refused = desktop.until("the archive's answer", |e| match e {
        Event::ProjectAction { ask: 1, outcome } => Some(outcome.clone()),
        _ => None,
    });
    assert_eq!(refused, ProjectActionOutcome::AutomationEnabled);

    let older = Attach {
        local_preferences: true,
        capabilities: vec![PROJECTS.into()],
        ..Attach::default()
    };
    let elsewhere = Attach {
        capabilities: vec![PROJECTS.into(), AUTOMATIONS.into()],
        ..Attach::default()
    };
    for (name, attach) in [("older", older), ("elsewhere", elsewhere)] {
        let mut s = peer(&site, attach);
        for (ask, pause) in [(2, false), (3, true)] {
            send(&mut s, ask, act(ask, archive(pause)));
        }
        let load = Ask::Automations(AutomationsCommand::Load);
        send(&mut s, 4, load);
        let pause = AutomationAction::Pause {
            automation: here.clone(),
        };
        let pause = AutomationsCommand::Act {
            ask: 5,
            action: pause,
        };
        send(&mut s, 5, Ask::Automations(pause));
        let mut heard = Vec::new();
        for want in [2, 3] {
            let answer = |e: &Event| matches!(e, Event::ProjectAction { ask, .. } if *ask == want);
            if !heard.iter().any(answer) {
                heard.extend(hear(&mut s, answer));
            }
        }
        if !heard.iter().any(|e| row(e, session).is_some()) {
            heard.extend(hear(&mut s, |e| row(e, session).is_some()));
        }
        for event in &heard {
            let automations = matches!(
                event,
                Event::Automations(_) | Event::AutomationAction { .. } | Event::AutomationRuns(_)
            );
            assert!(!automations, "{name} heard {event:?}");
            if let Some(row) = row(event, session) {
                assert_eq!(row.automation, None, "{name}");
            }
            if let Event::ProjectAction { outcome, .. } = event {
                assert!(
                    matches!(outcome, ProjectActionOutcome::Failed { .. }),
                    "{name}: {outcome:?}"
                );
            }
        }
        assert!(site.state().enabled, "{name} paused it");
    }
    desktop.backend.send(act(6, archive(true)));
    let done = desktop.until("the archive's answer", |e| match e {
        Event::ProjectAction { ask: 6, outcome } => Some(outcome.clone()),
        _ => None,
    });
    assert_eq!(done, ProjectActionOutcome::Done);
    assert!(!site.state().enabled);
}
