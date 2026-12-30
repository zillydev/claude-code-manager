//! A Codex session another client ran (`codex-wire/resume-queued-0.175.0`'s rollout, its turn at `high`) with a Codex
//! default saved at `gpt-6.2-astra · medium`: the chip and panel show what its file says it ran on, its first send from
//! here resumes it on that (one sent before its transcript opens waits for it; one whose transcript cannot open goes on
//! the default), and a pick made for the session wins over both.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ccm_core::persist::InfoStore;
use ccm_domain::backend::Command;
use ccm_domain::backend::chat::{ChatCommand, ChatInfo, HostPhase, ModelChoice};
use ccm_domain::backend::composer::{Pick, default_key, session_key};
use ccm_domain::{Provider, SessionId};
use ccm_ui::WindowShell;
use rune::{Key, Mods, Runtime, TextEdit};

use super::codex::seed;
use super::enter;
use crate::support::{Replay, Seed, TestApp, click, elements, press, reveal, settle, type_text};
use crate::test_app::NOW_MS;
use crate::test_app::fixtures::FIXTURES;

/// The thread the rollout records.
const THREAD: &str = "01a26510-15ff-7160-8698-8dd2d6221bdf";
pub const RAN: &str = "GPT-6.2-Sol · high";

/// Each host resuming the session, played loosely so the wire shows what was sent.
fn host() -> Replay {
    Replay::new("codex-wire/resume-queued-0.175.0").flags(&["--proc", "b"])
}

/// `external` with Codex's models probed when the session opens, ahead of its hosts.
pub fn external() -> Seed {
    session(seed(Replay::new("codex-wire/model-list-0.175.0").then(host())))
}

