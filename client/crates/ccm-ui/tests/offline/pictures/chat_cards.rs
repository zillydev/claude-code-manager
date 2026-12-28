//! The chat dock's card picture cases over the recorded card traces: Claude's question (its header, pager, options,
//! preview and write-in), a multi-select question with an option picked from the keys, a
//! question whose preview is a mockup taller than its card, a question naming two image files,
//! waiting and answered, and a Bash permission.

use ccm_domain::SessionState::AwaitingInput;
use rune::{Key, Mods};

use super::Case;
use super::chat::replied;
use crate::chat::HOSTED;
use crate::chat::cards::{card_images, mockup_question, question_naming_images, tall_mockup};
use crate::support::{Replay, SHIFT, Seed, TestApp, click, press, settle};
use crate::test_app::screenshots::{ASKED, with_question_images};

pub const CASES: [Case; 6] = [
    Case {
        name: "chat-question-claude",
        seed: question,
        setup: |app, _| replied(app, AwaitingInput),
        shows: &["chat-card", "card-header", "card-option-0", "card-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-question-claude-multi",
        seed: multi,
        setup: pick_multi,
        shows: &["chat-card", "card-option-1", "card-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-question-mockup",
        seed: || Seed::new().replay(HOSTED, mockup_question(&tall_mockup())),
        setup: |app, _| replied(app, AwaitingInput),
        shows: &["chat-card", "card-preview", "card-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-question-images",
        seed: || with_question_images(Seed::new(), HOSTED).replay(HOSTED, question_naming_images()),
        setup: |app, _| {
            replied(app, AwaitingInput);
            card_images(app, 2);
        },
        shows: &["chat-card", "question-images", "card-option-0", "card-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-question-images-answered",
        seed: || with_question_images(Seed::new(), HOSTED),
        setup: |app, _| {
            crate::transcript::open(app, ASKED);
            crate::transcript::images::read_named(app);
        },
        shows: &["ask-answer", "question-images"],
        sidebar: false,
    },
    Case {
        name: "chat-permission",
        seed: permission,
        setup: |app, _| replied(app, AwaitingInput),
        shows: &["chat-card", "card-title", "input-box"],
        sidebar: false,
    },
];

fn question() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/question"))
}

fn multi() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/ask-multi"))
}

fn permission() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/perm-bash"))
}

/// The card's keys given it with ⇧⇥, then ↓ and space picking the second option.
fn pick_multi(app: &mut TestApp, size: (f32, f32)) {
    replied(app, AwaitingInput);
    let _ = size;
    click(&mut app.rt, "composer");
    press(&mut app.rt, Key::Tab, SHIFT);
    press(&mut app.rt, Key::Down, Mods::default());
    press(&mut app.rt, Key::Text(" ".into()), Mods::default());
    settle(&mut app.rt);
}
