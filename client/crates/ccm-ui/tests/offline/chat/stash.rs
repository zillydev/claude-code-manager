//! Prompt Stash end-to-end tests: ⌘S stash & instant pop (1 item), anchored popover (2+ items), keyboard navigation
//! (↑/↓/Enter/Backspace/⌘⌫/Esc), swap-on-restore when composer is non-empty, attachment sidecar persistence & missing
//! blob fallback, Esc precedence over stopping a running turn, secret/modal guards, narrow-pane chip collapse, held
//! keys acting once, thumbnails surviving a session switch, and a remote whose `ccm` predates the stash refusing it.

use ccm_domain::SessionState::Running;
use ccm_domain::backend::composer::{ComposerCommand, StashAttachment, StashEntry, session_key};
use ccm_domain::machines::focus::escape::{KeyFocus, TurnActivity};
use ccm_ui::State;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Runtime};

use super::images::{attached, paste};
use super::{HOSTED, box_text, hosting, on_wire, sent, show};
use crate::support::{BEFORE_RESULT, CMD, INTERRUPT, Replay, Seed, click, cmd, elements, escape, press, settle, type_text};

fn cmd_s(rt: &mut Runtime<State>) {
    cmd(rt, 's');
}

/// `key` pressed at `code`, as a native host delivers it: a fresh press, or one of a held key's auto-repeats.
fn key_down(rt: &mut Runtime<State>, code: PhysicalKeyCode, key: Key, repeat: bool) {
    let mods = Mods::default();
    let input = PhysicalInput::Key { key: code, mods, pressed: true, repeat, text: None, consumed_mods: Mods::default() };
    rt.physical_key_input(input, KeyEvent { key, mods }, None);
    rt.frame(0.0);
}

/// Each of `drafts` stashed in turn, the box left empty.
fn stash_all(rt: &mut Runtime<State>, drafts: &[&str]) {
    for draft in drafts {
        type_text(rt, draft);
        cmd_s(rt);
        settle(rt);
    }
}

fn stash_rows(rt: &Runtime<State>) -> Vec<String> {
    let mut rows: Vec<(f64, String)> = elements(rt)
        .0
        .iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| Some((e.top, e.key.as_deref()?.strip_prefix("stash-row:")?.to_owned())))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, id)| id).collect()
}

#[test]
fn cmd_s_stashes_text_and_images_shows_brief_hint_and_instant_pops_when_one() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    assert!(!elements(&app.rt).has("stash-chip"), "chip hidden when stash is empty");

    // ⌘S on an empty box with 0 stashes is a silent no-op.
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("stash-chip"));
    assert!(!elements(&app.rt).has("stash-popover"));

    // Type draft + paste an image, then press ⌘S.
    type_text(&mut app.rt, "Check multi-machine merge_composer");
    paste(&mut app, 4);
    attached(&mut app, 1);
    let orig_image = app.rt.state.chat.attachments[0].image.clone();

    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "", "box cleared after stash");
    assert!(app.rt.state.chat.attachments.is_empty(), "attachments cleared after stash");
    assert_eq!(app.rt.state.focus(), KeyFocus::Composer, "composer keeps focus");
    assert_eq!(elements(&app.rt).text("stash-count"), Some("1"));
    assert!(elements(&app.rt).has("stash-hint"), "inline confirmation hint shown");

    // Hint clears after 2.5 s.
    app.rt.frame(2.6);
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("stash-hint"), "inline hint expires after 2.5 s");

    // ⌘S on empty box with exactly 1 stash pops immediately (no popover).
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("stash-popover"), "lone stash pops directly");
    assert_eq!(box_text(&app.rt), "Check multi-machine merge_composer");
    assert_eq!(app.rt.state.chat.attachments.len(), 1);
    assert_eq!(app.rt.state.chat.attachments[0].image, orig_image);
    assert!(!elements(&app.rt).has("stash-chip"), "chip hides again once stack empties");
}

