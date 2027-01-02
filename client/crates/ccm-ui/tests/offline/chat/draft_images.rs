//! An unsent draft's images: they stay with their session's draft through a switch, an automation's page, a start screen,
//! a restart and a hand-back no window saw, however far their files were read by then, and a file goes only with the last
//! draft or stash naming it.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ccm_core::persist::{ComposerStore, StashBlobStore, stash_blob_name};
use ccm_domain::MachineId;
use ccm_domain::SessionState::Running;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::composer::{ComposerCommand, StashAttachment, folder_key, session_key};
use ccm_ui::WindowShell;
use ccm_ui::state::catalog::Picture;
use rune::Runtime;

use super::images::{attached, paste};
use super::{HOSTED, box_text, enter, hosting, next_run, queue, queued_in_host, quit, sent, show};
use crate::automations::fixture::{on_tab, overview, pinned, run_page};
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, cmd, elements, settle, type_text};
use crate::test_app::NEVER;
use crate::test_app::screenshots::png;

const TRACE: &str = "claude-wire/turn-reply";
const OTHER: &str = "inbox/login";

fn images(rt: &Runtime<WindowShell>) -> Vec<ImageAttachment> {
    rt.state.session().chat.attachments.iter().map(|a| a.image.clone()).collect()
}

/// Every image on the box has its chip, with its picture in the window's own cache.
fn drawn(rt: &Runtime<WindowShell>) -> bool {
    let (s, tree) = (rt.state.session(), elements(rt));
    let count = s.chat.attachments.len();
    count > 0 && (0..count).all(|at| tree.has(&format!("attachment-{at}")) && s.attachment_thumb(at).is_some_and(|t| t.image.is_some()))
}

/// A `side`×`side` image pasted onto the box, which held `before`.
fn pasted(app: &mut TestApp, side: u32, before: usize) -> ImageAttachment {
    paste(app, side);
    attached(app, before + 1);
    images(&app.rt).remove(before)
}

/// An image on disk that this run has not read, as a draft names it.
fn cold(app: &TestApp, side: u32) -> (StashAttachment, ImageAttachment) {
    let bytes = png(side, side, 0);
    let image = ImageAttachment { media_type: "image/png".into(), base64: STANDARD.encode(&bytes) };
    let blob = stash_blob_name(&bytes, "image/png");
    StashBlobStore::new(app.config.stash_attachments_dir()).write(&blob, &image).unwrap_or_else(|e| panic!("{e}"));
    (StashAttachment { blob, name: Some("shot.png".into()), media_type: "image/png".into(), bytes: bytes.len() }, image)
}

fn store(app: &mut TestApp, key: String, text: &str, attachments: Vec<StashAttachment>) {
    let text = text.to_owned();
    app.rt.update(move |s, _| s.shared().compose_for_test(ComposerCommand::SetDraft { key, text, attachments }));
    settle(&mut app.rt);
}

/// A cold image in `HOSTED`'s stored draft, another session shown.
fn cold_draft(text: &str) -> (TestApp, StashAttachment, ImageAttachment) {
    let mut app = Seed::new().replay(HOSTED, Replay::new(TRACE)).start();
    show(&mut app, OTHER);
    let (att, image) = cold(&app, 9);
    let key = session_key(&app.sid(HOSTED));
    store(&mut app, key, text, vec![att.clone()]);
    (app, att, image)
}

fn stored(app: &TestApp, name: &str) -> (String, usize) {
    let doc = app.rt.state.shared().composer_doc();
    let key = session_key(&app.sid(name));
    (doc.draft(&key).to_owned(), doc.draft_attachments(&key).len())
}

/// How many image files the config folder holds, once that is `want`.
fn files(app: &TestApp, want: usize) -> usize {
    let count = || std::fs::read_dir(app.config.stash_attachments_dir()).into_iter().flatten().flatten().count();
    ccm_core::timing::poll_until(NEVER, || count() == want);
    count()
}

