//! What the start screen of a workspace not made yet keeps: each window its own unsent prompt, the stash one for them all,
//! and a failed send only while its prompt is still there to send.

use ccm_domain::backend::composer::{ComposerCommand, Pick};
use ccm_domain::backend::wire::PROJECTS;
use ccm_domain::{MachineId, Provider};
use ccm_ui::WindowShell;
use ccm_ui::state::chat::lazy::{LazyStep, LazyTarget};
use rune::{Key, Mods, Runtime};

use crate::chat::start_tabs::chosen;
use crate::projects::{has, in_personal, key, leave, made, new_under, playing, project, says, send_first, went};
use crate::registry::{UNCLONED, all_stored, hold_repo, registry_seed, start};
use crate::support::{TestApp, click, cmd, elements, escape, press, settle, type_text};

/// "+ New" under Personal in a window with no `TestApp` of its own.
fn open_personal(rt: &mut Runtime<WindowShell>) {
    rt.update(|s, _| s.session_mut().open_lazy(LazyTarget::space("personal")));
    settle(rt);
}

/// Types `text` on `other`'s start screen and runs both windows until each knows it is stored.
fn type_stored(app: &mut TestApp, other: &mut Runtime<WindowShell>, text: &'static str) {
    click(other, "composer");
    type_text(other, text);
    app.pump_with(&mut [other], "the draft in both windows", |rt, others| {
        let stored = |rt: &Runtime<WindowShell>| rt.state.session().data().composer.drafts.values().any(|d| d.text == text);
        stored(rt) && stored(&*others[0])
    });
    app.rt.frame(0.0);
}

fn draft(rt: &Runtime<WindowShell>) -> &str {
    &rt.state.session().chat.draft.text
}

#[test]
fn two_windows_starting_work_in_one_place_each_keep_their_own_unsent_prompt() {
    let mut app = start(playing(registry_seed()));
    let (_, mut other) = app.second_window(None);
    new_under(&mut app, in_personal());
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "First task");
    app.pump_until("the draft stored", |rt| rt.state.shared().composer_doc().draft("lazy:personal") == "First task");
    open_personal(&mut other);
    assert_eq!(draft(&other), "", "it is another piece of work");
    type_stored(&mut app, &mut other, "Second task");
    assert_eq!((draft(&app.rt), draft(&other)), ("First task", "Second task"));

    open_personal(&mut other);
    assert_eq!(draft(&other), "Second task", "+ New again stays on this window's own");
    click(&mut other, "composer");
    press(&mut other, Key::Enter, Mods::default());
    app.pump_with(&mut [&mut other], "the second prompt", |_, others| went(&*others[0], "Second task"));
    assert_eq!((draft(&app.rt), app.rt.state.session().active_id()), ("First task", None));
    click(&mut app.rt, "composer");
    key(&mut app, Key::Enter);
    app.pump_until("the first prompt", |rt| went(rt, "First task"));
    assert_eq!(made(&app).len(), 2);
    assert!(!app.rt.state.shared().composer_doc().drafts.keys().any(|k| k.starts_with("lazy:")), "both drafts are spent");
}

#[test]
fn new_steps_through_the_unsent_prompts_no_window_shows_each_with_its_tab() {
    let mut app = start(playing(registry_seed()));
    let (_, mut other) = app.second_window(None);
    new_under(&mut app, in_personal());
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "First task");
    open_personal(&mut other);
    type_stored(&mut app, &mut other, "Second task");
    other.update(|s, _| {
        let s = s.session_mut();
        s.show_start_tab(Provider::Codex);
        s.shared().compose_for_test(ComposerCommand::SetPick { key: "lazy:personal::1#codex".into(), pick: Some(Pick::default()) });
    });
    other.update(ccm_ui::state::on_close);
    leave(&mut app);
    let shown = |app: &TestApp| (draft(&app.rt).to_owned(), app.rt.state.session().start_tab());
    let first = ("First task".to_owned(), Some(Provider::Claude));
    let second = ("Second task".to_owned(), Some(Provider::Codex));
    for want in [&first, &second, &first] {
        new_under(&mut app, in_personal());
        assert_eq!(shown(&app), *want);
    }
}

