//! A remote session's box while its machine is out of reach: a moment's drop says nothing, a longer one says it is
//! reconnecting, and offline the box stays typable while Send and card answers wait; the draft goes to the machine
//! once it is back, never the prompt.

use ccm_core::Command;
use ccm_domain::backend::ComposerCommand;
use ccm_domain::backend::chat::ChatCommand;
use ccm_ui::state::catalog::QUIET_MS;
use rune::{Key, Mods};

use super::{fleet, past_grace};
use crate::support::{TestApp, click, elements, press, settle, type_text};

/// Opens build-box's stale session (its stored draft in the box) past the grace.
fn offline_session(app: &mut TestApp) {
    past_grace(app);
    let id = app.fleet.clone().unwrap().session("build-box", 1);
    let key = id.to_string();
    app.pump_until("build-box's stored draft", |rt| !rt.state.session().data().composer.draft(&key).is_empty());
    app.rt.update(|s, _| s.session_mut().select(&id));
    settle(&mut app.rt);
}

#[test]
fn offline_the_box_keeps_its_draft_and_takes_typing_but_sends_nothing_until_the_machine_is_back() {
    let mut app = fleet().start();
    offline_session(&mut app);
    assert_eq!(app.rt.state.session().chat.draft.text, "When it comes back, re-run the matrix container build");
    let tree = elements(&app.rt);
    assert_eq!(
        tree.text_in("machine-offline", "text"),
        Some("build-box is offline. Your draft is kept, and its agents may still be running.")
    );
    assert!(!app.rt.state.session().chat_button().enabled, "Send waits for the machine");
    click(&mut app.rt, "composer");
    press(&mut app.rt, Key::End, Mods { cmd: true, ..Mods::default() });
    type_text(&mut app.rt, " now");
    press(&mut app.rt, Key::Enter, Mods::default());
    settle(&mut app.rt);
    assert!(
        app.rt.state.session().chat.draft.text.ends_with("build now"),
        "Return sends nothing: {:?}",
        app.rt.state.session().chat.draft.text
    );
    let fleet = app.fleet.clone().unwrap();
    click(&mut app.rt, "machine-retry");
    assert!(fleet.sent_to("build-box").iter().any(|c| matches!(c, Command::LoadSessions)), "Retry reconnects now");
    let sends = |fleet: &crate::test_app::fleet::Fleet| {
        fleet.sent_to("build-box").into_iter().filter(|c| matches!(c, Command::Chat { command: ChatCommand::Send { .. }, .. })).count()
    };
    assert_eq!(sends(&fleet), 0);
    fleet.set_online("build-box", true);
    app.pump_until("the held draft synced", |_| {
        fleet
            .sent_to("build-box")
            .iter()
            .any(|c| matches!(c, Command::Composer(ComposerCommand::SetDraft { text, .. }) if text.ends_with("build now")))
    });
    assert_eq!(sends(&fleet), 0, "the draft goes back, never as a prompt");
    assert!(app.rt.state.session().chat_button().enabled);
    assert!(!elements(&app.rt).has("machine-offline"));
}

#[test]
fn a_short_drop_says_nothing_and_a_longer_one_says_it_is_reconnecting() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let id = fleet.session("omarchy", 1);
    app.rt.update(|s, _| s.session_mut().select(&id));
    settle(&mut app.rt);
    fleet.set_online("omarchy", false);
    app.settle();
    assert!(!elements(&app.rt).has("activity-reconnecting"), "a blip shows nothing");
    app.advance_clock(QUIET_MS + 1);
    app.settle();
    let tree = elements(&app.rt);
    assert_eq!(tree.text("activity-reconnecting"), Some("Reconnecting to omarchy…"));
    assert!(!tree.has("machine-offline"));
}
