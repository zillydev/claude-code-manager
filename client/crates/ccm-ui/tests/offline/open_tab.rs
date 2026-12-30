//! The Open tab (⌘4) over hosts `ccm-replay` plays: a card for each CLI with its provider, name, project and whose
//! home window it runs in, a running dot only while it runs a turn; a card's press shows the session here or in its home
//! window, ✕ ends an idle host at once and asks first for a busy one, and Close idle never ends a host that runs a
//! turn or waits for an answer.

use ccm_core::Command;
use ccm_domain::SessionState::{AwaitingInput, Idle};
use ccm_domain::backend::ChatCommand;
use ccm_domain::{SessionId, SessionState};
use ccm_ui::WindowShell;
use rune::Runtime;

use crate::support::{Replay, Seed, TestApp, busy, click, cmd, elements, frames};
use crate::test_app::fleet::Remote;

const TURN: &str = "claude-wire/turn-reply";

/// `seed` with fixture `name`'s host started from this window and come to `state`.
fn hosting(seed: Seed, name: &str, play: Replay, state: SessionState) -> TestApp {
    let mut app = seed.replay(name, play).start();
    app.send(name, "Go on.");
    app.until_host(name, state);
    app
}

fn host_shown(rt: &Runtime<WindowShell>, id: &str) -> bool {
    elements(rt).has(&format!("host:{id}"))
}

#[test]
fn each_live_host_shows_its_provider_name_window_and_a_dot_while_it_runs_or_waits() {
    let question =
        (hosting(Seed::new(), "inbox/dark", Replay::new("claude-wire/question"), AwaitingInput), "inbox/dark", "claude", "waiting for you");
    for (mut app, name, provider, dot) in [(busy(Seed::new(), "inbox/login"), "inbox/login", "claude", "running"), question] {
        cmd(&mut app.rt, '4');
        let host = format!("host:{}", app.id(name));
        let title = app.listed(name).title;
        let tree = elements(&app.rt);
        assert_eq!(tree.text("open-total"), Some("1 open"), "{name}");
        assert_eq!(tree.label_in(&host, "provider"), Some(provider), "{name}");
        assert_eq!(tree.text_in(&host, "name"), Some(title.as_str()), "{name}");
        assert_eq!(tree.text_in(&host, "window"), Some("· this window"), "{name}");
        assert_eq!(tree.label_in(&host, "status"), Some(dot), "{name}: green while a turn runs, amber while it waits");
        assert!(!tree.has("group-here") && !tree.has("group-others"), "{name}: one window's cards need no caption");
        let close_idle = app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some("close-idle"));
        assert!(close_idle.is_some_and(|e| !e.focusable), "{name}: no idle host, so Close idle is disabled");
    }
}

#[test]
fn no_host_says_so() {
    let mut app = TestApp::read_only();
    cmd(&mut app.rt, '4');
    let tree = elements(&app.rt);
    assert_eq!(tree.text("hosts-empty"), Some("No CLI runs in any window."));
    assert_eq!(tree.text("open-total"), Some("0 open"));
    assert_eq!(tree.label("open-head"), Some("0 open, 1 window"));
}

#[test]
fn close_idle_ends_the_idle_host_and_never_the_one_waiting_for_an_answer() {
    let seed = Seed::new().replay("inbox/login", Replay::new(TURN));
    let mut app = hosting(seed, "inbox/dark", Replay::new("claude-wire/question"), AwaitingInput);
    app.send("inbox/login", "Go on.");
    app.until_host("inbox/login", Idle);
    cmd(&mut app.rt, '4');
    assert_eq!(elements(&app.rt).texts_under("close-idle"), ["Close idle"]);
    click(&mut app.rt, "close-idle");
    let (quiet, asking) = (app.id("inbox/login").to_owned(), app.id("inbox/dark").to_owned());
    app.pump_until("the idle host to end", |rt| !host_shown(rt, &quiet));
    let waiting = app.rt.state.session().activity(&app.sid("inbox/dark")).map(|a| a.state);
    assert_eq!(waiting, Some(AwaitingInput), "the question still waits");
    assert!(host_shown(&app.rt, &asking));
}

#[test]
fn close_idle_and_an_idle_cards_close_leave_the_last_word_to_the_host() {
    let remote = || Remote::new("omarchy").session("web", "Rests", 60_000).live(Idle);
    for card in [false, true] {
        let mut app = Seed::new().copied().remotes(vec![remote()]).start();
        let fleet = app.fleet.clone().unwrap();
        let id = fleet.session("omarchy", 0);
        cmd(&mut app.rt, '4');
        app.pump_until("the idle host", |rt| host_shown(rt, id.as_str()));
        click(&mut app.rt, &if card { format!("host:{id}/close") } else { "close-idle".to_owned() });
        let closes = |c: &Command| matches!(c, Command::Chat { session, command: ChatCommand::CloseIdle, .. } if *session == id);
        assert!(fleet.sent_to("omarchy").iter().any(closes), "it may have started a turn since this window last drew");
    }
}

