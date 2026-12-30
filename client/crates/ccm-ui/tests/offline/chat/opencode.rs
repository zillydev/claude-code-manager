//! An OpenCode session in the window, on a service that plays what ccm's own driver once asked the real one: a new
//! session's first send names OpenCode to core, follows the id it gives and streams its call under a composer, and each
//! item hands over to its row once; a permission and a form are cards answered from the window; a model another client
//! switched to is shown and never undone; and a start that OpenCode refuses leaves the model to choose again.

use ccm_domain::Provider;
use ccm_domain::backend::Command;
use ccm_domain::backend::chat::{ChatCommand, RunState};
use ccm_domain::backend::composer::{ComposerCommand, Pick, default_key, session_key};
use ccm_domain::machines::host::ViewItem;
use ccm_ui::WindowShell;
use ccm_ui::chat::model::MenuAction;
use ccm_ui::state::catalog::SessionChat;
use rune::Runtime;

use super::codex::{first_send, live_tools};
use super::{box_text, enter, past_dwell};
use crate::support::{Seed, TALL, TestApp, click, elements, settle, type_text};
use crate::transcript::open;

/// New sessions on OpenCode, whose service plays `recording`.
pub fn seed(recording: &str) -> Seed {
    Seed::new().serving(recording).size(TALL).settings(|c| c.ui.default_new_provider = Provider::OpenCode)
}

/// `seed` with every edit, command and folder outside asked for.
pub fn asking(recording: &str) -> Seed {
    seed(recording).settings(|c| c.sessions.opencode.auto_approve = false)
}

/// Its turn is over, and all of it that was live is drawn from its rows.
pub fn idle(rt: &Runtime<WindowShell>) -> bool {
    let turns = rt.state.session().transcript_view().turns();
    let stored = |c: &SessionChat| !turns.is_empty() && c.live.view(turns).iter().all(|item| matches!(item, ViewItem::Turn(_)));
    rt.state.session().chat().is_some_and(|c| c.run == RunState::Idle && stored(c))
}

#[test]
fn a_first_send_follows_opencodes_session_streams_its_call_and_hands_each_item_over_once() {
    let mut app = seed("turns").start();
    let hold = app.service.as_ref().unwrap().hold("session.tool.success");
    let minted = first_send(&mut app, "Count to two in the shell");
    app.pump_until("OpenCode's own id", |rt| rt.state.session().active_id().is_some_and(|id| id.as_str().starts_with("ses_")));
    assert_ne!(app.rt.state.session().active_id(), Some(&minted));
    assert_eq!(app.rt.state.session().chat_provider(), Some(Provider::OpenCode));
    hold.reached();
    app.pump_until("its call live, both lines printed", |rt| {
        let printed = |c: &SessionChat| c.live.blocks().iter().any(|b| b.result.as_ref().is_some_and(|r| r.text == "one\ntwo\n"));
        live_tools(rt) == ["shell"] && rt.state.session().chat().is_some_and(printed)
    });
    settle(&mut app.rt);
    crate::support::press_labelled(&mut app.rt, "Show the shell call");
    settle(&mut app.rt);
    let count = |app: &TestApp, says: &str| elements(&app.rt).texts_under("main").iter().filter(|t| t.trim() == says).count();
    assert_eq!((count(&app, "Counting."), count(&app, "one\ntwo")), (1, 1), "{:?}", elements(&app.rt).texts_under("main"));
    drop(hold);
    app.pump_until("the turn on disk and nothing live", idle);
    settle(&mut app.rt);
    for says in ["Count to two in the shell", "Counting.", "one\ntwo", "Both came."] {
        assert_eq!(count(&app, says), 1, "{says:?} once: {:?}", elements(&app.rt).texts_under("main"));
    }
}

fn card(app: &mut TestApp, title: &str) {
    app.pump_until(title, |rt| elements(rt).text("card-title").or(elements(rt).text("card-header")) == Some(title));
    settle(&mut app.rt);
    past_dwell(app);
}

