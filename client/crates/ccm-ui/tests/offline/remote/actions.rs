//! What an action does at a remote whose connection is in doubt: a send or a start waits for a machine that answers
//! now (not one inside the display's grace), a transcript closes on the machine that opened it, a draft the dead
//! connection swallowed goes again, the browser asks again after a reconnect, a start screen offers that machine's
//! models, and a delete reports the sessions an offline machine kept.

use ccm_core::Command;
use ccm_domain::backend::ComposerCommand;
use ccm_domain::backend::chat::{ChatCommand, ChatInfo, ModelChoice};
use ccm_domain::{Event, Provider};
use ccm_ui::state::{Menu, Surface};
use rune::{Key, Mods};

use super::{fleet, past_grace};
use crate::support::{TestApp, click, press, settle, type_text};

fn show(app: &mut TestApp, label: &str, at: usize) -> ccm_domain::SessionId {
    let id = app.fleet.clone().unwrap().session(label, at);
    app.rt.update(|s, _| s.session_mut().select(&id));
    settle(&mut app.rt);
    id
}

fn sends(app: &TestApp, label: &str) -> usize {
    let fleet = app.fleet.clone().unwrap();
    fleet.sent_to(label).iter().filter(|c| matches!(c, Command::Chat { command: ChatCommand::Send { .. }, .. })).count()
}

#[test]
fn a_transcript_closes_on_the_machine_that_opened_it() {
    let mut app = fleet().start();
    app.settle();
    show(&mut app, "omarchy", 0);
    let fleet = app.fleet.clone().unwrap();
    let opened =
        fleet.sent_to("omarchy").iter().find_map(|c| if let Command::OpenTranscript { view, .. } = c { Some(*view) } else { None });
    let local = app.rt.state.session().rows().iter().find(|r| r.machine == ccm_domain::MachineId::Local).map(|r| r.id.clone()).unwrap();
    app.rt.update(|s, _| s.session_mut().select(&local));
    settle(&mut app.rt);
    let closed = |label: &str| fleet.sent_to(label).iter().any(|c| matches!(c, Command::CloseTranscript { view } if Some(*view) == opened));
    assert!(closed("omarchy"), "omarchy drops the view it serves");
    assert!(!closed("This Mac"));
}

#[test]
fn within_the_grace_a_dropped_machine_reads_up_but_takes_no_send() {
    let mut app = fleet().start();
    app.settle();
    show(&mut app, "omarchy", 1);
    app.fleet.clone().unwrap().set_online("omarchy", false);
    app.settle();
    assert_eq!(app.rt.state.session().active_link(), ccm_ui::state::catalog::Link::Up, "a blip shows nothing");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "run it again");
    press(&mut app.rt, Key::Enter, Mods::default());
    settle(&mut app.rt);
    assert_eq!(sends(&app, "omarchy"), 0, "nothing is sent into a connection that is down");
    assert_eq!(app.rt.state.session().chat.draft.text, "run it again", "the box keeps it");
    assert!(!app.rt.state.session().chat_button().enabled);
}

#[test]
fn a_draft_the_dead_connection_swallowed_reaches_the_machine_after_it_reattaches() {
    let mut app = fleet().start();
    app.settle();
    let id = show(&mut app, "omarchy", 1);
    let fleet = app.fleet.clone().unwrap();
    fleet.sever("omarchy");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "kept across the drop");
    let typed = |c: &Command| matches!(c, Command::Composer(ComposerCommand::SetDraft { text, .. }) if text == "kept across the drop");
    app.pump_until("the draft written", |_| fleet.sent_to("omarchy").iter().any(typed));
    fleet.set_online("omarchy", false);
    app.settle();
    fleet.set_online("omarchy", true);
    app.pump_until("the draft written again", |_| fleet.sent_to("omarchy").iter().filter(|c| typed(c)).count() >= 2);
    let key = id.to_string();
    app.pump_until("omarchy's own document holds it", |rt| {
        rt.state.session().data().docs_of(&fleet.id_of("omarchy")).is_some_and(|d| d.composer.draft(&key) == "kept across the drop")
    });
    assert_eq!(app.rt.state.session().chat.draft.text, "kept across the drop");
}

#[test]
fn a_remote_start_screen_offers_that_machines_models() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let model: ModelChoice = serde_json::from_value(serde_json::json!({"id": "linux-only", "label": "Linux Only", "efforts": []})).unwrap();
    let info = ChatInfo { provider: Provider::Claude, models: vec![model], ..ChatInfo::default() };
    fleet.push("omarchy", Event::ProviderInfo { info });
    app.settle();
    click(&mut app.rt, "new-session");
    let at = app.rt.state.session().menu_items(Menu::NewSession).iter().position(|i| i.label == "~/my/Dev/beeper-clone").unwrap();
    app.rt.update(|s, _| s.session_mut().menu.cursor = at);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the start screen", |rt| rt.state.session().chat_start().is_some());
    assert_eq!(app.rt.state.session().start_tab(), Some(Provider::Claude));
    let models: Vec<String> =
        app.rt.state.session().chat_info().map(|i| i.models.iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
    assert_eq!(models, ["linux-only"], "omarchy's CLI, not This Mac's");
}

#[test]
fn the_browser_asks_again_once_its_machine_reconnects_and_starts_only_while_it_answers() {
    let mut app = fleet().start();
    past_grace(&mut app);
    click(&mut app.rt, "new-session");
    let at = app.rt.state.session().menu_items(Menu::NewSession).iter().position(|i| i.label == "Browse omarchy…").unwrap();
    app.rt.update(|s, _| s.session_mut().menu.cursor = at);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("omarchy's home listed", |rt| rt.state.session().menu_items(Menu::Browse).len() > 2);
    let fleet = app.fleet.clone().unwrap();
    let asks = || fleet.sent_to("omarchy").iter().filter(|c| matches!(c, Command::ListDirs { .. })).count();
    let before = asks();
    fleet.set_online("omarchy", false);
    app.settle();
    let items = app.rt.state.session().menu_items(Menu::Browse);
    assert!(!items[0].enabled, "no session starts on a machine that does not answer");
    assert_eq!(items[1].label, "omarchy is offline");
    fleet.set_online("omarchy", true);
    app.pump_until("listed again", |rt| rt.state.session().menu_items(Menu::Browse).len() > 2);
    assert_eq!(asks(), before + 1, "the browser asked again rather than wait for an answer the drop lost");
    assert!(app.rt.state.session().menu_items(Menu::Browse)[0].enabled);
}

#[test]
fn a_delete_across_machines_reports_what_an_offline_machine_kept() {
    let mut app = fleet().start();
    past_grace(&mut app);
    let fleet = app.fleet.clone().unwrap();
    let (here, gone) = (fleet.session("omarchy", 0), fleet.session("build-box", 0));
    app.rt.update(|s, _| {
        s.session_mut().ask_delete_of(vec![here.clone(), gone.clone()]);
        s.session_mut().confirm_delete(vec![here.clone(), gone.clone()]);
    });
    app.pump_until("omarchy's answer", |rt| rt.state.session().rows().iter().all(|r| r.id != here));
    let report = app.rt.state.session().delete_report().cloned().unwrap();
    assert!(report.sessions.contains(&here));
    assert_eq!(report.refused, [(gone, "build-box is offline".to_owned())]);
    assert!(app.rt.state.session().overlays.layers().iter().all(|l| !matches!(l.surface, Surface::ConfirmDelete(_))));
}