#[test]
fn a_drafts_images_come_back_with_it_after_another_session_and_a_removed_one_does_not() {
    let mut app = hosting(Seed::new(), TRACE);
    type_text(&mut app.rt, "look at these");
    let (first, second) = (pasted(&mut app, 4, 0), pasted(&mut app, 6, 1));
    show(&mut app, OTHER);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt).len()), ("", 0), "another session's box is its own");
    show(&mut app, HOSTED);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt)), ("look at these", vec![first, second.clone()]));
    assert!(drawn(&app.rt), "their thumbnails are drawn again");

    app.rt.update(|s, _| s.session_mut().remove_attachment(0));
    show(&mut app, OTHER);
    show(&mut app, HOSTED);
    assert_eq!(images(&app.rt), [second]);
    assert_eq!(files(&app, 1), 1, "the removed one's file is gone");
    enter(&mut app.rt);
    show(&mut app, OTHER);
    show(&mut app, HOSTED);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt).len(), files(&app, 0)), ("", 0, 0), "sent, nothing of it stays");
}

#[test]
fn an_image_alone_is_a_draft_its_row_shows_and_its_box_gets_back() {
    let mut app = hosting(Seed::new(), TRACE);
    let (id, row) = (app.sid(HOSTED), app.row(HOSTED));
    let image = pasted(&mut app, 4, 0);
    show(&mut app, OTHER);
    assert!(app.rt.state.session().has_draft(&id));
    assert_eq!(elements(&app.rt).label_in(&row, "draft"), Some("Unsent draft"));
    show(&mut app, HOSTED);
    assert_eq!((images(&app.rt), drawn(&app.rt)), (vec![image], true));
    app.rt.update(|s, _| s.session_mut().remove_attachment(0));
    show(&mut app, OTHER);
    assert!(!app.rt.state.session().has_draft(&id));
}

#[test]
fn the_automations_tab_and_its_pages_leave_a_sessions_images_alone() {
    let mut app = pinned().start();
    on_tab(&mut app);
    let id =
        app.rt.state.session().rows().iter().find(|r| r.automation.is_none()).map(|r| r.id.clone()).unwrap_or_else(|| panic!("a session"));
    let open = |app: &mut TestApp| {
        let id = id.clone();
        app.rt.update(move |s, _| s.session_mut().select(&id));
        settle(&mut app.rt);
    };
    open(&mut app);
    cmd(&mut app.rt, '1');
    settle(&mut app.rt);
    let bytes = png(5, 5, 0);
    app.rt.update(move |s, _| {
        let s = s.session_mut();
        s.attach(Some("shot.png".into()), &bytes);
        s.chat.draft.insert("mid thought");
        s.composer_changed();
    });
    settle(&mut app.rt);
    let image = images(&app.rt);

    on_tab(&mut app);
    assert_eq!((images(&app.rt), drawn(&app.rt)), (image.clone(), true), "the tab alone leaves the box on screen");
    cmd(&mut app.rt, '1');
    settle(&mut app.rt);
    assert_eq!((images(&app.rt), drawn(&app.rt)), (image.clone(), true));

    overview(&mut app, 2);
    assert!(app.rt.state.session().chat.attachments.is_empty() && app.rt.state.session().has_draft(&id));
    open(&mut app);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt), drawn(&app.rt)), ("mid thought", image.clone(), true), "from an overview");
    run_page(&mut app, 2, 8);
    open(&mut app);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt), drawn(&app.rt)), ("mid thought", image.clone(), true), "from a run");
    app.rt.update(|s, _| s.session_mut().open_lazy(ccm_ui::state::chat::lazy::LazyTarget::space("personal").automating()));
    settle(&mut app.rt);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt).len()), ("", 0));
    open(&mut app);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt), drawn(&app.rt)), ("mid thought", image, true), "from + New");
}

#[test]
fn a_drafts_images_survive_a_quit_and_the_next_launch_reads_them() {
    let mut app = hosting(Seed::new(), TRACE);
    type_text(&mut app.rt, "after the restart");
    let image = pasted(&mut app, 4, 0);
    quit(&mut app.rt);
    assert_eq!(files(&app, 1), 1);

    let mut next = next_run(&app, Seed::new()).replay(HOSTED, Replay::new(TRACE)).start();
    show(&mut next, HOSTED);
    attached(&mut next, 1);
    settle(&mut next.rt);
    assert_eq!((box_text(&next.rt).as_str(), images(&next.rt), drawn(&next.rt)), ("after the restart", vec![image], true));
    assert!(next.rt.state.session().chat.line.is_none());
    assert_eq!(files(&next, 1), 1, "restoring a draft leaves its file");
}