#[test]
fn an_edit_asks_with_what_it_does_to_its_file_and_a_no_carries_the_words_typed() {
    let mut app = asking("cards").start();
    first_send(&mut app, "Write a greeting");
    card(&mut app, "Allow edit?");
    let tree = elements(&app.rt);
    assert_eq!((tree.text("card-path"), tree.text("card-diff")), (Some("greeting.txt"), Some("+ Hello,\n+ world.")));
    let options = ["card-option-0", "card-option-1", "card-option-2"].map(|o| tree.text_in(o, "label").unwrap_or_default().to_owned());
    assert_eq!(options, ["Allow", "Always allow edit in this project, in the terminal too", "Deny"]);
    click(&mut app.rt, "card-option-0");

    app.pump_until("the second card", |rt| elements(rt).text("card-diff").is_some_and(|d| d.contains("+ there.")));
    settle(&mut app.rt);
    past_dwell(&mut app);
    assert_eq!(elements(&app.rt).text("card-diff"), Some("  Hello,\n- world.\n+ there."));
    assert_eq!(app.rt.state.session().chat_placeholder(), "Or say what OpenCode should do instead…");
    type_text(&mut app.rt, "Say it in French");
    enter(&mut app.rt);
    app.pump_until("the turn over", idle);
    settle(&mut app.rt);
    let texts = elements(&app.rt).texts_under("main").join("\n");
    assert!(texts.contains("Left as it was.") && app.rt.find("chat-card").is_none(), "{texts}");
    crate::support::press_last_labelled(&mut app.rt, "Show the edit call");
    let texts = elements(&app.rt).texts_under("main").join("\n");
    assert!(texts.contains("Say it in French"), "the refusal is in its call: {texts}");
}

#[test]
fn a_question_takes_a_typed_answer_and_several_picks_and_shows_them_as_the_users() {
    let mut app = asking("cards").start();
    first_send(&mut app, "Write a greeting");
    card(&mut app, "Allow edit?");
    click(&mut app.rt, "card-option-0");
    app.pump_until("the second card", |rt| elements(rt).text("card-diff").is_some_and(|d| d.contains("+ there.")));
    past_dwell(&mut app);
    type_text(&mut app.rt, "Say it in French");
    enter(&mut app.rt);
    app.pump_until("the turn over", idle);

    type_text(&mut app.rt, "Ask me two things");
    enter(&mut app.rt);
    app.pump_until("the first question", |rt| rt.find("card-option-1").is_some());
    settle(&mut app.rt);
    past_dwell(&mut app);
    type_text(&mut app.rt, "Green");
    enter(&mut app.rt);
    app.pump_until("the second question", |rt| rt.find("card-option-2").is_some());
    past_dwell(&mut app);
    for option in ["card-option-0", "card-option-2"] {
        click(&mut app.rt, option);
    }
    click(&mut app.rt, "composer");
    enter(&mut app.rt);
    app.pump_until("the turn over", idle);
    settle(&mut app.rt);
    let texts = elements(&app.rt).texts_under("main").join("\n");
    for says in ["COLOUR", "Which colour?", "Green", "SIZES · PICK ANY", "S — Small", "L — Large", "Green, in S and L."] {
        assert!(texts.contains(says), "{says:?} in {texts}");
    }
}

/// The commands this window sent for the chat, but for what every showing asks.
fn told(app: &TestApp) -> Vec<ChatCommand> {
    let sent = app.fleet.as_ref().unwrap().sent_to("This Mac").into_iter();
    let chat = sent.filter_map(|c| if let Command::Chat { command, .. } = c { Some(command) } else { None });
    chat.filter(|c| !matches!(c, ChatCommand::Snapshot | ChatCommand::TakeReturned)).collect()
}

/// `model` saved as what new OpenCode sessions start on, at `effort`.
pub fn saved_default(app: &TestApp, model: &str, effort: Option<&str>) {
    let command = ComposerCommand::SetPick { key: default_key(Provider::OpenCode), pick: Some(pick(model, effort)) };
    app.rt.state.shared().compose_for_test(command);
}

fn pick(model: &str, effort: Option<&str>) -> Pick {
    Pick { model: Some(model.into()), effort: effort.map(str::to_owned), ultracode: None, fast: None, at_ms: 0 }
}

