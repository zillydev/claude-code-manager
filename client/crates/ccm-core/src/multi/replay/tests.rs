use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, sync_channel};

use ccm_domain::backend::automations::*;
use ccm_domain::backend::wire::{AUTOMATIONS, ClientFrame, READ_AT_BOTTOM};
use ccm_domain::{Command, Event, SessionId};

use super::{ImageKey, Replay};

fn sent(rx: &Receiver<ClientFrame>) -> Vec<String> {
    rx.try_iter()
        .filter_map(|frame| match frame {
            ClientFrame::Command { command, .. } => match command.0 {
                Command::ReadImage { path } => Some(path),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_read_asked_while_the_same_one_is_out_runs_again_after_its_answer() {
    let (tx, rx) = sync_channel(8);
    let mut replay = Replay::default();
    replay.read(1, ImageKey::Transcript("a.png".into()));
    replay.dispatch(&tx);
    assert_eq!(sent(&rx), ["a.png"]);

    replay.read(2, ImageKey::Transcript("a.png".into()));
    replay.read(3, ImageKey::Transcript("a.png".into()));
    replay.read(4, ImageKey::Transcript("b.png".into()));
    replay.dispatch(&tx);
    assert_eq!(sent(&rx), ["b.png"], "the same file is never read twice at once, and another one is not held behind it");

    replay.answered(&Event::ImageRead { path: "a.png".into(), read: Err("not_found".into()) });
    replay.dispatch(&tx);
    assert_eq!(sent(&rx), ["a.png"], "one follow-up read, however many were asked while it was out");
    replay.answered(&Event::ImageRead { path: "a.png".into(), read: Err("not_found".into()) });
    replay.dispatch(&tx);
    assert!(sent(&rx).is_empty(), "an answered read is not asked again");
}

type Said = Result<(), Box<dyn std::error::Error>>;

fn opened(key: &str) -> Command {
    Command::WindowOpened { key: key.into(), window_number: None }
}

fn shows(key: &str, session: &SessionId) -> Command {
    Command::WindowShows { key: key.into(), session: Some(session.clone()) }
}

fn reading(key: &str, session: &SessionId, at_bottom: bool, seen_ms: i64) -> Command {
    Command::WindowReading { key: key.into(), session: session.clone(), at_bottom, seen_ms }
}

/// What a reconnect says of the windows to a daemon that takes read reports, whose clock is `offset_ms` ahead.
fn told(replay: &Replay, offset_ms: i64) -> Vec<Command> {
    let window = |c: &Command| !matches!(c, Command::Chat { .. });
    replay.commands(&[READ_AT_BOTTOM.to_owned()], offset_ms).into_iter().filter(window).collect()
}

const W: &str = "main#1";

#[test]
fn a_reconnect_says_again_where_each_window_reads_to_a_daemon_that_takes_it() -> Said {
    let (a, b) = (SessionId::new("a")?, SessionId::new("b")?);
    let mut replay = Replay::default();
    for cmd in [opened(W), shows(W, &a), reading(W, &a, true, 5)] {
        replay.observe(&cmd);
    }
    assert_eq!(told(&replay, 0), [opened(W), shows(W, &a), reading(W, &a, true, 5)]);
    assert_eq!(told(&replay, 90), [opened(W), shows(W, &a), reading(W, &a, true, 95)], "on the machine's clock");
    let older = replay.commands(&[], 0);
    assert!(!older.iter().any(|c| matches!(c, Command::WindowReading { .. })), "an older daemon cannot decode it");
    replay.settled(&BTreeMap::from([(a.clone(), 5)]), 0);
    replay.observe(&shows(W, &b));
    replay.observe(&reading(W, &a, true, 5));
    assert_eq!(told(&replay, 0), [opened(W), shows(W, &b)], "a late report of the session shown before says nothing");
    replay.observe(&reading(W, &b, false, 7));
    replay.rekey(&b, &a);
    assert_eq!(told(&replay, 0), [opened(W), shows(W, &a), reading(W, &a, false, 7)], "under the session's new id");
    Ok(())
}

#[test]
fn a_mark_made_while_away_outlives_the_switch_or_close_of_the_window_that_read_it() -> Said {
    let (a, b) = (SessionId::new("a")?, SessionId::new("b")?);
    let mut replay = Replay::default();
    for cmd in [opened(W), shows(W, &a), reading(W, &a, true, 5), shows(W, &b), reading(W, &b, true, 7)] {
        replay.observe(&cmd);
    }
    let current = [shows(W, &b), reading(W, &b, true, 7)];
    let with_mark = [vec![opened(W), shows(W, &a), reading(W, &a, false, 5)], current.to_vec()].concat();
    assert_eq!(told(&replay, 0), with_mark, "the mark first, then what the window shows");
    replay.settled(&BTreeMap::from([(a.clone(), 94), (b.clone(), 97)]), 90);
    assert_eq!(told(&replay, 0), with_mark, "the daemon's marks stop short of it");
    let mut settled = Replay::default();
    std::mem::swap(&mut settled, &mut replay);
    settled.settled(&BTreeMap::from([(a.clone(), 95)]), 90);
    assert_eq!(told(&settled, 0), [vec![opened(W)], current.to_vec()].concat(), "held by the daemon, it is not said again");

    for cmd in [opened(W), shows(W, &a), reading(W, &a, true, 5), Command::WindowClosed { key: W.into() }] {
        replay.observe(&cmd);
    }
    let aside = super::NO_WINDOW;
    let alone = [opened(aside), shows(aside, &a), reading(aside, &a, false, 5), Command::WindowClosed { key: aside.into() }];
    assert_eq!(told(&replay, 0), alone, "no window is left to say it through");
    replay.observe(&opened(W));
    let none = Command::WindowShows { key: W.into(), session: None };
    assert_eq!(told(&replay, 0), [opened(W), shows(W, &a), reading(W, &a, false, 5), none], "a window showing nothing shows nothing after");
    replay.deleted(std::slice::from_ref(&a));
    assert_eq!(told(&replay, 0), [opened(W)]);
    Ok(())
}

#[test]
fn only_advertised_claims_follow_the_latest_local_home_and_canonical_id() -> Result<(), Box<dyn std::error::Error>> {
    use ccm_domain::backend::{SessionActivity, wire::CLAIM_HOSTS};
    let mut replay = Replay::default();
    let first = Command::WindowOpened { key: "main#1".into(), window_number: Some(8) };
    let other = Command::WindowOpened { key: "other#2".into(), window_number: Some(9) };
    replay.observe(&first);
    replay.observe(&other);
    let id = SessionId::new("launch")?;
    let canonical = SessionId::new("thread")?;
    let activity = |session: &SessionId, window: Option<&str>| SessionActivity {
        waiting_since_ms: None,
        session: session.clone(),
        state: Default::default(),
        phase: Default::default(),
        window: window.map(str::to_owned),
    };
    replay.activity(&[activity(&id, Some("other#2"))]);
    replay.activity(&[activity(&id, Some("main#1")), activity(&SessionId::new("external")?, None)]);
    replay.rekey(&id, &canonical);
    let caps = [CLAIM_HOSTS.to_owned()];
    let claim = Command::ClaimHosts { key: "main#1".into(), sessions: vec![canonical.clone()] };
    assert_eq!(
        replay.commands(&caps, 0),
        [first.clone(), claim.clone(), other.clone()],
        "claim only the host's latest home after opening it"
    );
    assert_eq!(replay.commands(&[], 0), [first.clone(), other.clone()], "an older peer cannot decode ClaimHosts");
    replay.activity(&[]);
    assert_eq!(
        replay.commands(&caps, 0),
        [first.clone(), claim.clone(), other.clone()],
        "an ended host stays remembered on its last window across reconnects"
    );
    replay.deleted(std::slice::from_ref(&canonical));
    assert_eq!(replay.commands(&caps, 0), [first.clone(), other.clone()], "a deleted session is forgotten");

    // ClaimHosts sent on restart (even for a cold session with no Event::Activity) is recorded for reconnect/hot-swap.
    let cold = SessionId::new("cold-unread")?;
    let cold_claim = Command::ClaimHosts { key: "main#1".into(), sessions: vec![cold.clone()] };
    replay.observe(&cold_claim);
    assert_eq!(replay.commands(&caps, 0), [first, cold_claim, other.clone()], "observed ClaimHosts survives reconnect");

    // Closing main#1 migrates its live and remembered homes to the surviving window; closing the last drops them.
    replay.activity(&[activity(&canonical, Some("main#1"))]);
    replay.observe(&Command::WindowClosed { key: "main#1".into() });
    let migrated = Command::ClaimHosts { key: "other#2".into(), sessions: vec![cold, canonical] };
    assert_eq!(replay.commands(&caps, 0), [other, migrated], "a closed window hands its claims to the surviving window");
    replay.observe(&Command::WindowClosed { key: "other#2".into() });
    assert!(replay.commands(&caps, 0).is_empty(), "closing the last window drops all claims");
    Ok(())
}

#[test]
fn a_link_lost_before_the_daemon_confirms_a_claim_keeps_the_claim() -> Result<(), Box<dyn std::error::Error>> {
    use ccm_domain::backend::{SessionActivity, wire::CLAIM_HOSTS};
    let caps = [CLAIM_HOSTS.to_owned()];
    let id = SessionId::new("hosted")?;
    let homed = |window: Option<&str>| {
        [SessionActivity {
            waiting_since_ms: None,
            session: id.clone(),
            state: Default::default(),
            phase: Default::default(),
            window: window.map(str::to_owned),
        }]
    };
    let claim = Command::ClaimHosts { key: "main#1".into(), sessions: vec![id.clone()] };
    let mut replay = Replay::default();
    replay.observe(&opened("main#1"));
    replay.activity(&homed(Some("main#1")));

    for attempt in 1..=3 {
        replay.interrupted();
        assert_eq!(replay.commands(&caps, 0), [opened("main#1"), claim.clone()], "reconnect {attempt}");
        // A new connection owns no window yet, so its first word on every host is that it has none.
        replay.activity(&homed(None));
    }

    replay.activity(&homed(Some("main#1")));
    replay.activity(&homed(None));
    assert_eq!(replay.commands(&caps, 0), [opened("main#1")], "a confirmed host that then moved elsewhere is let go");
    Ok(())
}

#[test]
fn a_reconnect_asks_again_only_for_the_automation_reads_still_unanswered() {
    let at = |from| LogAt { automation: "a".into(), run: "r".into(), attempt: 1, from };
    let runs = |before| AutomationsCommand::Runs { automation: "a".into(), wanted: RunsWanted::Page { before } };
    let log = |view, from| AutomationsCommand::Log { view, follow: Some(at(from)) };
    let act = AutomationsCommand::Act { ask: 1, action: AutomationAction::Pause { automation: "a".into() } };
    let mut replay = Replay::default();
    for command in [act, runs(None), runs(Some(9)), log(1, 0), log(1, 40), log(2, 0), log(3, 0)] {
        replay.observe(&Command::Automations(command));
    }
    replay.observe(&Command::Automations(AutomationsCommand::Log { view: 3, follow: None }));
    let page = RunsPage { automation: "a".into(), wanted: RunsWanted::Page { before: None }, runs: vec![], more: false, error: None };
    replay.automation_read(&Event::AutomationRuns(page));
    let chunk = |view, from| LogChunk { view, at: at(from), text: String::new(), next: 0, live: true, error: None };
    replay.automation_read(&Event::AutomationLog(chunk(1, 0)));
    replay.automation_read(&Event::AutomationLog(chunk(2, 0)));
    let asked = replay.commands(&[AUTOMATIONS.to_owned()], 0);
    assert_eq!(asked, [Command::Automations(runs(Some(9))), Command::Automations(log(1, 40))], "a superseded chunk answers nothing");
    assert_eq!(replay.commands(&[], 0), [], "an older daemon is asked nothing");
}
