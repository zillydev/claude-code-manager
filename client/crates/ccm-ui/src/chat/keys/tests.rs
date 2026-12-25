//! The chat pane's key tables, input → expected: the box, a waiting card, the dock's menus and the queue tray's rows.

use ccm_domain::Provider;
use ccm_domain::backend::chat::SendMode;
use ccm_domain::machines::focus::escape::{KeyFocus, StopChord};
use ccm_domain::machines::request::CardKey;
use rune::{Key, KeyEvent, Mods, PhysicalKeyCode};

use super::*;

const NONE: Mods = Mods { shift: false, cmd: false, alt: false, ctrl: false, logo: false };
const SHIFT: Mods = Mods { shift: true, ..NONE };
const ALT: Mods = Mods { alt: true, ..NONE };
const CTRL: Mods = Mods { ctrl: true, ..NONE };
const CMD: Mods = Mods { cmd: true, logo: true, ..NONE };

fn ev(key: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key, mods }
}

fn text(s: &str) -> Key {
    Key::Text(s.into())
}

fn press(e: &KeyEvent) -> Press<'_> {
    Press::bare(e)
}

fn ime(e: &KeyEvent) -> Press<'_> {
    Press { composing: true, ..Press::bare(e) }
}

/// ⌥ with a letter key: what it types, and where it sits.
fn option<'a>(e: &'a KeyEvent, code: PhysicalKeyCode, repeat: bool) -> Press<'a> {
    Press { code: Some(code), repeat, ..Press::bare(e) }
}

#[test]
fn composer_keys_send_break_lines_and_recall() {
    let k = |key: Key, mods: Mods, before: &str| composer_key(&press(&ev(key, mods)), before);
    assert_eq!(k(Key::Enter, NONE, "hi"), Some(BoxKey::Send));
    assert_eq!(k(Key::Enter, SHIFT, "hi"), None, "Shift+Enter is the field's own newline");
    assert_eq!(k(Key::Enter, ALT, "hi"), Some(BoxKey::Newline));
    assert_eq!(k(text("j"), CTRL, ""), Some(BoxKey::Newline));
    assert_eq!(k(text("J"), Mods { shift: true, ..CTRL }, ""), Some(BoxKey::Newline), "⌃⇧J too");
    assert_eq!(k(Key::Enter, NONE, "line one\\"), Some(BoxKey::BackslashNewline));
    assert_eq!(k(Key::Escape, NONE, ""), None);
    assert_eq!(k(Key::Up, NONE, ""), Some(BoxKey::Up));
    assert_eq!(k(Key::Down, NONE, ""), Some(BoxKey::Down));
    assert_eq!(k(Key::Up, SHIFT, ""), None);
    assert_eq!(k(Key::Enter, CMD, "hi"), Some(BoxKey::Swallow), "⌘Enter sends nothing, where Rune would submit");
    assert_eq!(k(Key::Enter, CTRL, "hi"), Some(BoxKey::Swallow));
    let e = ev(Key::Enter, NONE);
    assert_eq!(composer_key(&ime(&e), "hi"), None, "an IME's committing Enter is the IME's");
}