#[test]
fn popover_opens_for_two_or_more_supports_nav_pop_drop_and_clear_all() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");

    for draft in ["first prompt", "second prompt", "third prompt"] {
        type_text(&mut app.rt, draft);
        cmd_s(&mut app.rt);
        settle(&mut app.rt);
    }
    assert_eq!(elements(&app.rt).text("stash-count"), Some("3"));

    // ⌘S on empty box with 3 items opens the popover with newest highlighted.
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("stash-popover"));
    assert_eq!(app.rt.state.focus(), KeyFocus::Composer);
    let ids = stash_rows(&app.rt);
    assert_eq!(ids.len(), 3);
    assert_eq!(app.rt.state.chat.stash.as_ref().and_then(|p| p.active()), Some(ids[0].as_str()));

    // Move down to row 1 ("second prompt") and drop with Backspace (box is empty).
    press(&mut app.rt, Key::Down, Mods::default());
    settle(&mut app.rt);
    assert_eq!(app.rt.state.chat.stash.as_ref().and_then(|p| p.active()), Some(ids[1].as_str()));
    press(&mut app.rt, Key::Backspace, Mods::default());
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text("stash-count"), Some("2"));
    assert!(elements(&app.rt).has("stash-popover"), "popover stays open while entries remain");
    assert_eq!(app.rt.state.chat.stash.as_ref().and_then(|p| p.active()), Some(ids[2].as_str()), "selection moves to neighbor");

    // Press Enter to pop "first prompt" into composer.
    press(&mut app.rt, Key::Enter, Mods::default());
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("stash-popover"));
    assert_eq!(box_text(&app.rt), "first prompt");
    assert_eq!(elements(&app.rt).text("stash-count"), Some("1"));

    // Stash another so we have 2 again, open via chip click, and test Clear all.
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    click(&mut app.rt, "stash-chip");
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("stash-clear-all"));
    click(&mut app.rt, "stash-clear-all");
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("stash-popover"));
    assert!(!elements(&app.rt).has("stash-chip"));
}

#[test]
fn restoring_into_non_empty_box_swaps_current_draft_onto_stack() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    type_text(&mut app.rt, "saved idea");
    cmd_s(&mut app.rt);
    settle(&mut app.rt);

    type_text(&mut app.rt, "quick question");
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("stash-hint"), "typing clears confirmation hint");

    click(&mut app.rt, "stash-chip");
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("stash-popover"));
    assert_eq!(elements(&app.rt).texts_under("stash-pop"), ["Swap ↵"]);

    // Plain Backspace while box has text edits the draft rather than dropping the stash; Enter swaps safely.
    press(&mut app.rt, Key::Enter, Mods::default());
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "saved idea");
    assert_eq!(app.rt.state.stashes().len(), 1);
    assert_eq!(app.rt.state.stashes()[0].text, "quick question", "active draft safely parked on stack");

    // ⌘⌫ drops the highlighted stash even while the composer holds text.
    click(&mut app.rt, "stash-chip");
    settle(&mut app.rt);
    press(&mut app.rt, Key::Backspace, CMD);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.stash_count(), 0);
    assert_eq!(box_text(&app.rt), "saved idea", "box draft untouched by ⌘⌫");
}

#[test]
fn escape_closes_stash_popover_before_stopping_running_turn() {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT);
    let mut app = sent(Seed::new(), play, "run long task", Running);
    app.hold("end");
    assert_eq!(app.rt.state.turn(), TurnActivity::Running);

    for draft in ["follow-up A", "follow-up B"] {
        type_text(&mut app.rt, draft);
        cmd_s(&mut app.rt);
        settle(&mut app.rt);
    }
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("stash-popover"));

    escape(&mut app.rt);
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("stash-popover"), "first Esc closes stash popover");
    assert_eq!(on_wire(&mut app, HOSTED, INTERRUPT), 0, "does not stop running turn");
    assert_eq!(app.rt.state.focus(), KeyFocus::Composer);

    app.release("end");
}

#[test]
fn cmd_s_is_ignored_in_modals_and_sidebar_fields() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    type_text(&mut app.rt, "stay in box");
    settle(&mut app.rt);

    // Open Settings modal (⌘,) -> ⌘S does not stash.
    cmd(&mut app.rt, ',');
    settle(&mut app.rt);
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.stash_count(), 0, "modal blocks ⌘S");
    escape(&mut app.rt);
    settle(&mut app.rt);

    // Focus Find bar (⌘F) -> ⌘S does not stash.
    cmd(&mut app.rt, 'f');
    settle(&mut app.rt);
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.stash_count(), 0, "find field blocks ⌘S");
    assert_eq!(box_text(&app.rt), "stay in box");
}

