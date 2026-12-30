//! Popping a stash whose images this run has not read: nothing moves until every blob is read or missing, so the
//! images survive a restart, a send, a session switch or typing in between keeps the entry, and a missing image is told
//! apart from another of the same name.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ccm_core::persist::{StashBlobStore, stash_blob_name};
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::composer::{ComposerCommand, StashAttachment, StashEntry, session_key};
use ccm_ui::state::catalog::Picture;

use super::images::{attached, paste};
use super::{HOSTED, box_text, hosting, next_run, quit, show};
use crate::support::{Replay, Seed, TestApp, cmd, settle, type_text};

const TRACE: &str = "claude-wire/turn-reply";
const OTHER: &str = "inbox/login";

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63,
    0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60,
    0x82,
];

fn shot(name: &str, blob: &str) -> StashAttachment {
    StashAttachment { blob: blob.into(), name: Some(name.into()), media_type: "image/png".into(), bytes: TINY_PNG.len() }
}

/// A stash entry `id` under `HOSTED` whose image is on disk but never read this run: its blob and image.
fn cold_stash(app: &mut TestApp, id: &str, text: &str, missing_first: bool) -> (String, ImageAttachment) {
    let image = ImageAttachment { media_type: "image/png".into(), base64: STANDARD.encode(TINY_PNG) };
    let blob = stash_blob_name(TINY_PNG, "image/png");
    StashBlobStore::new(app.config.stash_attachments_dir()).write(&blob, &image).unwrap_or_else(|e| panic!("{e}"));
    let mut attachments = vec![shot("shot.png", &blob)];
    if missing_first {
        attachments.insert(0, shot("shot.png", &format!("{}.png", "e".repeat(64))));
    }
    let entry = StashEntry { id: id.into(), text: text.into(), attachments, at_ms: 1 };
    let key = session_key(&app.sid(HOSTED));
    app.rt.update(|s, _| s.shared().compose_for_test(ComposerCommand::PushStash { key, entry }));
    app.pump_until("stash seeded", |rt| rt.state.session().stash_count() == 1);
    (blob, image)
}

fn read(app: &mut TestApp, blob: &str) {
    app.pump_until("the blob read", |rt| matches!(rt.state.session().stash_blob(blob), Some(Picture::Read(_))));
    settle(&mut app.rt);
}

#[test]
fn a_stashed_image_survives_a_restart_and_pops_back_with_its_text_from_a_cold_cache() {
    let mut app = hosting(Seed::new(), TRACE);
    type_text(&mut app.rt, "after the restart");
    paste(&mut app, 4);
    attached(&mut app, 1);
    let image = app.rt.state.session().chat.attachments[0].image.clone();
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
    let blob = app.rt.state.session().stashes()[0].attachments[0].blob.clone();
    let on_disk = app.config.stash_attachments_dir().join(&blob);
    app.pump_until("the image on disk", move |_| on_disk.is_file());
    quit(&mut app.rt);

    let mut next = next_run(&app, Seed::new()).replay(HOSTED, Replay::new(TRACE)).start();
    show(&mut next, HOSTED);
    next.pump_until("the stash loaded", |rt| rt.state.session().stash_count() == 1);
    cmd(&mut next.rt, 's');
    next.pump_until("the stash popped", |rt| rt.state.session().stash_count() == 0);
    settle(&mut next.rt);
    assert_eq!(box_text(&next.rt), "after the restart");
    let images: Vec<_> = next.rt.state.session().chat.attachments.iter().map(|a| a.image.clone()).collect();
    assert_eq!(images, [image], "the image is read before its stash is removed, so its bytes are still there");
    assert!(next.rt.state.session().chat.line.is_none(), "nothing reads as missing: {:?}", next.rt.state.session().chat.line);
}

#[test]
fn a_send_before_the_images_are_read_calls_the_pop_off_and_keeps_the_stash() {
    let mut app = hosting(Seed::new(), TRACE);
    let (blob, _) = cold_stash(&mut app, "cold-1", "stashed with a shot", false);
    type_text(&mut app.rt, "send this now");
    // One update: no frame folds the read in between, so the pop is still waiting when the send goes.
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.pop_stash("cold-1");
        assert_eq!(s.chat.draft.text, "send this now", "nothing lands before the images do");
        assert!(s.submit(false).is_some(), "the box sends");
    });
    read(&mut app, &blob);
    assert_eq!(app.rt.state.session().stashes().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["cold-1"], "the stash keeps it");
    assert_eq!(box_text(&app.rt), "");
    assert!(app.rt.state.session().chat.attachments.is_empty(), "no image lands behind the send");
}