#[test]
fn leaving_or_editing_before_the_images_are_read_keeps_them_in_the_draft() {
    let (mut app, att, image) = cold_draft("half");
    let (hosted, other) = (app.sid(HOSTED), app.sid(OTHER));
    // One update each: no frame folds the read in between.
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.select(&hosted);
        assert!(s.chat.attachments.is_empty(), "still to be read");
        assert!(s.box_has_content() && s.has_draft(&hosted));
        s.select(&other);
    });
    assert_eq!(stored(&app, HOSTED), ("half".into(), 1), "leaving at once stores nothing less");
    app.pump_until("the read", |rt| matches!(rt.state.shared().stash_blob_for_test(&MachineId::Local, &att.blob), Some(Picture::Read(_))));
    assert!(images(&app.rt).is_empty(), "a late read lands in no other box");

    let (mut app, _, _) = cold_draft("half");
    let hosted = app.sid(HOSTED);
    let bytes = png(5, 5, 1);
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.select(&hosted);
        s.chat.draft.insert(" and more");
        s.composer_changed();
        s.attach(None, &bytes);
        assert_eq!(s.chat.attachments.len(), 1);
    });
    assert_eq!(stored(&app, HOSTED), ("half and more".into(), 2), "what was attached meanwhile joins them");
    attached(&mut app, 2);
    settle(&mut app.rt);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt).remove(0)), ("half and more", image), "ahead of the new one");
    assert_eq!(files(&app, 2), 2);
}

#[test]
fn a_send_before_the_images_are_read_waits_for_them_unless_told_to_go_without() {
    let (mut app, _, image) = cold_draft("what is this?");
    let hosted = app.sid(HOSTED);
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.select(&hosted);
        assert!(s.submit(false).is_none());
        assert!(s.chat.line.as_ref().is_some_and(|l| l.send_anyway && l.text.contains("not loaded yet")), "{:?}", s.chat.line);
        assert_eq!(s.chat.draft.text, "what is this?");
    });
    attached(&mut app, 1);
    assert_eq!(images(&app.rt), [image]);

    let (mut app, _, _) = cold_draft("never mind it");
    let hosted = app.sid(HOSTED);
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.select(&hosted);
        assert!(s.submit(true).is_some());
    });
    settle(&mut app.rt);
    assert_eq!((stored(&app, HOSTED), images(&app.rt).len(), files(&app, 0)), ((String::new(), 0), 0, 0), "the draft is spent");

    let (mut app, _, _) = cold_draft("");
    let hosted = app.sid(HOSTED);
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.select(&hosted);
        assert!(s.submit(true).is_none(), "with nothing else there is nothing to send");
        assert!(s.chat.line.as_ref().is_some_and(|l| !l.send_anyway));
    });
    assert_eq!(stored(&app, HOSTED).1, 1);
}

#[test]
fn an_image_gone_from_disk_leaves_the_rest_of_its_draft_and_the_line_says_so() {
    let (mut app, kept, image) = cold_draft("two shots");
    let gone = StashAttachment { blob: format!("{}.png", "e".repeat(64)), ..kept.clone() };
    let key = session_key(&app.sid(HOSTED));
    store(&mut app, key, "two shots", vec![gone, kept]);
    show(&mut app, HOSTED);
    attached(&mut app, 1);
    settle(&mut app.rt);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt)), ("two shots", vec![image]));
    let line = app.rt.state.session().chat.line.as_ref().map(|l| l.text.clone());
    assert_eq!(line.as_deref(), Some("1 image of this draft could not be found (shot.png)."));
    assert_eq!(stored(&app, HOSTED).1, 1, "the draft names only what is there");
}

