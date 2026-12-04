//! The chat pane's pure rules, ported from the Tauri app's `lib/*.ts` with their test tables: what a key in the box means (`keys`), the one
//! action button (`button`), the `/` menu and the send verdict (`slash`), the model menu (`model`), the activity row (`activity`), failure
//! notices (`notice`), a card's hint lines (`card`), pasted images (`attach`) and the order ↑'s take-back lands in (`take_back`). Nothing
//! here reads a clock or holds window state; the state and views layers feed them.

pub mod activity;
pub mod attach;
pub mod button;
pub mod card;
pub mod keys;
pub mod model;
pub mod notice;
pub mod slash;
pub mod take_back;

use ccm_domain::Provider;

/// The new-session button a line sends the user to: `+ Claude` or `+ Agy`.
pub fn new_button(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "+ Claude",
        Provider::Agy => "+ Agy",
    }
}
