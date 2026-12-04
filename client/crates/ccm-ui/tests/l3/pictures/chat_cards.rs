//! The waiting cards' picture cases: Claude's two-part question on its first part (header chip, pager, an option's
//! preview) and on its multi-select second part, ticked from the card Shift+Tab focused; Agy's `interaction_` choice;
//! Agy's elicitation form; Agy's permission whose always-allow carries its security warning; and Claude's strict
//! permission, starting on Deny.

use ccm_core::fake::ScenarioData;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::Case;
use crate::session_rows::ns;
use crate::support::{SHIFT, click, press, settle};
use crate::transcript::open;

pub const CASES: [Case; 6] = [
    Case {
        name: "chat-question-claude",
        scenario: "claude-question",
        data: plain,
        setup: question,
        shows: &["chat-card", "card-header", "card-pager", "card-option-0", "card-preview", "card-own", "card-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-question-claude-multi",
        scenario: "claude-question",
        data: plain,
        setup: question_multi,
        shows: &["chat-card", "card-option-1", "card-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-question-agy",
        scenario: "agy-interaction-question",
        data: plain,
        setup: interaction,
        shows: &["chat-card", "card-option-2", "card-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-form-agy",
        scenario: "agy-elicitation-form",
        data: plain,
        setup: form,
        shows: &["chat-card", "card-pager", "card-own"],
        sidebar: false,
    },
    Case {
        name: "chat-permission-warning",
        scenario: "permission-warning",
        data: plain,
        setup: warning,
        shows: &["chat-card", "card-title", "input-box", "card-warning"],
        sidebar: false,
    },
    Case {
        name: "chat-permission-deny",
        scenario: "permission-warning",
        data: plain,
        setup: strict,
        shows: &["chat-card", "card-reason", "input-box", "card-option-1"],
        sidebar: false,
    },
];

fn plain(_: &mut ScenarioData) {}

fn question(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x501));
}

/// The second part, its second option ticked with Space on the focused card.
fn question_multi(rt: &mut Runtime<State>, size: (f32, f32)) {
    question(rt, size);
    click(rt, "composer");
    press(rt, Key::Tab, SHIFT);
    press(rt, Key::Right, Mods::default());
    press(rt, Key::Down, Mods::default());
    press(rt, Key::Text(" ".into()), Mods::default());
    settle(rt);
}

fn interaction(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x601));
}

fn form(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x701));
}

/// The always-allow row highlighted, its warning under it.
fn warning(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x801));
    click(rt, "composer");
    press(rt, Key::Down, Mods::default());
    settle(rt);
}

fn strict(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x802));
}