#[test]
fn a_prompt_cleared_or_replaced_before_its_send_failed_is_a_press_away_with_its_image() {
    for (typed, leaves, want) in
        [("", false, "Keep me"), ("Next one", false, "Keep me\n\nNext one"), ("Next one", true, "Keep me\n\nNext one")]
    {
        let mut app = start(playing(registry_seed()));
        let held = hold_repo(&app, "wb");
        new_under(&mut app, project(UNCLONED));
        let png = rune::ClipboardImage::from_rgba(1, 1, &[255, 0, 0, 255]).unwrap().png().to_vec();
        app.rt.update(move |s, _| s.session_mut().attach(Some("shot.png".into()), &png));
        send_first(&mut app, "Keep me");
        clear_box(&mut app);
        app.rt.update(|s, _| s.session_mut().remove_attachment(0));
        type_text(&mut app.rt, typed);
        drop(held);
        app.pump_until("the failure", |rt| elements(rt).has("lazy-failed"));
        assert_eq!((draft(&app.rt), app.rt.state.session().chat.attachments.len()), (typed, 0), "what was typed since is left alone");
        if leaves {
            leave(&mut app);
            new_under(&mut app, project(UNCLONED));
            assert_eq!((draft(&app.rt), app.rt.state.session().chat.attachments.len()), (typed, 0));
        }
        click(&mut app.rt, "lazy-restore");
        settle(&mut app.rt);
        assert_eq!((draft(&app.rt), app.rt.state.session().chat.attachments.len()), (want, 1));
        assert!(!has(&app, "lazy-restore") && has(&app, "lazy-again"));
    }
}

#[test]
fn a_failed_send_no_window_shows_is_a_press_of_new_away_from_another_draft() {
    let mut app = start(playing(registry_seed()));
    let (_, mut other) = app.second_window(None);
    failed_send(&mut app, "Failed");
    let target = app.rt.state.session().chat.lazy.as_ref().map(|l| l.target.clone()).unwrap();
    let new = |rt: &mut Runtime<WindowShell>| {
        let target = target.clone();
        rt.update(move |s, _| s.session_mut().open_lazy(target));
        settle(rt);
    };
    new(&mut other);
    type_stored(&mut app, &mut other, "Mine");
    leave(&mut app);
    new(&mut other);
    assert!(elements(&other).has("lazy-failed"));
    assert_eq!(draft(&other), "Failed");
    new(&mut other);
    assert!(!elements(&other).has("lazy-failed"));
    assert_eq!(draft(&other), "Mine");
}

#[test]
fn a_prompt_stashed_on_one_window_s_start_screen_is_on_the_other_s() {
    let mut app = start(playing(registry_seed()));
    let (_, mut other) = app.second_window(None);
    new_under(&mut app, in_personal());
    open_personal(&mut other);
    type_stored(&mut app, &mut other, "For later");
    other.update(|s, _| assert!(s.session_mut().stash_current()));
    settle(&mut app.rt);
    assert_eq!((app.rt.state.session().stash_count(), other.state.session().stash_count()), (1, 1));
    let id = app.rt.state.session().stashes()[0].id.clone();
    app.rt.update(move |s, _| s.session_mut().pop_stash(&id));
    settle(&mut app.rt);
    assert_eq!((draft(&app.rt), app.rt.state.session().stash_count()), ("For later", 0));
}

/// A send from "+ New" under a repo whose clone fails.
fn failed_send(app: &mut TestApp, text: &str) {
    new_under(app, project(UNCLONED));
    send_first(app, text);
    app.pump_until("the failure", |rt| elements(rt).has("lazy-again"));
}

fn clear_box(app: &mut TestApp) {
    click(&mut app.rt, "composer");
    cmd(&mut app.rt, 'a');
    key(app, Key::Backspace);
    settle(&mut app.rt);
    assert_eq!(draft(&app.rt), "");
}

