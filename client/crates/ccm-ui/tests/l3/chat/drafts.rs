//! What the box keeps: a prompt handed back is folded once app-wide and lands in one box; the draft and the model pick
//! outlive a quit (a second backend built from the first's stores); a CLI's rename takes the box with it.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::LIVE;
use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::composer::folder_key;
use ccm_ui::chat::model::{MenuAction, Scope};

use super::{box_text, chats, enter, parked, quit, settled, show};
use crate::support::{data, frames, runtime_on, second_window, sid, type_text};
use crate::transcript::first_idle;

#[test]
fn a_prompt_handed_back_lands_in_one_box_though_two_windows_show_its_session() {
    let id = sid(first_idle());
    let mut d = data("idle");
    d.returned.insert(id.clone(), vec!["kept for later".into()]);
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut main = runtime_on(Arc::clone(&backend));
    let (_, mut other) = second_window(&main, Some(id.clone()));
    show(&mut main, &id);
    frames(&mut [&mut main, &mut other]);
    frames(&mut [&mut main, &mut other]);
    // One box takes it and stores it as the session's draft, which the other window then shows: never twice.
    let boxes = [box_text(&main), box_text(&other)];
    assert!(boxes.iter().all(|b| b == "kept for later"), "{boxes:?}");
    assert_eq!(backend.composer_doc().draft(id.as_str()), "kept for later");
    assert!(backend.returned().is_empty(), "taken from the store");
}

#[test]
fn the_draft_and_the_model_pick_outlive_a_quit_and_the_pick_goes_out_before_the_next_prompt() {
    let id = sid(first_idle());
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &id);
    type_text(&mut rt, "warm up");
    enter(&mut rt);
    settled(&backend, &mut rt, &id);
    rt.update(|s, _| {
        s.open_model_menu(ccm_ui::chat::model::Part::Model);
        s.model_action(MenuAction::Pick { row: 1, scope: Scope::Session });
    });
    type_text(&mut rt, "unsent words");
    quit(&mut rt);
    let doc = backend.composer_doc();
    assert_eq!(doc.draft(id.as_str()), "unsent words", "the quit stored the box");
    let picked = doc.picks.get(id.as_str()).and_then(|p| p.model.clone());
    assert_eq!(picked.as_deref(), Some("claude-sonnet-4-5"));
    assert!(!doc.picks.contains_key("default:claude"), "this session only");

    let again = Arc::new(FakeBackend::from_data(backend.restart_seed(data("idle"))));
    let mut rt = runtime_on(Arc::clone(&again));
    show(&mut rt, &id);
    assert_eq!(box_text(&rt), "unsent words");
    enter(&mut rt);
    let sent: Vec<ChatCommand> =
        chats(&again).into_iter().map(|(_, c)| c).filter(|c| !matches!(c, ChatCommand::TakeReturned | ChatCommand::Snapshot)).collect();
    let model = ChatCommand::SetModel { model: Some("claude-sonnet-4-5".into()) };
    assert!(matches!(sent.as_slice(), [m, ChatCommand::Send { text, .. }] if *m == model && text == "unsent words"), "{sent:?}");
}

#[test]
fn a_rename_by_the_cli_takes_the_box_and_its_draft_to_the_new_id() {
    let backend = Arc::new(FakeBackend::from_data(data("agy-rekey")));
    let mut rt = runtime_on(Arc::clone(&backend));
    rt.update(|s, _| s.new_session(Provider::Agy, "/fake/code/core"));
    crate::support::settle(&mut rt);
    let Some(minted) = rt.state.active_id().cloned() else { panic!("the new session shows") };
    crate::support::click(&mut rt, "composer");
    backend.hooks().hold(&minted, LIVE);
    type_text(&mut rt, "Start fresh.");
    enter(&mut rt);
    parked(&backend, &mut rt, &minted, LIVE);
    type_text(&mut rt, "next idea");
    backend.hooks().release(&minted, LIVE);
    settled(&backend, &mut rt, &minted);
    let Some(renamed) = rt.state.active_id().filter(|id| **id != minted).cloned() else { panic!("the window follows the rename") };
    assert_eq!(box_text(&rt), "next idea");
    quit(&mut rt);
    let doc = backend.composer_doc();
    assert_eq!(doc.draft(renamed.as_str()), "next idea");
    assert_eq!(doc.draft(minted.as_str()), "", "nothing left under the old id");
}

#[test]
fn the_box_is_stored_as_its_sessions_draft_after_a_pause_in_typing() {
    let id = sid(first_idle());
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &id);
    type_text(&mut rt, "a thought");
    assert_eq!(backend.composer_doc().draft(id.as_str()), "", "not on every key");
    rt.frame(0.0);
    rt.frame(ccm_ui::tokens::chat::DRAFT_SAVE.as_secs_f64());
    assert_eq!(backend.composer_doc().draft(id.as_str()), "a thought");
    crate::transcript::open(&mut rt, ccm_core::fake::SESSION_IDS[1]);
    assert_eq!(box_text(&rt), "", "another session's box");
    crate::transcript::open(&mut rt, id.as_str());
    assert_eq!(box_text(&rt), "a thought", "back again");
}

#[test]
fn a_new_sessions_unsent_draft_waits_under_its_folder_through_a_switch_and_a_quit() {
    let folder = "/fake/code/core";
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    rt.update(|s, _| s.new_session(Provider::Claude, folder));
    crate::support::settle(&mut rt);
    crate::support::click(&mut rt, "composer");
    type_text(&mut rt, "an idea");
    crate::transcript::open(&mut rt, first_idle());
    assert_eq!(backend.composer_doc().draft(&folder_key(folder)), "an idea", "a switch parks it");
    rt.update(|s, _| s.new_session(Provider::Claude, folder));
    crate::support::settle(&mut rt);
    assert_eq!(box_text(&rt), "an idea", "the next start screen there takes it");
    crate::support::click(&mut rt, "composer");
    type_text(&mut rt, " more");
    quit(&mut rt);
    assert_eq!(backend.composer_doc().draft(&folder_key(folder)), "an idea more", "a quit parks it too");

    let again = Arc::new(FakeBackend::from_data(backend.restart_seed(data("idle"))));
    let mut rt = runtime_on(again);
    rt.update(|s, _| s.new_session(Provider::Claude, folder));
    crate::support::settle(&mut rt);
    assert_eq!(box_text(&rt), "an idea more");
}