#[test]
fn queue_keys_take_back_steer_interrupt_and_send_now() {
    let cx = |running, queued, request| QueueCtx { running, queued, request };
    let k = |key: Key, mods: Mods, empty: bool, c: QueueCtx| queue_key(&press(&ev(key, mods)), empty, c);
    assert_eq!(k(Key::Up, NONE, true, cx(true, 2, false)), Some(QueueKey::TakeBack));
    assert_eq!(k(Key::Up, NONE, true, cx(true, 0, false)), None);
    assert_eq!(k(Key::Up, NONE, false, cx(true, 2, false)), None);
    assert_eq!(k(Key::Up, NONE, true, cx(false, 1, false)), Some(QueueKey::TakeBack), "also once the turn ended");
    for mods in [SHIFT, ALT, CTRL, CMD] {
        assert_eq!(k(Key::Up, mods, true, cx(true, 2, false)), None);
    }
    assert_eq!(k(Key::Down, NONE, true, cx(true, 2, false)), None);
    for request in [false, true] {
        assert_eq!(k(text("2"), NONE, true, cx(true, 2, request)), None);
        assert_eq!(k(text("™"), ALT, true, cx(true, 2, request)), None);
    }
    let up = ev(Key::Up, NONE);
    assert_eq!(queue_key(&ime(&up), true, cx(true, 2, false)), None);
    let interrupt = Some(QueueKey::Submit(SendMode::Interrupt));
    assert_eq!(k(Key::Enter, CTRL, false, cx(true, 0, false)), interrupt);
    assert_eq!(k(Key::Enter, CMD, false, cx(true, 0, false)), Some(QueueKey::Submit(SendMode::Queue)));
    assert_eq!(k(Key::Enter, Mods { logo: true, ..NONE }, false, cx(true, 0, false)), Some(QueueKey::Submit(SendMode::Queue)));
    assert_eq!(k(Key::Enter, CTRL, true, cx(true, 1, false)), Some(QueueKey::SendNow), "an empty box: the oldest queued runs now");
    assert_eq!(k(Key::Enter, CTRL, true, cx(true, 0, false)), None);
    assert_eq!(k(Key::Enter, CMD, true, cx(true, 1, false)), None, "nothing to queue");
    let ctrl_enter = ev(Key::Enter, CTRL);
    assert_eq!(queue_key(&ime(&ctrl_enter), false, cx(true, 1, false)), None);
    for mods in [Mods { ctrl: true, ..CMD }, Mods { alt: true, ..CTRL }, Mods { shift: true, ..CTRL }, Mods { shift: true, ..CMD }, NONE] {
        assert_eq!(k(Key::Enter, mods, false, cx(true, 1, false)), None, "{mods:?}");
    }
    for (empty, queued) in [(true, 0), (true, 1), (false, 0), (false, 1)] {
        for mods in [CTRL, CMD] {
            assert_eq!(k(Key::Enter, mods, empty, cx(true, queued, true)), Some(QueueKey::Swallow), "a waiting card owns the text");
        }
    }
    assert_eq!(k(Key::Enter, CTRL, false, cx(false, 0, false)), interrupt, "idle, it starts a turn as any send does");
    assert_eq!(k(Key::Enter, CTRL, true, cx(false, 1, false)), None);
    for key in [text("a"), Key::Escape, Key::Tab, text(" "), Key::Backspace] {
        assert_eq!(k(key, NONE, true, cx(true, 1, false)), None);
    }
}

#[test]
fn request_keys_send_through_the_lock_and_never_pick_from_digits() {
    let k = |key: Key, mods: Mods, text: &str| request_key(&press(&ev(key, mods)), text, false);
    assert_eq!(k(Key::Enter, NONE, ""), Some(RequestKey::Enter));
    assert_eq!(k(Key::Enter, NONE, "2"), Some(RequestKey::Enter), "a number is text, sent as the answer");
    assert_eq!(k(Key::Enter, NONE, "/model opus"), Some(RequestKey::Enter));
    assert_eq!(k(Key::Enter, CTRL, "teal"), Some(RequestKey::Waiting));
    assert_eq!(k(Key::Enter, CMD, "teal"), Some(RequestKey::Waiting), "⌘Enter never queues past the card");
    assert_eq!(k(Key::Enter, CTRL, " "), None, "a blank ⌃Enter goes on to the queue, which swallows it");
    for mods in [SHIFT, ALT] {
        assert_eq!(k(Key::Enter, mods, "x"), None);
    }
    for (key, card) in [
        (Key::Up, CardKey::Up),
        (Key::Down, CardKey::Down),
        (Key::Left, CardKey::Left),
        (Key::Right, CardKey::Right),
        (text(" "), CardKey::Space),
    ] {
        assert_eq!(k(key.clone(), NONE, ""), Some(RequestKey::Card(card)));
        assert_eq!(k(key.clone(), NONE, "draft"), None, "with text the key is the field's");
        assert_eq!(k(key, SHIFT, ""), None);
    }
    assert_eq!(k(text("2"), NONE, ""), None, "digits type into the box: numbers are the focused card's");
    assert_eq!(k(text("™"), ALT, ""), None);
    assert_eq!(request_key(&press(&ev(Key::Enter, NONE)), "", true), None, "an open menu goes first");
    assert_eq!(request_key(&ime(&ev(Key::Enter, NONE)), "", false), None);
}