#[test]
fn a_session_switch_before_the_images_are_read_calls_the_pop_off_and_keeps_the_stash_and_draft() {
    let mut app = hosting(Seed::new(), TRACE);
    let (blob, _) = cold_stash(&mut app, "cold-2", "stashed with a shot", false);
    type_text(&mut app.rt, "draft here");
    let other = app.sid(OTHER);
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.pop_stash("cold-2");
        s.select(&other);
    });
    read(&mut app, &blob);
    show(&mut app, HOSTED);
    assert_eq!(app.rt.state.session().stash_count(), 1, "the entry was never removed");
    assert_eq!(app.rt.state.session().stashes()[0].text, "stashed with a shot");
    assert_eq!(box_text(&app.rt), "draft here", "the draft was never swapped away");
    assert!(app.rt.state.session().chat.attachments.is_empty());
}

#[test]
fn typing_before_the_images_are_read_calls_the_pop_off_and_keeps_what_was_typed() {
    let mut app = hosting(Seed::new(), TRACE);
    let (blob, _) = cold_stash(&mut app, "cold-3", "stashed with a shot", false);
    // The box's own edit (`on_input_change`), with no frame between the pop and it to fold the read in.
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.pop_stash("cold-3");
        s.chat.draft.insert("my own words");
        s.composer_changed();
    });
    read(&mut app, &blob);
    assert_eq!(box_text(&app.rt), "my own words", "the late read replaces nothing");
    assert!(app.rt.state.session().chat.attachments.is_empty());
    assert_eq!(app.rt.state.session().stashes().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["cold-3"], "the stash keeps it");
}

#[test]
fn of_two_images_sharing_a_name_only_the_missing_one_is_reported_and_the_other_restores() {
    let mut app = hosting(Seed::new(), TRACE);
    let (_, image) = cold_stash(&mut app, "twins", "two shots", true);
    cmd(&mut app.rt, 's');
    app.pump_until("the stash popped", |rt| rt.state.session().stash_count() == 0);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "two shots");
    let images: Vec<_> = app.rt.state.session().chat.attachments.iter().map(|a| a.image.clone()).collect();
    assert_eq!(images, [image], "the readable one restores though a missing one shares its name");
    let line = app.rt.state.session().chat.line.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    assert_eq!(line, "Restored draft — 1 attachment could not be found (shot.png).");
}

#[test]
fn an_image_on_disk_that_fails_to_read_keeps_its_stash_and_restores_once_it_reads() {
    use std::os::unix::fs::PermissionsExt;
    let mut app = hosting(Seed::new(), TRACE);
    let (blob, image) = cold_stash(&mut app, "locked", "a shot in there", false);
    let file = app.config.stash_attachments_dir().join(&blob);
    let readable = |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap_or_else(|e| panic!("{e}"));
    readable(0o000);
    cmd(&mut app.rt, 's');
    app.pump_until("the failed read told", |rt| rt.state.session().chat.line.is_some());
    settle(&mut app.rt);
    assert!(file.is_file(), "an image that is still on disk is never deleted by a restore");
    assert_eq!(app.rt.state.session().stashes().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["locked"], "the stash keeps it");
    assert_eq!(box_text(&app.rt), "");
    let line = app.rt.state.session().chat.line.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    let refused =
        "Stash kept: couldn't read shot.png (Permission denied (os error 13)). Restore it again to retry, or to get the rest without it.";
    assert_eq!(line, refused);

    cmd(&mut app.rt, 's');
    app.pump_until("the text without its image", |rt| box_text(rt) == "a shot in there");
    settle(&mut app.rt);
    assert!(app.rt.state.session().chat.attachments.is_empty() && file.is_file());
    assert_eq!(app.rt.state.session().stash_count(), 1, "the image is still only in the stash");
    let line = app.rt.state.session().chat.line.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    assert_eq!(line, "Restored without shot.png. The stash is kept.");

    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.chat.draft.replace_text(String::new());
        s.composer_changed();
    });
    settle(&mut app.rt);
    readable(0o644);
    cmd(&mut app.rt, 's');
    app.pump_until("the stash popped", |rt| rt.state.session().stash_count() == 0);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "a shot in there");
    let images: Vec<_> = app.rt.state.session().chat.attachments.iter().map(|a| a.image.clone()).collect();
    assert_eq!(images, [image], "restoring again reads the image again");
    assert!(app.rt.state.session().chat.line.is_none(), "the refusal is gone: {:?}", app.rt.state.session().chat.line);
}