#[test]
fn missing_blob_degrades_gracefully_preserving_text_and_showing_warning() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    let key = session_key(&app.sid(HOSTED));
    let missing_blob = format!("{}.png", "f".repeat(64));
    let entry = StashEntry {
        id: "missing-1".into(),
        text: "Keep this important text".into(),
        attachments: vec![StashAttachment {
            blob: missing_blob,
            name: Some("broken-shot.png".into()),
            media_type: "image/png".into(),
            bytes: 12_000,
        }],
        at_ms: 1,
    };
    app.rt.update(|s, _| s.shared().compose_for_test(ComposerCommand::PushStash { key, entry }));
    app.pump_until("stash seeded", |rt| rt.state.stash_count() == 1);

    // Pop the lone entry: text restores immediately, missing blob settles with a warning line.
    cmd_s(&mut app.rt);
    app.pump_until("missing blob warning", |rt| rt.state.chat.line.is_some());
    assert_eq!(box_text(&app.rt), "Keep this important text");
    let line = app.rt.state.chat.line.as_ref().map(|l| l.text.as_str()).unwrap_or_default();
    assert!(line.contains("broken-shot.png"), "names missing attachment: {line}");
}

#[test]
fn narrow_pane_collapses_stash_chip_label_to_icon_and_count() {
    let seed = Seed::new().size(ccm_ui::tokens::MIN_WINDOW).settings(|c| c.typography.font_size = 16);
    let mut app = seed.replay(HOSTED, Replay::new("claude-wire/turn-reply")).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "narrow draft");
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    assert!(tree.has("stash-chip"));
    assert_eq!(tree.text("stash-count"), Some("1"));
    assert!(!tree.has("stash-label"), "narrow pane drops 'Stash' word");
    assert!(!tree.has("stash-hint"), "narrow pane omits inline hint");
}

#[test]
fn secret_card_blocks_cmd_s_so_secrets_are_never_stashed() {
    use super::codex::{QUESTION_PROMPT, first_send, seed};
    use super::codex_secret::{SECRET, secret_question};

    let mut app = seed(secret_question()).start();
    first_send(&mut app, QUESTION_PROMPT);
    app.pump_until("Codex's secret card", |rt| rt.find("card-own").is_some());
    assert!(app.rt.state.chat.draft.is_secure());
    type_text(&mut app.rt, SECRET);
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.stash_count(), 0, "secret answer must never be stashed");
    assert_eq!(box_text(&app.rt), SECRET, "secret stays in secure box");
}

#[test]
fn holding_enter_in_the_popover_pops_once_and_never_sends_the_popped_draft() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    stash_all(&mut app.rt, &["first prompt", "second prompt"]);
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("stash-popover"));
    key_down(&mut app.rt, PhysicalKeyCode::Enter, Key::Enter, false);
    for _ in 0..3 {
        key_down(&mut app.rt, PhysicalKeyCode::Enter, Key::Enter, true);
    }
    settle(&mut app.rt);
    // A send would have emptied the box, and a second pop swapped it.
    assert_eq!(box_text(&app.rt), "second prompt", "the repeats neither send it nor pop again");
    assert_eq!(app.rt.state.stash_count(), 1);
}

#[test]
fn holding_backspace_through_a_draft_stops_at_the_empty_box_and_drops_no_stash() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    stash_all(&mut app.rt, &["first prompt", "second prompt"]);
    type_text(&mut app.rt, "ab");
    click(&mut app.rt, "stash-chip");
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("stash-popover"));
    key_down(&mut app.rt, PhysicalKeyCode::Backspace, Key::Backspace, false);
    for _ in 0..4 {
        key_down(&mut app.rt, PhysicalKeyCode::Backspace, Key::Backspace, true);
    }
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "");
    assert_eq!(app.rt.state.stash_count(), 2, "the repeats past the draft's last character drop nothing");
    // A fresh press on the empty box is the drop.
    key_down(&mut app.rt, PhysicalKeyCode::Backspace, Key::Backspace, false);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.stash_count(), 1);
}