fn pane(focus: KeyFocus) -> PaneCtx {
    PaneCtx { focus, ..PaneCtx::default() }
}

#[test]
fn a_paste_reaches_the_box_from_where_a_letter_does() {
    let a = ev(text("a"), NONE);
    let all = [
        KeyFocus::Composer,
        KeyFocus::Transcript,
        KeyFocus::Dock,
        KeyFocus::FindField,
        KeyFocus::EscLocal,
        KeyFocus::Body,
        KeyFocus::Other,
    ];
    for focus in all {
        let letter = pane_key(&press(&a), pane(focus)) == Some(PaneKey::FocusComposer);
        assert_eq!(reaches_box(focus), letter, "{focus:?}: a paste and a letter reach the box from the same places");
        assert_eq!(reaches_box(focus), matches!(focus, KeyFocus::Transcript | KeyFocus::Body), "{focus:?}");
    }
}

#[test]
fn pane_keys_open_the_menus_stop_and_focus_the_box() {
    let targets = [KeyFocus::Composer, KeyFocus::Transcript, KeyFocus::Dock, KeyFocus::Body];
    let opt = |s: &str| ev(text(s), ALT);
    for focus in targets {
        let (p, t, o) = (opt("π"), opt("†"), opt("ø"));
        assert_eq!(pane_key(&option(&p, PhysicalKeyCode::KeyP, false), pane(focus)), Some(PaneKey::ModelMenu), "{focus:?}");
        assert_eq!(pane_key(&option(&t, PhysicalKeyCode::KeyT, false), pane(focus)), Some(PaneKey::Thinking));
        assert_eq!(pane_key(&option(&o, PhysicalKeyCode::KeyO, false), pane(focus)), Some(PaneKey::Fast));
        assert_eq!(pane_key(&option(&p, PhysicalKeyCode::KeyP, true), pane(focus)), Some(PaneKey::Swallow), "a held ⌥P");
    }
    let p = ev(text("π"), ALT);
    let base_only = Press { base: Some('p'), ..Press::bare(&p) };
    assert_eq!(pane_key(&base_only, pane(KeyFocus::Transcript)), Some(PaneKey::ModelMenu), "by the layout's bare character too");
    let composing = Press { composing: true, ..option(&p, PhysicalKeyCode::KeyP, false) };
    assert_eq!(pane_key(&composing, pane(KeyFocus::Transcript)), None);
    let shifted = ev(text("Π"), Mods { shift: true, ..ALT });
    assert_eq!(pane_key(&option(&shifted, PhysicalKeyCode::KeyP, false), pane(KeyFocus::Transcript)), Some(PaneKey::FocusComposer));
    let cmd_opt = ev(text("π"), Mods { alt: true, ..CMD });
    assert_eq!(pane_key(&option(&cmd_opt, PhysicalKeyCode::KeyP, false), pane(KeyFocus::Composer)), None);
    assert_eq!(pane_key(&option(&p, PhysicalKeyCode::KeyP, false), pane(KeyFocus::Other)), None);
    let k = ev(text("˚"), ALT);
    assert_eq!(pane_key(&option(&k, PhysicalKeyCode::KeyK, false), pane(KeyFocus::Transcript)), Some(PaneKey::FocusComposer));

    let k = |key: Key, mods: Mods, cx: PaneCtx| pane_key(&press(&ev(key, mods)), cx);
    assert_eq!(k(Key::Escape, NONE, pane(KeyFocus::Composer)), Some(PaneKey::Escape));
    assert_eq!(k(Key::Command('.'), CMD, pane(KeyFocus::Other)), Some(PaneKey::Stop(StopChord::CmdPeriod)));
    for focus in [KeyFocus::Composer, KeyFocus::Transcript, KeyFocus::Dock, KeyFocus::Other] {
        assert_eq!(k(text("c"), CTRL, pane(focus)), Some(PaneKey::Stop(StopChord::CtrlC)), "the resolver gates ⌃C by focus");
    }
    assert_eq!(k(Key::Command('/'), CMD, pane(KeyFocus::Body)), Some(PaneKey::KeysList));
    assert_eq!(k(Key::PageUp, NONE, pane(KeyFocus::Composer)), Some(PaneKey::PageUp));
    assert_eq!(k(Key::PageDown, NONE, pane(KeyFocus::Composer)), Some(PaneKey::PageDown));
    assert_eq!(k(Key::PageDown, NONE, pane(KeyFocus::Transcript)), None, "the transcript scrolls itself");
    let card = PaneCtx { request: true, ..pane(KeyFocus::Composer) };
    assert_eq!(k(Key::Tab, SHIFT, card), Some(PaneKey::FocusRequest));
    assert_eq!(k(Key::Tab, SHIFT, pane(KeyFocus::Composer)), None);
    assert_eq!(k(Key::Tab, SHIFT, PaneCtx { queued: true, ..pane(KeyFocus::Composer) }), Some(PaneKey::FocusQueue));
    assert_eq!(k(Key::Tab, NONE, card), None);
    assert_eq!(k(text("a"), NONE, pane(KeyFocus::Transcript)), Some(PaneKey::FocusComposer));
    assert_eq!(k(text("A"), SHIFT, pane(KeyFocus::Body)), Some(PaneKey::FocusComposer));
    assert_eq!(k(text(" "), NONE, pane(KeyFocus::Transcript)), None);
    assert_eq!(k(Key::Command('a'), CMD, pane(KeyFocus::Transcript)), None);
    assert_eq!(pane_key(&ime(&ev(text("a"), NONE)), pane(KeyFocus::Transcript)), None);
    assert_eq!(k(text("a"), NONE, pane(KeyFocus::Other)), None);
    assert_eq!(k(text("a"), NONE, pane(KeyFocus::Composer)), None);
    for focus in [KeyFocus::Body, KeyFocus::Transcript] {
        assert_eq!(k(Key::Enter, NONE, PaneCtx { request: true, ..pane(focus) }), Some(PaneKey::FocusComposer));
    }
    let on_button = PaneCtx { request: true, control: true, ..pane(KeyFocus::Transcript) };
    assert_eq!(k(Key::Enter, NONE, on_button), None, "Enter presses the focused button");
    assert_eq!(k(Key::Enter, NONE, pane(KeyFocus::Transcript)), None);
    assert_eq!(k(Key::Enter, SHIFT, PaneCtx { request: true, ..pane(KeyFocus::Body) }), None);
    assert_eq!(k(text("x"), NONE, on_button), Some(PaneKey::FocusComposer));
}