#[test]
fn an_image_that_fails_to_read_stays_in_the_draft_and_shows_once_it_reads() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, att, image) = cold_draft("locked");
    let file = app.config.stash_attachments_dir().join(&att.blob);
    let readable = |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap_or_else(|e| panic!("{e}"));
    readable(0o000);
    show(&mut app, HOSTED);
    app.pump_until("the failed read told", |rt| rt.state.session().chat.line.is_some());
    type_text(&mut app.rt, " up");
    show(&mut app, OTHER);
    assert_eq!(stored(&app, HOSTED), ("locked up".into(), 1), "an edit keeps what could not be read");
    readable(0o644);
    show(&mut app, HOSTED);
    attached(&mut app, 1);
    assert_eq!(images(&app.rt), [image], "showing it again reads it again");
}

#[test]
fn an_unreadable_image_and_a_missing_one_are_both_told() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, locked, _) = cold_draft("two shots");
    let file = app.config.stash_attachments_dir().join(&locked.blob);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap_or_else(|e| panic!("{e}"));
    let gone = StashAttachment { blob: format!("{}.png", "e".repeat(64)), name: Some("gone.png".into()), ..locked.clone() };
    let key = session_key(&app.sid(HOSTED));
    store(&mut app, key, "two shots", vec![gone, locked]);
    show(&mut app, HOSTED);
    app.pump_until("the line", |rt| rt.state.session().chat.line.is_some());
    let line = app.rt.state.session().chat.line.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    assert!(line.contains("1 image of this draft could not be found (gone.png)."), "{line}");
    assert!(line.contains("Couldn't read shot.png") && line.contains("It stays in this draft"), "{line}");
    assert_eq!(stored(&app, HOSTED).1, 1, "only the missing one leaves the draft");
}

#[test]
fn a_refused_send_without_the_unread_images_keeps_them_in_the_draft() {
    let (mut app, _, image) = cold_draft("half");
    let (hosted, other) = (app.sid(HOSTED), app.sid(OTHER));
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.select(&hosted);
        s.chat.draft.replace_text("x".repeat(33 * 1024 * 1024));
        assert!(s.submit(true).is_none());
        assert!(s.chat.line.as_ref().is_some_and(|l| l.text.contains("32 MiB")), "{:?}", s.chat.line);
        s.chat.draft.replace_text("shorter".to_owned());
        s.composer_changed();
        s.select(&other);
    });
    assert_eq!(stored(&app, HOSTED), ("shorter".into(), 1), "too large to send, so nothing went");
    show(&mut app, HOSTED);
    attached(&mut app, 1);
    assert_eq!(images(&app.rt), [image]);
}

#[test]
fn a_start_screen_refused_for_its_archived_repo_keeps_the_images_it_had_not_read() {
    use crate::registry::{pid, put_away, registry_seed, start};
    use ccm_ui::state::chat::lazy::LazyTarget;
    let mut app = start(registry_seed());
    put_away(&mut app, "cm");
    app.pump_until("the repo archived", |rt| {
        rt.state.session().data().projects.repo(&pid("cm")).is_some_and(|r| r.archived_at_ms.is_some())
    });
    let target = LazyTarget { space: "personal".into(), repo: Some(pid("cm")), seat: 0, automation: false };
    let (att, image) = cold(&app, 9);
    let key = target.key();
    store(&mut app, key.clone(), "start here", vec![att]);
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.open_lazy(target);
        assert!(s.chat.attachments.is_empty() && s.box_has_content(), "still to be read");
        assert!(s.submit(true).is_none());
        assert!(s.refused_start().is_some(), "its repo is put away");
        s.chat.draft.insert(" please");
        s.composer_changed();
    });
    attached(&mut app, 1);
    assert_eq!(images(&app.rt), [image]);
    app.pump_until("the edit stored", |rt| rt.state.shared().composer_doc().draft(&key) == "start here please");
    assert_eq!(app.rt.state.shared().composer_doc().draft_attachments(&key).len(), 1);
}