#[test]
fn backspace_in_a_whitespace_only_draft_edits_it_rather_than_dropping_a_stash() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    stash_all(&mut app.rt, &["first prompt", "second prompt"]);
    type_text(&mut app.rt, "  ");
    click(&mut app.rt, "stash-chip");
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("stash-popover"));
    press(&mut app.rt, Key::Backspace, Mods::default());
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), " ", "the box loses a space");
    assert_eq!(app.rt.state.stash_count(), 2);
}

#[test]
fn stash_thumbnails_draw_again_after_switching_sessions_and_back() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    type_text(&mut app.rt, "with a picture");
    paste(&mut app, 4);
    attached(&mut app, 1);
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    let blob = app.rt.state.stashes()[0].attachments[0].blob.clone();
    let drawn = |rt: &Runtime<State>| rt.state.stash_thumb(&blob).is_some_and(|t| t.image.is_some());
    assert!(drawn(&app.rt), "the stashed image's thumbnail");
    show(&mut app, "inbox/login");
    show(&mut app, HOSTED);
    click(&mut app.rt, "stash-chip");
    app.pump_until("the thumbnail drawn again", drawn);
}

#[test]
fn a_remote_whose_ccm_predates_the_stash_refuses_it_on_the_line_and_keeps_the_draft() {
    let mut app = Seed::new().remotes(vec![crate::remote::omarchy().without_stash()]).start();
    app.settle();
    let fleet = app.fleet.clone().unwrap_or_else(|| panic!("no fleet"));
    let id = fleet.session("omarchy", 1);
    app.rt.update(|s, _| s.select(&id));
    settle(&mut app.rt);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "keep this here");
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "keep this here");
    assert_eq!(app.rt.state.stash_count(), 0);
    let line = app.rt.state.chat.line.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    assert_eq!(line, "omarchy runs an older ccm without Prompt Stash. Update ccm there to stash prompts.");
    let stashed = |c: &ccm_core::Command| {
        matches!(c, ccm_core::Command::WriteStashBlob { .. } | ccm_core::Command::Composer(ComposerCommand::PushStash { .. }))
    };
    assert!(!fleet.sent_to("omarchy").iter().any(stashed), "an older daemon is never sent what it cannot decode");
}

#[test]
fn an_older_local_daemon_refuses_the_stash_on_the_line_and_keeps_the_draft() {
    let mut app = Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply")).remotes(vec![crate::remote::omarchy()]).start();
    let fleet = app.fleet.clone().unwrap_or_else(|| panic!("no fleet"));
    fleet.local_offers(&["attach", "barrier"]);
    app.pump_until("This Mac's capabilities", |rt| rt.state.data().takes_stashes(&ccm_domain::MachineId::Local) == Some(false));
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "keep this local draft");
    paste(&mut app, 4);
    attached(&mut app, 1);
    cmd_s(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "keep this local draft");
    assert_eq!(app.rt.state.chat.attachments.len(), 1, "the image stays too");
    assert_eq!(app.rt.state.stash_count(), 0);
    let line = app.rt.state.chat.line.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    assert_eq!(line, "This Mac runs an older ccm without Prompt Stash. Update ccm there to stash prompts.");
    let stashed = |c: &ccm_core::Command| {
        matches!(c, ccm_core::Command::WriteStashBlob { .. } | ccm_core::Command::Composer(ComposerCommand::PushStash { .. }))
    };
    assert!(!fleet.sent_to("This Mac").iter().any(stashed), "the older daemon is never sent what it cannot decode");
}

#[test]
fn the_drop_buttons_tooltip_names_the_key_that_drops_with_or_without_a_draft() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    stash_all(&mut app.rt, &["first prompt", "second prompt"]);
    let help =
        |rt: &Runtime<State>| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("stash-drop")).and_then(|e| e.help);
    click(&mut app.rt, "stash-chip");
    settle(&mut app.rt);
    assert_eq!(help(&app.rt).as_deref(), Some("Delete stashed prompt (⌫)"));
    escape(&mut app.rt);
    type_text(&mut app.rt, "a draft");
    click(&mut app.rt, "stash-chip");
    settle(&mut app.rt);
    assert_eq!(help(&app.rt).as_deref(), Some("Delete stashed prompt (⌘⌫)"), "a bare ⌫ edits the draft");
}