#[test]
fn bare_up_recalls_into_the_box_from_where_a_letter_reaches_it() {
    let k = |key: Key, mods: Mods, cx: PaneCtx| pane_key(&press(&ev(key, mods)), cx);
    let all = [
        KeyFocus::Composer,
        KeyFocus::Transcript,
        KeyFocus::Dock,
        KeyFocus::FindField,
        KeyFocus::EscLocal,
        KeyFocus::Body,
        KeyFocus::Other,
    ];
    for focus in all {
        let recall = k(Key::Up, NONE, pane(focus)) == Some(PaneKey::Recall);
        assert_eq!(recall, reaches_box(focus), "{focus:?}: ↑ reaches the box from where a letter does");
    }
    let on_button = PaneCtx { control: true, ..pane(KeyFocus::Transcript) };
    assert_eq!(k(Key::Up, NONE, on_button), Some(PaneKey::Recall), "a transcript button has no ↑ of its own");
    for mods in [SHIFT, ALT, CTRL, CMD] {
        assert_eq!(k(Key::Up, mods, pane(KeyFocus::Body)), None, "{mods:?}: only a bare ↑, as the box's own");
    }
    assert_eq!(k(Key::Up, NONE, PaneCtx { request: true, ..pane(KeyFocus::Body) }), None, "a card's ↑ is the card's");
    assert_eq!(k(Key::Up, NONE, PaneCtx { menu: true, ..pane(KeyFocus::Transcript) }), None, "an open dock menu's ↑ is its own");
    assert_eq!(k(Key::Up, NONE, PaneCtx { queued: true, ..pane(KeyFocus::Transcript) }), Some(PaneKey::Recall));
    assert_eq!(pane_key(&ime(&ev(Key::Up, NONE)), pane(KeyFocus::Body)), None);
    assert_eq!(k(Key::Down, NONE, pane(KeyFocus::Body)), None, "↓ has nothing to step past from outside the box");
}