#[test]
fn an_image_attached_in_another_window_leaves_this_ones_caret_and_selection() {
    let mut app = hosting(Seed::new(), TRACE);
    let (_, mut other) = app.second_window(Some(app.sid(HOSTED)));
    app.pump_with(&mut [&mut other], "the other window's box", |_, others| others[0].find("composer").is_some());
    type_text(&mut app.rt, "one two three");
    app.pump_with(&mut [&mut other], "the text in both", |_, others| box_text(&*others[0]) == "one two three");
    app.rt.update(|s, _| s.session_mut().chat.draft.set_selection(4, 7));
    let bytes = png(5, 5, 0);
    other.update(|s, _| s.session_mut().attach(None, &bytes));
    app.pump_with(&mut [&mut other], "the image in this box", |rt, _| images(rt).len() == 1);
    assert_eq!(app.rt.state.session().chat.draft.range(), (4, 7));
    other.update(|s, _| s.session_mut().remove_attachment(0));
    app.pump_with(&mut [&mut other], "gone again", |rt, _| images(rt).is_empty());
    assert_eq!((box_text(&app.rt).as_str(), app.rt.state.session().chat.draft.range()), ("one two three", (4, 7)));
}

#[test]
fn a_draft_loaded_or_changed_elsewhere_fills_an_untouched_box_with_its_images() {
    let mut app = hosting(Seed::new(), TRACE);
    let (_, mut other) = app.second_window(Some(app.sid(HOSTED)));
    app.pump_with(&mut [&mut other], "the other window's box", |_, others| others[0].find("composer").is_some());
    let image = pasted(&mut app, 4, 0);
    app.pump_with(&mut [&mut other], "the image in the other box", |_, others| images(&*others[0]) == [image.clone()]);
    let (att, late) = cold(&app, 9);
    let key = session_key(&app.sid(HOSTED));
    store(&mut app, key, "from elsewhere", vec![att]);
    app.pump_until("the stored image", |rt| images(rt) == [late.clone()]);
    assert_eq!(box_text(&app.rt), "from elsewhere");
    other.update(|s, _| s.session_mut().remove_attachment(0));
    app.pump_with(&mut [&mut other], "gone from both", |rt, others| images(rt).is_empty() && images(&*others[0]).is_empty());
}

#[test]
fn a_stash_and_a_draft_sharing_an_image_each_keep_its_file_until_both_are_done() {
    let mut app = hosting(Seed::new(), TRACE);
    let image = pasted(&mut app, 4, 0);
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
    assert_eq!((app.rt.state.session().stash_count(), images(&app.rt).len(), files(&app, 1)), (1, 0, 1), "stashed, its file with it");
    pasted(&mut app, 4, 0);
    assert_eq!(files(&app, 1), 1, "the same image is one file");
    app.rt.update(|s, _| s.session_mut().clear_stashes());
    show(&mut app, OTHER);
    show(&mut app, HOSTED);
    assert_eq!((images(&app.rt), files(&app, 1)), (vec![image], 1), "the draft keeps it");

    // A pop swaps the draft onto the stack before its images are read.
    let (att, other) = cold(&app, 9);
    let key = session_key(&app.sid(HOSTED));
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
    store(&mut app, key, "cold", vec![att]);
    let (away, here) = (app.sid(OTHER), app.sid(HOSTED));
    let id = app.rt.state.session().stashes()[0].id.clone();
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.select(&away);
        s.select(&here);
        s.pop_stash(&id);
    });
    settle(&mut app.rt);
    assert_eq!((images(&app.rt).len(), app.rt.state.session().stashes()[0].attachments.len()), (1, 1));
    assert_eq!(files(&app, 2), 2, "the swapped-out draft's image is in the stash");
    let id = app.rt.state.session().stashes()[0].id.clone();
    app.rt.update(|s, _| s.session_mut().pop_stash(&id));
    app.pump_until("swapped back", |rt| images(rt) == [other.clone()]);
}