/// Its last reply ran on `stub/m`, and a terminal has switched it to `stub/wide` since.
#[test]
fn a_session_switched_in_a_terminal_shows_that_and_a_send_leaves_it_so() {
    let seed = Seed::new().serving("terminal").on_fleet().size(TALL);
    let mut app = seed
        .files(|config, _| {
            let doc = serde_json::json!({ "version": 1, "picks": { default_key(Provider::OpenCode): pick("stub/plain", None) } });
            std::fs::write(config.composer_json(), doc.to_string()).unwrap();
        })
        .start();
    // The other window's prompt comes later in this recording.
    let _theirs = app.service.as_ref().unwrap().hold("Say theirs");
    let store = ccm_core::testkit::opencode::Store::at(&app.root.join("opencode"));
    let session = store.titled("Stub title").id;
    let switched = r#"{"id":"wide","providerID":"stub","variant":"max"}"#;
    store.writer.execute("update session_v2 set model = ?1 where id = ?2", [switched, &session]).unwrap();
    store.writer.execute("update event_sequence set seq = seq + 1 where aggregate_id = ?1", [&session]).unwrap();
    app.ids.insert("switched".into(), session);
    app.backend.send(Command::LoadSessions);
    let id = app.sid("switched");
    app.pump_until("the switch in the list", |rt| {
        rt.state.session().rows().iter().any(|r| r.id == id && r.model.as_deref() == Some("stub/wide"))
    });
    open(&mut app, "switched");
    app.pump_until("what OpenCode offers", |rt| rt.state.session().chat_info().is_some_and(|i| !i.models.is_empty()));
    assert_eq!(app.rt.state.session().chat_chip(false), "Wide · max", "not what its last reply ran on, nor the saved default");

    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Say ours");
    enter(&mut app.rt);
    app.pump_until("the turn over", idle);
    assert!(matches!(told(&app).as_slice(), [ChatCommand::Send { .. }]), "{:?}", told(&app));
}

/// A pick is the session's own once its host has it, so what a terminal picks later stays.
#[test]
fn a_pick_goes_with_the_first_send_and_is_not_kept_beside_the_session() {
    let mut app = seed("stale").on_fleet().start();
    saved_default(&app, "stub/gone", None);
    let minted = first_send(&mut app, "Say done");
    app.pump_until("the refusal", |rt| elements(rt).has("chat-notice"));
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    let notice = tree.texts_under("chat-notice").join("\n");
    assert!(notice.contains("OpenCode couldn't start, so your message is back in the box."), "{notice}");
    assert!(notice.contains("model stub/gone is not one this CLI lists: stub/m, stub/plain, stub/wide"), "{notice}");
    assert!(!notice.contains("Retry"), "a retry would run on it too: {notice}");
    assert_eq!(box_text(&app.rt), "Say done");

    click(&mut app.rt, "model-chip");
    let (rows, shown) = app.rt.state.session().model_rows();
    assert_eq!(shown.model.as_deref(), Some("stub/gone"), "still what the next send would name");
    let at = rows.iter().position(|r| r.value == "stub/wide").unwrap_or_else(|| panic!("the folder's own list: {rows:?}"));
    app.rt.update(|s, _| s.session_mut().model_action(MenuAction::Pick(at)));
    let stored = |app: &TestApp, id: &ccm_domain::SessionId| app.rt.state.shared().composer_doc().picks.get(&session_key(id)).cloned();
    assert_eq!(stored(&app, &minted).and_then(|p| p.model).as_deref(), Some("stub/wide"));
    click(&mut app.rt, "composer");
    enter(&mut app.rt);
    app.pump_until("OpenCode's own id", |rt| rt.state.session().active_id().is_some_and(|id| id.as_str().starts_with("ses_")));
    app.pump_until("the turn over", idle);
    assert_eq!(app.rt.state.session().chat_chip(false), "Wide");
    let own = app.rt.state.session().active_id().cloned().unwrap();
    assert_eq!((stored(&app, &minted), stored(&app, &own)), (None, None), "the session has it now");
}