/// `play` with the rollout in a folder that exists here (a host starts in its session's folder), its turn moved to
/// `high`, and the saved Codex default.
fn session(play: Seed) -> Seed {
    play.copy(|root, _| {
        let work = root.join("codex-work");
        std::fs::create_dir_all(&work).and_then(|()| std::fs::create_dir_all(day(root))).unwrap_or_else(|e| panic!("{e}"));
        let rollout =
            std::fs::read_to_string(format!("{FIXTURES}/codex-wire/resume-queued-0.175.0.rollout.jsonl")).unwrap_or_else(|e| panic!("{e}"));
        let rollout = rollout.replace("/sandbox/work", &work.display().to_string());
        assert_eq!(rollout.matches(r#""effort":"low""#).count(), 1, "the effort of the rollout's one turn_context");
        let rollout = rollout.replace(r#""effort":"low""#, r#""effort":"high""#);
        std::fs::write(rollout_path(root), rollout).unwrap_or_else(|e| panic!("{e}"));
    })
    .files(|config, _| {
        let default = serde_json::json!({ "model": "gpt-6.2-astra", "effort": "medium", "at_ms": NOW_MS });
        let doc = serde_json::json!({ "version": 1, "picks": { default_key(Provider::Codex): default } });
        std::fs::write(config.composer_json(), doc.to_string()).unwrap_or_else(|e| panic!("{e}"));
    })
}

fn day(root: &Path) -> PathBuf {
    root.join("codex/sessions/2026/12/11")
}

fn rollout_path(root: &Path) -> PathBuf {
    day(root).join(format!("rollout-2026-12-11T12-15-17-{THREAD}.jsonl"))
}

/// `external` with Codex's models cached, so no probe runs and the first send's host is Codex's only run.
fn cached() -> Seed {
    session(seed(host())).files(|config, _| {
        let level = |id: &str, label: &str| ModelChoice {
            id: id.into(),
            label: label.into(),
            efforts: ["low", "medium", "high", "xhigh", "max", "ultra"].map(str::to_owned).to_vec(),
            default_effort: Some("low".into()),
            ..ModelChoice::default()
        };
        let models = vec![level("gpt-6.2-sol", "GPT-6.2-Sol"), level("gpt-6.2-astra", "GPT-6.2-Astra")];
        let info = ChatInfo { provider: Provider::Codex, models, default_model: Some("gpt-6.2-sol".into()), ..ChatInfo::default() };
        let store = InfoStore::new(config.path().join("chat-info.json"));
        store.save(&BTreeMap::from([(Provider::Codex, info)])).unwrap_or_else(|e| panic!("{e}"));
    })
}

/// The session shown, its models probed, the caret in its box.
pub fn shown(app: &mut TestApp) {
    let key = format!("session:{THREAD}");
    reveal(&mut app.rt, &key);
    click(&mut app.rt, &key);
    app.until_shown(&thread());
    app.pump_until("Codex's models", |rt| rt.state.session().chat_info().is_some_and(|i| i.models.iter().any(|m| m.id == "gpt-6.2-sol")));
    click(&mut app.rt, "composer");
    settle(&mut app.rt);
}

fn thread() -> SessionId {
    SessionId::new(THREAD.to_owned()).unwrap_or_else(|e| panic!("{e}"))
}

/// What the `codex app-server` replays read.
fn wire(app: &TestApp) -> String {
    std::fs::read_to_string(app.config.path().join("cli/stdin-codex.log")).unwrap_or_default()
}

/// The `turn/start` the first send made, once the host sent it.
fn sent_turn(app: &mut TestApp, text: &str) -> String {
    type_text(&mut app.rt, text);
    enter(&mut app.rt);
    turn_start(app)
}

fn turn_start(app: &mut TestApp) -> String {
    let config = app.config.clone();
    let started = move || std::fs::read_to_string(config.path().join("cli/stdin-codex.log")).unwrap_or_default();
    app.pump_until("the resumed turn/start", move |_| started().contains("\"method\":\"turn/start\""));
    let log = wire(app);
    let line = log.lines().find(|l| l.contains("\"method\":\"turn/start\""));
    line.unwrap_or_else(|| panic!("{log}")).to_owned()
}

fn session_pick(app: &TestApp) -> Option<Pick> {
    app.rt.state.shared().composer_doc().picks.get(&session_key(&thread())).cloned()
}

#[test]
fn an_external_sessions_chip_and_first_send_keep_what_it_ran_on_not_the_providers_default() {
    let mut app = external().start();
    shown(&mut app);
    assert!(app.rt.state.session().chat().is_some_and(|c| !c.hosted()), "no host runs yet");
    assert_eq!(app.rt.state.session().chat_chip(false), RAN, "not the saved default, `GPT-6.2-Astra · medium`");
    let (rows, ticked, shown) = app.rt.state.session().model_panel();
    let ticked = ticked.and_then(|t| rows.get(t)).map(|r| r.value.clone());
    assert_eq!((ticked.as_deref(), shown.level()), (Some("gpt-6.2-sol"), Some("high")), "the panel ticks the same");
    assert_eq!(session_pick(&app), None, "nothing is stored for the session until the user picks");

    let turn = sent_turn(&mut app, "Go on.");
    assert!(turn.contains(r#""model":"gpt-6.2-sol""#) && turn.contains(r#""effort":"high""#), "resumed as it ran: {turn}");
    assert!(wire(&app).contains("\"method\":\"thread/resume\""), "{}", wire(&app));
}

#[test]
fn a_pick_made_for_the_session_wins_over_what_it_ran_on() {
    let mut app = external().start();
    shown(&mut app);
    press(&mut app.rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
    settle(&mut app.rt);
    press(&mut app.rt, Key::Left, Mods::default());
    settle(&mut app.rt);
    let pick = session_pick(&app).map(|p| (p.model, p.effort));
    assert_eq!(pick, Some((Some("gpt-6.2-sol".into()), Some("medium".into()))), "one step down from high, on its model");
    assert_eq!(app.rt.state.session().chat_chip(false), "GPT-6.2-Sol · medium");
    press(&mut app.rt, Key::Escape, Mods::default());
    settle(&mut app.rt);

    let turn = sent_turn(&mut app, "Go on.");
    assert!(turn.contains(r#""effort":"medium""#), "the session's pick: {turn}");
}

#[test]
fn its_row_names_what_its_file_ran_on_until_a_live_host_runs_it_on_another_level() {
    let mut app = external().start();
    shown(&mut app);
    let row = format!("session:{THREAD}");
    let says = |app: &TestApp| elements(&app.rt).text_in(&row, "model").map(str::to_owned);
    assert_eq!(says(&app).as_deref(), Some(RAN), "the file's last turn, as the chip says it");
    press(&mut app.rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
    settle(&mut app.rt);
    press(&mut app.rt, Key::Left, Mods::default());
    press(&mut app.rt, Key::Escape, Mods::default());
    settle(&mut app.rt);
    assert_eq!(says(&app).as_deref(), Some(RAN), "a pick no host runs yet is not what the session ran on");

    sent_turn(&mut app, "Go on.");
    let id = thread();
    app.pump_until("the host's settings", move |rt| {
        rt.state.session().data().chat_of(&id).is_some_and(|c| c.hosted() && c.settings.effort.as_deref() == Some("medium"))
    });
    settle(&mut app.rt);
    assert_eq!(says(&app).as_deref(), Some("GPT-6.2-Sol · medium"), "the live host's level");
    assert_eq!(
        app.rt.state.session().data().row(&thread()).and_then(|r| r.effort.as_deref()),
        Some("high"),
        "while its file still says high"
    );
}

/// A second window showing another session redraws the row when only the live host's settings move: a level set from
/// outside this app's panel writes no pick, so nothing but chat events reach that window.
#[test]
fn another_windows_row_follows_the_live_host_it_does_not_show() {
    let mut app = external().start();
    shown(&mut app);
    let (_key, mut other) = app.second_window(Some(app.sid("inbox/login")));
    let row = format!("session:{THREAD}");
    reveal(&mut other, &row);
    let says = |rt: &Runtime<WindowShell>| elements(rt).text_in(&row, "model").map(str::to_owned);
    sent_turn(&mut app, "Go on.");
    let id = thread();
    let live = move |rt: &Runtime<WindowShell>| rt.state.session().data().chat_of(&id).is_some_and(|c| c.phase == HostPhase::Live);
    app.pump_with(&mut [&mut other], "the resumed host live, both windows on its level", |rt, others| {
        live(rt) && says(others[0]).as_deref() == Some(RAN)
    });

    let window = app.rt.state.key().to_string();
    app.backend.send(Command::Chat { session: thread(), window, command: ChatCommand::SetEffort { effort: Some("low".into()) } });
    app.pump_with(&mut [&mut other], "the other window's row on the host's new level", |_, others| {
        says(others[0]).as_deref() == Some("GPT-6.2-Sol · low")
    });
}

/// Shows the session and sends from its box in one update, before any frame can fold the transcript's answer in.
fn sent_while_opening(app: &mut TestApp) {
    let id = thread();
    app.rt.update(move |s, _| {
        let s = s.session_mut();
        s.select(&id);
        assert!(s.transcript_view().loading(), "its transcript has not landed");
        s.chat.draft = TextEdit::new("Go on.");
        assert!(s.submit(false).is_some(), "sent");
    });
}

fn held(app: &TestApp) -> usize {
    app.rt.state.shared().chat_now(&thread()).map_or(0, |c| c.held.len())
}

#[test]
fn a_send_before_the_transcript_opens_waits_for_what_the_session_ran_on() {
    let mut app = cached().start();
    sent_while_opening(&mut app);
    assert_eq!(held(&app), 1, "held until the transcript says what it ran on");
    let turn = turn_start(&mut app);
    assert!(turn.contains(r#""model":"gpt-6.2-sol""#) && turn.contains(r#""effort":"high""#), "not the default: {turn}");
    assert_eq!(held(&app), 0);
    assert!(app.rt.state.session().transcript().is_some_and(|t| !t.turns.is_empty()));
}

#[test]
fn a_transcript_that_cannot_open_lets_a_held_send_go_on_the_default() {
    let mut app = cached().start();
    let rollout = rollout_path(&app.root);
    chmod(&rollout, 0o000);
    sent_while_opening(&mut app);
    // A fresh list (the resumed host's) clears the notice, so it is read as it lands.
    app.pump_until("the failed open's notice", |rt| {
        rt.state.session().data().failure.as_ref().is_some_and(|f| f.what == "open transcript")
    });
    assert!(!app.rt.state.session().transcript_view().loading(), "the view knows no transcript is coming");
    let turn = turn_start(&mut app);
    chmod(&rollout, 0o644);
    assert!(turn.contains(r#""model":"gpt-6.2-astra""#) && turn.contains(r#""effort":"medium""#), "the default: {turn}");
    assert_eq!(held(&app), 0, "nothing stays held");
}

fn chmod(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}
