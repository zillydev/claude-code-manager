//! The keymap's chords, on any keyboard layout.

use rune::{Key, KeyEvent, Mods};

use super::{Action, action};
use crate::state::Tab;

fn chord(key: Key, shift: bool) -> KeyEvent {
    KeyEvent { key, mods: Mods { cmd: true, shift, ..Mods::default() } }
}

#[test]
fn every_shortcut_maps_to_its_action() {
    let cases = [
        ('1', false, Action::Tab(Tab::Sessions)),
        ('2', false, Action::Tab(Tab::Bookmarks)),
        ('3', false, Action::Find),
        ('f', true, Action::Find),
        ('F', true, Action::Find),
        ('4', false, Action::Tab(Tab::Open)),
        ('5', false, Action::Tab(Tab::Automations)),
        ('b', false, Action::ToggleSidebar),
        (',', false, Action::Settings),
        ('p', false, Action::ProjectPicker),
        ('j', false, Action::Workers),
        ('n', false, Action::NewWindow(ccm_domain::window::WindowKind::Session)),
        ('.', false, Action::Stop),
        ('f', false, Action::FindInSession),
        ('g', false, Action::FindNext),
        ('g', true, Action::FindPrevious),
        ('G', true, Action::FindPrevious),
        ('d', true, Action::CycleMode),
        ('D', true, Action::CycleMode),
        (']', false, Action::NextMark),
        ('[', false, Action::PreviousMark),
    ];
    for (c, shift, expected) in cases {
        assert_eq!(action(&chord(Key::Command(c), shift), None), Some(expected), "{c} shift {shift}");
    }
}

#[test]
fn keys_that_are_no_shortcut_pass() {
    assert_eq!(action(&chord(Key::Command('d'), false), None), None, "⌘D alone is no shortcut");
    assert_eq!(action(&chord(Key::Command('6'), false), None), None);
    assert_eq!(action(&chord(Key::Command('p'), true), None), None);
    assert_eq!(action(&chord(Key::Command('a'), true), None), None, "⇧⌘A is the project selector's own");
    assert_eq!(action(&chord(Key::Command('}'), true), None), None, "⇧⌘] is no step");
    assert_eq!(action(&KeyEvent { key: Key::Text("b".into()), mods: Mods::default() }, None), None, "no ⌘, no chord");
    let opt = KeyEvent { key: Key::Command('b'), mods: Mods { cmd: true, alt: true, ..Mods::default() } };
    assert_eq!(action(&opt, None), None);
}

#[test]
fn a_non_latin_layout_falls_back_to_the_base_key() {
    // ⌘B on a Russian layout types 'и' on the B key.
    assert_eq!(action(&chord(Key::Command('и'), false), Some('b')), Some(Action::ToggleSidebar));
    // A typed Latin letter wins over the base (Dvorak - QWERTY ⌘ reports the QWERTY base).
    assert_eq!(action(&chord(Key::Command('n'), false), Some('b')), Some(Action::NewWindow(ccm_domain::window::WindowKind::Session)));
}
