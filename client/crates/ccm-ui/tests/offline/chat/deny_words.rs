//! Words typed on a permission card reach the CLI only where its answer carries them. Claude's deny takes a `message`,
//! so Enter with text denies with it; Codex's approvals (`codex-wire/ask-command`) and Antigravity's
//! `session/request_permission` (`agy-wire/acp-session`) take an option and nothing else, so their cards never invite
//! words: text in the box answers nothing and stays there, a number in the box is text too, and numbers pick rows only
//! on the card Shift+Tab focused.

use ccm_domain::Provider;
use ccm_domain::backend::chat::RunState;
use ccm_ui::WindowShell;
use rune::{Key, Mods, Runtime};

use super::{ANSWER, HOSTED, box_text, enter, hosting, on_wire, past_dwell};
use crate::support::{Replay, SHIFT, Seed, TALL, TestApp, click, elements, new_session, press, type_text};

const WORDS: &str = "use a temp dir instead";

/// What a card says anywhere on it.
fn card_text(rt: &Runtime<WindowShell>) -> String {
    elements(rt).texts_under("chat-card").join("\n")
}

/// What `cli` was sent past its handshakes: the app also asks it for its models, in a run of its own that logs here too.
fn stdin(app: &TestApp, cli: &str) -> String {
    let log = std::fs::read_to_string(app.config.path().join(format!("cli/stdin-{cli}.log"))).unwrap_or_default();
    let handshake = |line: &str| ["initialize", "initialized", "model/list"].iter().any(|m| line.contains(&format!("\"method\":\"{m}\"")));
    log.lines().filter(|line| !handshake(line)).collect::<Vec<_>>().join("\n")
}

/// Backspace until the box is empty.
fn clear_box(app: &mut TestApp) {
    for _ in 0..box_text(&app.rt).chars().count() {
        press(&mut app.rt, Key::Backspace, Mods::default());
    }
    assert_eq!(box_text(&app.rt), "");
}

/// Words on a card whose CLI takes none: nothing goes out, the words stay in the box with a line saying why, and the
/// card waits; a number typed in the emptied box is text, and one on the card Shift+Tab focused picks its row.
fn words_stay_and_the_focused_card_takes_numbers(app: &mut TestApp, who: &str, cli: &str, picked: &str) {
    assert_eq!(app.rt.state.session().chat_placeholder(), "Choose one of the options above", "{who}: no invitation to type");
    assert!(!card_text(&app.rt).contains("type below"), "{who}: no row says typing denies: {}", card_text(&app.rt));
    past_dwell(app);
    let before = stdin(app, cli);
    type_text(&mut app.rt, WORDS);
    enter(&mut app.rt);
    app.rt.frame(0.0);
    let line = app.rt.state.session().chat.line.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    assert!(line.starts_with(&format!("{who} takes no words")), "{who}: the line says why: {line:?}");
    assert_eq!(box_text(&app.rt), WORDS, "{who}: the words stay in the box");
    assert!(app.rt.find("chat-card").is_some(), "{who}: the card still waits");
    assert_eq!(stdin(app, cli), before, "{who}: nothing went to the CLI");
    clear_box(app);
    type_text(&mut app.rt, "1");
    app.rt.frame(0.0);
    assert_eq!(box_text(&app.rt), "1", "{who}: a number in the box is text, never Allow");
    assert_eq!(stdin(app, cli), before, "{who}: nothing went to the CLI");
    clear_box(app);
    press(&mut app.rt, Key::Tab, SHIFT);
    press(&mut app.rt, Key::Text("2".into()), Mods::default());
    let sent = ccm_core::timing::poll_until(crate::test_app::NEVER, || stdin(app, cli).contains(picked));
    assert!(sent, "{who}: on the focused card 2 picks the second row, {picked}: {}", stdin(app, cli));
}

#[test]
fn claude_takes_words_typed_on_its_permission_as_the_deny_s_message() {
    let mut app = hosting(Seed::new(), "claude-wire/perm-bash");
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.until_host(HOSTED, ccm_domain::SessionState::AwaitingInput);
    app.pump_until("the card", |rt| rt.find("card-option-0").is_some());
    assert_eq!(app.rt.state.session().chat_placeholder(), "Or say what Claude should do instead…");
    assert!(card_text(&app.rt).contains("type below to say what to do instead"), "{}", card_text(&app.rt));
    past_dwell(&mut app);
    type_text(&mut app.rt, WORDS);
    enter(&mut app.rt);
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1);
    let wire = app.wire(HOSTED);
    assert!(wire.contains("\"behavior\":\"deny\"") && wire.contains(WORDS), "the deny carries the words: {wire}");
}

#[test]
fn words_on_a_codex_approval_stay_in_the_box_and_the_focused_card_s_2_picks_deny_and_stop() {
    let mut app = super::codex::at_card("codex-wire/ask-command-0.175.0", super::codex::COMMAND_PROMPT);
    words_stay_and_the_focused_card_takes_numbers(&mut app, "Codex", "codex", r#"{"id":0,"result":{"decision":"cancel"}}"#);
}

#[test]
fn words_on_an_antigravity_permission_stay_in_the_box_and_the_focused_card_s_2_picks_deny() {
    let seed = Seed::new().size(TALL).settings(|c| c.ui.default_new_provider = Provider::Agy);
    let mut app = seed.replay_agy(Replay::new("agy-wire/acp-session")).start();
    new_session(&mut app.rt);
    app.pump_until("the new session", |rt| elements(rt).has("start-title"));
    let minted = app.rt.state.session().active_id().cloned();
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Reply hi.");
    enter(&mut app.rt);
    app.pump_until("the first turn over on agy's own id", move |rt| {
        rt.state.session().active_id() != minted.as_ref() && rt.state.session().chat().is_some_and(|c| c.run == RunState::Idle)
    });
    type_text(&mut app.rt, "Run echo hi.");
    enter(&mut app.rt);
    app.pump_until("Antigravity's card", |rt| rt.find("card-option-0").is_some());
    words_stay_and_the_focused_card_takes_numbers(&mut app, "Antigravity", "agy", r#""optionId":"deny""#);
}