#[test]
fn closing_a_busy_host_asks_first_and_close_anyway_forces_it() {
    let question = hosting(Seed::new(), "inbox/dark", Replay::new("claude-wire/question"), AwaitingInput);
    for (mut app, name, doing) in
        [(busy(Seed::new(), "inbox/login"), "inbox/login", "running"), (question, "inbox/dark", "waiting for you")]
    {
        let id = app.id(name).to_owned();
        cmd(&mut app.rt, '4');
        click(&mut app.rt, &format!("host:{id}/close"));
        let tree = elements(&app.rt);
        assert_eq!(tree.text("guard-title"), Some("End this session's CLI?"), "{name}");
        assert_eq!(crate::support::focused(&app.rt).as_deref(), Some("guard-cancel"));
        assert_eq!(tree.text_in(&format!("blocked:{id}"), "doing"), Some(doing), "{name}");
        app.rt.frame(0.0);
        assert!(host_shown(&app.rt, &id), "{name}: nothing closes before the user confirms");
        click(&mut app.rt, "guard-confirm");
        app.pump_until(&format!("{name}'s host to end"), |rt| !host_shown(rt, &id));
    }
}

#[test]
fn a_card_names_its_project_opens_here_and_lists_running_ones_first() {
    let mut app = busy(Seed::new().replay("inbox/discovery", Replay::new(TURN)), "inbox/login");
    app.send("inbox/discovery", "Go on.");
    app.until_host("inbox/discovery", Idle);
    cmd(&mut app.rt, '4');
    let tree = elements(&app.rt);
    let mut hosts: Vec<(f64, String)> =
        tree.0.iter().filter(|e| !e.exiting).filter_map(|e| Some((e.top, e.key.as_deref()?.strip_prefix("host:")?.to_owned()))).collect();
    hosts.sort_by(|a, b| a.0.total_cmp(&b.0));
    hosts.dedup_by(|a, b| a.1 == b.1);
    let ids: Vec<&str> = hosts.iter().map(|(_, id)| id.as_str()).filter(|id| !id.contains('/')).collect();
    assert_eq!(ids, [app.id("inbox/login"), app.id("inbox/discovery")], "the running one first");
    let row = app.listed("inbox/login");
    assert_eq!(tree.text_in(&format!("host:{}", row.id), "project"), Some(row.project.as_str()));
    assert!(!tree.has("window-key") && !tree.has("window-number") && !tree.has("window-keys"), "no window internals");
    click(&mut app.rt, &format!("host:{}/name", row.id));
    assert_eq!(app.rt.state.session().active_id(), Some(&row.id), "a press on the card opens its session here");
}

#[test]
fn closing_an_idle_host_ends_it_at_once() {
    let mut app = hosting(Seed::new(), "inbox/dark", Replay::new(TURN), Idle);
    let quiet = app.id("inbox/dark").to_owned();
    cmd(&mut app.rt, '4');
    click(&mut app.rt, &format!("host:{quiet}/close"));
    assert!(!elements(&app.rt).has("guard"));
    app.pump_until("the host to end", |rt| !host_shown(rt, &quiet));
}

#[test]
fn a_card_shows_its_session_in_its_hosts_home_window_and_brings_it_forward() {
    let seed = Seed::new().replay("inbox/dark", Replay::new(TURN)).replay("inbox/store", Replay::new(TURN));
    let mut app = seed.start();
    let (key, mut other) = app.second_window(None);
    let (theirs, ours): (SessionId, SessionId) = (app.sid("inbox/dark"), app.sid("inbox/store"));
    app.send_in(&key, "inbox/dark", "Go on.");
    app.send("inbox/store", "Go on.");
    app.until_host("inbox/dark", Idle);
    app.until_host("inbox/store", Idle);
    frames(&mut [&mut app.rt, &mut other]);
    let main = &mut app.rt;
    cmd(main, '4');
    let tree = elements(main);
    assert_eq!(tree.label("open-head"), Some("2 open, 2 windows"));
    assert_eq!(tree.text("group-here"), Some("THIS WINDOW"));
    assert_eq!(tree.text("group-others"), Some("OTHER WINDOWS"));
    assert_eq!(tree.text_in(&format!("host:{ours}"), "window"), Some("· this window"));
    assert_eq!(tree.text_in(&format!("host:{theirs}"), "window"), Some("· other window"));
    let top = |id: &SessionId| tree.0.iter().find(|e| e.key.as_deref() == Some(&format!("host:{id}"))).map(|e| e.top);
    assert!(top(&ours) < top(&theirs), "this window's card comes first");
    click(main, &format!("host:{theirs}"));
    other.frame(0.0);
    assert_eq!(other.state.session().active_id(), Some(&theirs), "the home window shows it");
    assert_eq!(main.state.shared().focus_asked(), Some(key), "and is asked to come forward");
    assert_eq!(main.state.session().active_id(), None);
    click(main, &format!("host:{ours}"));
    assert_eq!(main.state.session().active_id(), Some(&ours), "a host homed here shows here");
}