#[test]
fn a_failed_send_whose_prompt_was_dropped_offers_no_retry_and_is_gone_the_next_time() {
    for close in [false, true] {
        let mut app = start(playing(registry_seed()));
        let (_, mut other) = app.second_window(None);
        failed_send(&mut app, "Never mind");
        clear_box(&mut app);
        assert!(has(&app, "lazy-failed") && has(&app, "lazy-copy"), "the reason can still be read");
        assert!(!has(&app, "lazy-again"), "there is nothing to try again");
        assert_eq!(says(&app, "lazy-note"), "Nothing was sent.");
        type_text(&mut app.rt, "After all");
        assert!(has(&app, "lazy-again"));
        clear_box(&mut app);
        let target = app.rt.state.session().chat.lazy.as_ref().map(|l| l.target.clone()).unwrap();
        if close {
            app.rt.update(ccm_ui::state::on_close);
        } else {
            leave(&mut app);
        }
        other.update(move |s, _| s.session_mut().open_lazy(target));
        settle(&mut other);
        assert!(!elements(&other).has("lazy-failed"), "closed: {close}");
    }
}

#[test]
fn try_again_checks_the_box_as_return_does() {
    let mut app = start(playing(registry_seed()));
    failed_send(&mut app, "Try me");
    let before = all_stored(&app);
    clear_box(&mut app);
    type_text(&mut app.rt, "/model");
    escape(&mut app.rt);
    click(&mut app.rt, "lazy-again");
    settle(&mut app.rt);
    assert!(app.rt.state.session().chat.model.is_some(), "/model opens the model menu");
    assert!(matches!(app.rt.state.session().lazy_step(), Some(LazyStep::Failed { .. })), "and sends nothing");
    assert_eq!((all_stored(&app), made(&app).len()), (before, 0));
}

#[test]
fn work_not_made_yet_opens_on_no_tab_its_machine_cannot_run() {
    let mut app = start(playing(registry_seed()).on_fleet().settings(|c| c.ui.default_new_provider = Provider::OpenCode));
    new_under(&mut app, in_personal());
    assert_eq!(app.rt.state.session().start_tab(), Some(Provider::OpenCode));
    leave(&mut app);
    app.fleet.as_ref().unwrap().local_offers(&["attach", PROJECTS]);
    app.pump_until("This Mac's capabilities", |rt| !rt.state.session().data().runs(&MachineId::Local, Provider::OpenCode));
    new_under(&mut app, in_personal());
    assert_eq!((app.rt.state.session().active_id(), app.rt.state.session().start_tab()), (None, Some(Provider::Claude)));
}

/// No session of it exists yet that could name a provider, so the tab itself asks for what that offers.
#[test]
fn a_tab_is_turned_to_for_work_that_has_no_session_yet() {
    let mut app = start(playing(registry_seed()).on_fleet());
    new_under(&mut app, in_personal());
    app.rt.update(|s, _| s.session_mut().model_tab(Provider::OpenCode));
    assert_eq!((app.rt.state.session().active_id(), app.rt.state.session().start_tab()), (None, Some(Provider::OpenCode)));
    assert_eq!(chosen(&app), [Provider::OpenCode]);
}

#[test]
fn a_start_screen_reopened_has_its_unsent_image_once() {
    let mut app = start(playing(registry_seed()));
    new_under(&mut app, in_personal());
    let png = rune::ClipboardImage::from_rgba(1, 1, &[255, 0, 0, 255]).unwrap().png().to_vec();
    app.rt.update(move |s, _| s.session_mut().attach(Some("shot.png".into()), &png));
    for _ in 0..2 {
        leave(&mut app);
        assert!(app.rt.state.session().chat.attachments.is_empty());
        new_under(&mut app, in_personal());
        settle(&mut app.rt);
        assert_eq!((draft(&app.rt), app.rt.state.session().chat.attachments.len()), ("", 1), "an image alone holds its seat");
    }
    key(&mut app, Key::Enter);
    app.pump_until("the prompt with its image", |rt| {
        rt.state.session().chat().is_some_and(|c| c.live.prompts().iter().any(|p| p.images.len() == 1))
    });
    assert!(app.rt.state.shared().composer_doc().drafts.is_empty(), "the draft is spent");
}
