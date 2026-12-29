//! The model panel's list by vendor with OpenCode's own two (six are in `chat-start-opencode-tab`), the smallest window in
//! large type too.

use ccm_domain::Provider;
use rune::{Key, Mods};

use super::Case;
use super::chat_menus::start_tab;
use crate::chat::opencode::saved_default;
use crate::chat::start_tabs::{long_ids_cached, own_vendors_cached};
use crate::support::{Seed, TestApp, click, cmd, press, settle, type_text};

const fn case(name: &'static str, setup: fn(&mut TestApp, (f32, f32)), shows: &'static [&'static str]) -> Case {
    Case { name, seed: own_vendors_cached, setup, shows, sidebar: false }
}

/// `case` in large type.
const fn large(name: &'static str, setup: fn(&mut TestApp, (f32, f32)), shows: &'static [&'static str]) -> Case {
    Case { seed: in_large_type, ..case(name, setup, shows) }
}

pub const EVERY_SIZE: [Case; 4] = [
    case(
        "chat-model-opencode",
        |app, _| panel(app),
        &["model-tab-opencode", "model-search", "model-row-15", "level-default", "model-save"],
    ),
    case(
        "chat-model-opencode-seven",
        |app, _| on(app, "gpt-6-luna"),
        &["model-search", "model-row-10", "level-none", "level-max", "model-save"],
    ),
    case("chat-model-opencode-query", |app, _| narrowed(app, "flash"), &["model-search", "found", "model-row-2"]),
    case("chat-model-opencode-none", |app, _| narrowed(app, "mistral"), &["model-search", "found", "model-none"]),
];

pub const CASES: [Case; 5] = [
    case("chat-model-opencode-vendor", |app, _| narrowed(app, "zen fl"), &["model-search", "found", "vendor", "id"]),
    case("chat-model-opencode-plain", |app, _| on(app, "longcat"), &["model-search", "strip-says", "model-save"]),
    case("chat-model-opencode-unlisted", |app, _| unlisted(app), &["model-search", "model-row-0", "about", "strip-says"]),
    case("chat-model-opencode-marked", |app, _| marked(app, "flash"), &["model-search", "query", "found", "model-row-2"]),
    Case { seed: long_ids_cached, ..case("chat-model-opencode-long", |app, _| narrowed(app, "openrouter/"), &["found", "id"]) },
];

pub const NARROW_PANE: [Case; 5] = [
    large("chat-model-opencode-large", |app, _| panel(app), &["model-search", "model-row-15", "level-default", "model-save"]),
    large("chat-model-opencode-large-seven", |app, _| on(app, "gpt-6-luna"), &["model-search", "model-row-10", "level-max", "model-save"]),
    large("chat-model-opencode-large-query", |app, _| narrowed(app, "flash"), &["model-search", "found", "model-row-2"]),
    large("chat-model-opencode-large-plain", |app, _| on(app, "longcat"), &["model-search", "strip-says", "model-save"]),
    large("chat-model-opencode-large-unlisted", |app, _| unlisted(app), &["model-search", "model-row-0", "strip-says"]),
];

fn in_large_type() -> Seed {
    own_vendors_cached().settings(|c| c.typography.font_size = 16)
}

fn panel(app: &mut TestApp) {
    start_tab(app, Provider::OpenCode);
}

fn narrowed(app: &mut TestApp, query: &str) {
    panel(app);
    type_text(&mut app.rt, query);
    settle(&mut app.rt);
}

/// `query` typed and all of it marked by ⌘A.
fn marked(app: &mut TestApp, query: &str) {
    narrowed(app, query);
    cmd(&mut app.rt, 'a');
    settle(&mut app.rt);
}

/// Picked by typing `query`, at `high` where it has levels, and the panel open on it again.
fn on(app: &mut TestApp, query: &str) {
    narrowed(app, query);
    press(&mut app.rt, Key::Enter, Mods::default());
    press(&mut app.rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
    settle(&mut app.rt);
    if app.rt.find("level-high").is_some() {
        click(&mut app.rt, "level-high");
        settle(&mut app.rt);
    }
}

fn unlisted(app: &mut TestApp) {
    saved_default(app, "openrouter/z-ai/glm-5.2", Some("high"));
    panel(app);
}