#[test]
fn a_start_screen_left_parks_its_images_behind_what_waits_in_its_folder() {
    let mut app = hosting(Seed::new(), TRACE);
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    let folder = folder_key(&cwd);
    let open = |app: &mut TestApp| {
        let at = cwd.clone();
        app.rt.update(move |s, _| s.session_mut().new_session_on(&MachineId::Local, &at));
        app.pump_until("the start screen", |rt| rt.state.session().chat.start_screen());
        settle(&mut app.rt);
    };
    open(&mut app);
    let image = pasted(&mut app, 4, 0);
    show(&mut app, OTHER);
    let parked = app.rt.state.shared().composer_doc();
    assert_eq!((parked.draft(&folder), parked.draft_attachments(&folder).len()), ("", 1), "an image alone is parked");

    open(&mut app);
    assert_eq!((images(&app.rt), drawn(&app.rt)), (vec![image.clone()], true), "and the next start screen there has it");
    type_text(&mut app.rt, "typed");
    let (att, waiting) = cold(&app, 9);
    store(&mut app, folder.clone(), "parked", vec![att]);
    show(&mut app, OTHER);
    open(&mut app);
    attached(&mut app, 2);
    assert_eq!((box_text(&app.rt).as_str(), images(&app.rt)), ("parked\n\ntyped", vec![waiting, image]));
    assert_eq!(files(&app, 2), 2);
}

/// `HOSTED`'s CLI dies with a prompt of text and an image queued behind its turn; `away` says whether the window shows
/// another session by then.
fn returned(away: bool) -> (TestApp, ImageAttachment) {
    let play = Replay::new(TRACE).hold("end", BEFORE_RESULT).flags(&["--exit-code", "134", "--before", BEFORE_RESULT]);
    let mut app = sent(Seed::new(), play, "Go on.", Running);
    app.hold("end");
    let image = pasted(&mut app, 8, 0);
    type_text(&mut app.rt, "What is on this?");
    queue(&mut app.rt);
    queued_in_host(&mut app, 1);
    if away {
        show(&mut app, OTHER);
    }
    app.release("end");
    (app, image)
}

#[test]
fn a_prompt_handed_back_keeps_its_image_in_the_draft_whether_or_not_its_session_is_shown() {
    for away in [false, true] {
        let (mut app, image) = returned(away);
        let id = app.sid(HOSTED);
        let key = session_key(&id);
        app.pump_until("the prompt in the draft", |rt| rt.state.shared().composer_doc().draft_attachments(&key).len() == 1);
        let disk = ComposerStore::new(app.config.composer_json());
        let kept = || disk.load(app.now_ms()).is_ok_and(|s| s.doc.draft_attachments(&key).len() == 1);
        assert!(ccm_core::timing::poll_until(NEVER, kept), "on disk, so a restart has it (away: {away})");
        show(&mut app, OTHER);
        assert!(app.rt.state.session().has_draft(&id));
        show(&mut app, HOSTED);
        assert_eq!((box_text(&app.rt).as_str(), images(&app.rt)), ("What is on this?", vec![image]), "once, away: {away}");
        assert!(drawn(&app.rt));
    }
}

#[test]
fn a_handed_back_image_another_save_left_out_keeps_its_file_while_the_rest_are_read() {
    let (mut app, image) = returned(false);
    app.pump_until("the image handed back", |rt| images(rt).len() == 1);
    let blob = app.rt.state.shared().composer_doc().draft_attachments(&session_key(&app.sid(HOSTED)))[0].blob.clone();
    let (att, late) = cold(&app, 9);
    assert_eq!(files(&app, 2), 2);
    let key = session_key(&app.sid(HOSTED));
    // The save drops the handed-back image's file, and the box takes it in while `att` is still to be read.
    store(&mut app, key, "from elsewhere", vec![att]);
    attached(&mut app, 2);
    assert_eq!(images(&app.rt), [late.clone(), image.clone()]);
    let file = app.config.stash_attachments_dir().join(&blob);
    assert!(ccm_core::timing::poll_until(NEVER, || file.is_file()), "the draft names {blob}, so its file is there");
    quit(&mut app.rt);
    assert_eq!(files(&app, 2), 2);
    let mut next = next_run(&app, Seed::new()).replay(HOSTED, Replay::new(TRACE)).start();
    show(&mut next, HOSTED);
    attached(&mut next, 2);
    assert_eq!(images(&next.rt), [late, image], "both outlive a restart");
}