#[test]
fn queue_row_keys() {
    let k = |key: Key, mods: Mods, request: bool| row_key(&press(&ev(key, mods)), request);
    assert_eq!(k(Key::Up, NONE, false), Some(RowKey::Previous));
    assert_eq!(k(Key::Down, NONE, false), Some(RowKey::Next));
    assert_eq!(k(Key::Enter, NONE, false), Some(RowKey::Edit));
    assert_eq!(k(Key::Backspace, NONE, false), Some(RowKey::Withdraw));
    assert_eq!(k(Key::Delete, NONE, false), Some(RowKey::Withdraw));
    assert_eq!(k(text(" "), NONE, false), Some(RowKey::Toggle));
    assert_eq!(k(Key::Enter, CTRL, false), Some(RowKey::SendNow));
    assert_eq!(k(Key::Enter, CTRL, true), Some(RowKey::Swallow));
    assert_eq!(k(text("a"), NONE, false), Some(RowKey::Box));
    assert_eq!(k(text("A"), SHIFT, false), Some(RowKey::Box));
    assert_eq!(k(text("˚"), ALT, false), Some(RowKey::Box));
    let p = ev(text("π"), ALT);
    assert_eq!(row_key(&option(&p, PhysicalKeyCode::KeyP, false), false), None, "⌥P is the pane's");
    for (key, mods) in [(text("c"), CTRL), (Key::Command('k'), CMD), (Key::Tab, NONE), (Key::Escape, NONE)] {
        assert_eq!(k(key, mods, false), None);
    }
    assert_eq!(row_key(&ime(&ev(Key::Enter, NONE)), false), None);
}

#[test]
fn a_focused_card_takes_arrows_digits_and_hands_letters_to_the_box() {
    let k = |key: Key, mods: Mods| card_focus_key(&press(&ev(key, mods)), false);
    assert_eq!(k(Key::Tab, NONE), Some(CardFocusKey::Back));
    assert_eq!(k(Key::Down, NONE), Some(CardFocusKey::Card(CardKey::Down)));
    assert_eq!(k(Key::Enter, NONE), Some(CardFocusKey::Card(CardKey::Enter)));
    assert_eq!(k(text(" "), NONE), Some(CardFocusKey::Card(CardKey::Space)));
    assert_eq!(k(text("3"), NONE), Some(CardFocusKey::Digit(3)));
    assert_eq!(k(text("0"), NONE), Some(CardFocusKey::Box));
    assert_eq!(k(text("q"), NONE), Some(CardFocusKey::Box));
    assert_eq!(k(text("Q"), SHIFT), Some(CardFocusKey::Box));
    let p = ev(text("π"), ALT);
    assert_eq!(card_focus_key(&option(&p, PhysicalKeyCode::KeyP, false), false), None);
    for (key, mods) in [(Key::Escape, NONE), (Key::Command('.'), CMD), (text("c"), CTRL)] {
        assert_eq!(k(key, mods), None, "left to the pane, which stops");
    }
}

#[test]
fn a_held_key_that_closed_the_menu_repeats_into_nothing() {
    let four = ev(text("4"), NONE);
    let five = ev(text("5"), NONE);
    let at = |e, code, repeat| Press { code: Some(code), repeat, ..Press::bare(e) };
    let mut held = Held::default();
    held.hold(&at(&four, PhysicalKeyCode::Digit4, false));
    assert!(held.swallows(&at(&four, PhysicalKeyCode::Digit4, true)));
    assert!(held.swallows(&at(&four, PhysicalKeyCode::Digit4, true)));
    assert!(!held.swallows(&at(&five, PhysicalKeyCode::Digit5, true)));
    assert!(!held.swallows(&at(&four, PhysicalKeyCode::Digit4, false)), "a fresh press lets it go");
    assert!(!held.swallows(&at(&four, PhysicalKeyCode::Digit4, true)));
    let mut none = Held::default();
    assert!(!none.swallows(&at(&four, PhysicalKeyCode::Digit4, true)));
    held.hold(&Press::bare(&four));
    held.clear();
    assert!(!held.swallows(&Press { repeat: true, ..Press::bare(&four) }));
}

