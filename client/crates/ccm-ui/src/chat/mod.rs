//! The chat pane's pure rules, each with its test table: what a key in the box means (`keys`), the one
//! action button (`button`), the `/` menu and the send verdict (`slash`), the model menu (`model`), the activity row (`activity`) and its background tasks' chip and panel (`tasks`), failure
//! notices (`notice`), a card's hint lines (`card`), Codex's questions still open (`asks`), pasted images (`attach`) and the order ↑'s take-back lands in (`take_back`). Nothing
//! here reads a clock or holds window state; the state and views layers feed them.

pub mod activity;
pub mod asks;
pub mod attach;
pub mod button;
pub mod card;
pub mod keys;
pub mod model;
pub mod notice;
pub mod slash;
pub mod stash;
pub mod take_back;
pub mod tasks;

/// The sidebar's new-session button, which a line may send the user to.
pub const NEW_BUTTON: &str = "+ New";