#[test]
fn the_keys_sheet_names_the_card_numbers_and_who_answers() {
    let rows = pane_keys(Provider::Claude);
    let number = rows.iter().find(|(k, _)| *k == "A number on the card (Shift+Tab)").map(|(_, d)| d.as_str());
    assert_eq!(number, Some("Choose that option at once"));
    assert!(rows.iter().all(|(k, _)| !k.contains("⌥1")), "no row mentions ⌥ with a digit");
    assert_eq!(rows[0].1, "Send, or steer the running reply: Claude reads it at its next step");
    assert_eq!(rows[1].1, "Queue while Claude works");
    let agy = pane_keys(Provider::Agy);
    assert!(agy.iter().all(|(_, d)| !d.contains("Claude")), "{agy:?}");
    assert_eq!(rows.len(), agy.len());
}

#[test]
fn ctrl_letters_follow_the_layout_and_option_letters_the_position() {
    // Dvorak: the key at QWERTY's C types j, and the one at QWERTY's I types c.
    let at = |e, code, base| Press { code: Some(code), base: Some(base), ..Press::bare(e) };
    let j = ev(text("j"), CTRL);
    let c = ev(text("c"), CTRL);
    let cx = PaneCtx { focus: KeyFocus::Composer, ..PaneCtx::default() };
    assert_eq!(composer_key(&at(&j, PhysicalKeyCode::KeyC, 'j'), ""), Some(BoxKey::Newline), "⌃J is the key that types j");
    assert_eq!(pane_key(&at(&j, PhysicalKeyCode::KeyC, 'j'), cx), None, "not a stop where QWERTY's C sits");
    assert_eq!(pane_key(&at(&c, PhysicalKeyCode::KeyI, 'c'), cx), Some(PaneKey::Stop(StopChord::CtrlC)));
    let pi = ev(text("π"), ALT);
    assert_eq!(pane_key(&at(&pi, PhysicalKeyCode::KeyP, 'l'), cx), Some(PaneKey::ModelMenu), "⌥P by where P sits");
    assert_eq!(pane_key(&at(&pi, PhysicalKeyCode::KeyR, 'p'), cx), None);
    let delta = ev(text("∆"), ALT);
    assert_eq!(pane_key(&at(&delta, PhysicalKeyCode::KeyJ, 'h'), cx), Some(PaneKey::TasksPanel), "⌥J by where J sits");
    let integral = ev(text("∫"), ALT);
    assert_eq!(pane_key(&at(&integral, PhysicalKeyCode::KeyB, 'b'), cx), None, "⌥B is not the pane's");
}

#[test]
fn shifted_option_letters_and_space_stay_off_the_box_and_controls_keep_their_keys() {
    let shift_alt = Mods { shift: true, alt: true, ..NONE };
    let p = ev(text("∏"), shift_alt);
    assert_eq!(row_key(&option(&p, PhysicalKeyCode::KeyP, false), false), None, "⌥⇧P is the pane's");
    assert_eq!(card_focus_key(&option(&p, PhysicalKeyCode::KeyP, false), false), None);
    assert_eq!(row_key(&press(&ev(text(" "), SHIFT)), false), None, "⇧Space types nothing into the box");
    assert_eq!(card_focus_key(&press(&ev(Key::Tab, SHIFT)), false), Some(CardFocusKey::Back), "any Tab goes back");
    for key in [Key::Enter, text(" ")] {
        assert_eq!(card_focus_key(&press(&ev(key, NONE)), true), None, "a chevron's own key never answers");
    }
    assert_eq!(card_focus_key(&press(&ev(text("2"), NONE)), true), Some(CardFocusKey::Digit(2)));
}
