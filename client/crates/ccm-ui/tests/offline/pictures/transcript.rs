//! The transcript's picture cases: the 2,000-turn session at its newest turn (↑ alone over it) and scrolled up (both jump
//! buttons), a session scrolled up over two unread replies (↓ counting them), `torture-formatting` at its end and scrolled to each stress row (its RTL and emoji lines, the wide table,
//! the nested quotes and lists, the unbroken token and long link, the code block, the RTL prompt, the empty-looking line
//! and the ten-thousand-line Bash output), the captured Claude and Agy card sessions at their end and part way up, the
//! generated screenshots session at its prompt's images and at its tool result's, the thumbnails of the image files a
//! reply names by `file://` link and bare path, and by paths relative to its session's folder beside example paths no
//! file is at, a reply's Mermaid flowchart, prompts of images with no text, blank text and words (one image there
//! unreadable), prompts with images sent while Claude worked, and slash commands (a
//! skill's long prompt in a bubble under its `/name`, a setting and a bare one on one line) at rest, hovered and with a
//! setting's menu open, a long `/compact` hovered, and replies' context footers across a tool call's jump and, at the
//! end, a compaction's drop.

use super::{Case, plain};
use crate::support::{Seed, TestApp, click, press_labelled, rect, rect_in, right_click, settle};
use crate::test_app::commands::{self, with_commands};
use crate::test_app::reply_timestamps::{self, with_reply_timestamps};
use crate::test_app::screenshots::{
    IMAGE_ONLY, IMAGE_ONLY_PROMPTS, LINKS, LINKS_REPLY, NAME, PROMPT, RELATIVE, RELATIVE_REPLY, STEERED, STEERED_PROMPTS, uuid,
    with_image_links, with_image_only, with_relative_images, with_screenshots, with_steered_images,
};
use crate::test_app::tool_tokens::{self, with_tool_tokens};
use crate::test_app::turn_context::{self, with_turn_context};

pub const CASES: [Case; 37] = [
    Case { name: "transcript-long", seed: long_seed, setup: long, shows: &["transcript-scroll", "jump-top"], sidebar: false },
    Case { name: "transcript-scrolled", seed: long_seed, setup: long_scrolled, shows: &["jump-top", "jump-latest"], sidebar: false },
    Case {
        name: "transcript-scrolled-unread",
        seed: crate::transcript::unread::seed,
        setup: scrolled_unread,
        shows: &["jump-top", "jump-latest", "jump-unread-badge"],
        sidebar: false,
    },
    Case { name: "transcript-torture", seed: plain, setup: torture, shows: &["transcript-scroll"], sidebar: false },
    torture_at("transcript-torture-output", |app, _| at_top(app, TORTURE)),
    torture_at("transcript-torture-rtl", |app, _| at(app, TORTURE, "مرحبا بالعالم")),
    torture_at("transcript-torture-emoji", |app, _| at(app, TORTURE, "Family emoji")),
    torture_at("transcript-torture-table", |app, _| at(app, TORTURE, "Column 0")),
    torture_at("transcript-torture-nesting", |app, _| at(app, TORTURE, "Level one quote")),
    torture_at("transcript-torture-long", |app, _| at(app, TORTURE, "Unbroken: ")),
    torture_at("transcript-torture-code", |app, _| at(app, TORTURE, "Link: https://example.com")),
    torture_at("transcript-torture-empty", |app, _| at(app, TORTURE, "Empty-looking line follows")),
    Case { name: "transcript-cards-claude", seed: plain, setup: |app, _| open(app, CLAUDE), shows: &["transcript-scroll"], sidebar: false },
    Case {
        name: "transcript-cards-claude-mid",
        seed: plain,
        setup: |app, s| mid(app, CLAUDE, s),
        shows: &["transcript-scroll"],
        sidebar: false,
    },
    Case { name: "transcript-cards-agy", seed: plain, setup: |app, _| open(app, AGY), shows: &["transcript-scroll"], sidebar: false },
    Case { name: "transcript-cards-agy-mid", seed: plain, setup: |app, s| mid(app, AGY, s), shows: &["transcript-scroll"], sidebar: false },
    Case { name: "transcript-images", seed: shots_seed, setup: |app, _| shots(app, PROMPT), shows: &["images"], sidebar: false },
    Case {
        name: "transcript-images-result",
        seed: shots_seed,
        setup: |app, _| shots(app, REPLY),
        shows: &["result-images"],
        sidebar: false,
    },
    Case {
        name: "lightbox-fit",
        seed: shots_seed,
        setup: |app, _| lightbox_fit(app),
        shows: &["lightbox-scrim", "lightbox-image", "lightbox-dims", "lightbox-controls", "lightbox-close"],
        sidebar: false,
    },
    Case {
        name: "lightbox-zoomed",
        seed: shots_seed,
        setup: |app, _| lightbox_zoomed(app),
        shows: &["lightbox-scrim", "lightbox-image", "lightbox-controls", "lightbox-close"],
        sidebar: false,
    },
    Case {
        name: "transcript-image-links",
        seed: || with_image_links(Seed::new()),
        setup: |app, _| image_links(app),
        shows: &["inline-images"],
        sidebar: false,
    },
    Case {
        name: "transcript-relative-images",
        seed: || with_relative_images(Seed::new()),
        setup: |app, _| relative_images(app),
        shows: &["inline-images"],
        sidebar: false,
    },
    Case {
        name: "transcript-archived-images",
        seed: || with_relative_images(Seed::new()),
        setup: |app, _| archived_images(app),
        shows: &["inline-images", "image-0-note", "image-1-note"],
        sidebar: false,
    },
    Case {
        name: "lightbox-archived",
        seed: || with_relative_images(Seed::new()),
        setup: |app, _| lightbox_archived(app),
        shows: &["lightbox-scrim", "lightbox-image", "lightbox-dims", "lightbox-source", "lightbox-controls", "lightbox-close"],
        sidebar: false,
    },
    Case { name: "transcript-mermaid", seed: plain, setup: |app, _| open(app, MERMAID), shows: &["transcript-scroll"], sidebar: false },
    Case {
        name: "transcript-image-only",
        seed: || with_image_only(Seed::new()),
        setup: |app, _| image_only(app, IMAGE_ONLY_PROMPTS[0]),
        shows: &["images"],
        sidebar: false,
    },
    Case {
        name: "transcript-image-focused",
        seed: || with_image_only(Seed::new()),
        setup: |app, _| image_focused(app, IMAGE_ONLY_PROMPTS[1]),
        shows: &["images"],
        sidebar: false,
    },
    Case {
        name: "transcript-image-worded",
        seed: || with_image_only(Seed::new()),
        setup: |app, _| image_only(app, IMAGE_ONLY_PROMPTS[2]),
        shows: &["bubble", "images"],
        sidebar: false,
    },
    Case {
        name: "transcript-steered-images",
        seed: || with_steered_images(Seed::new()),
        setup: |app, _| images_at(app, STEERED, STEERED_PROMPTS[0]),
        shows: &["bubble", "images"],
        sidebar: false,
    },
    Case {
        name: "transcript-commands",
        seed: commands_seed,
        setup: |app, _| at_top(app, commands::NAME),
        shows: &["command-pill", "bubble", "prompt-mark", "outcome-mark"],
        sidebar: false,
    },
    Case {
        name: "transcript-commands-hover",
        seed: commands_seed,
        setup: commands_hover,
        shows: &["command-pill", "actions", "copy-id"],
        sidebar: false,
    },
    Case {
        name: "transcript-commands-menu",
        seed: commands_seed,
        setup: |app, _| {
            at_top(app, commands::NAME);
            right_click(&mut app.rt, &format!("turn:{}", uuid(commands::LINES[1])));
        },
        shows: &["turn-menu", "turn-fork"],
        sidebar: false,
    },
    Case {
        name: "transcript-commands-long-hover",
        seed: commands_seed,
        setup: long_command_hover,
        shows: &["prompt-mark", "actions", "copy-id"],
        sidebar: false,
    },
    Case {
        name: "transcript-turn-context",
        seed: || with_turn_context(Seed::new()),
        setup: |app, _| at_top(app, turn_context::NAME),
        shows: &["context-footer", "context-tokens"],
        sidebar: false,
    },
    Case {
        name: "transcript-turn-context-end",
        seed: || with_turn_context(Seed::new()),
        setup: |app, _| open(app, turn_context::NAME),
        shows: &["context-footer", "context-tokens"],
        sidebar: false,
    },
    Case {
        name: "transcript-tool-tokens",
        seed: || with_tool_tokens(Seed::new()),
        setup: |app, _| at_top(app, tool_tokens::NAME),
        shows: &["tool-tokens-chip", "tool-tokens", "changes"],
        sidebar: false,
    },
    Case {
        name: "transcript-reply-timestamps",
        seed: || with_reply_timestamps(Seed::new()),
        setup: |app, _| at_top(app, reply_timestamps::NAME),
        shows: &["block-time"],
        sidebar: false,
    },
];

pub(super) const TORTURE: &str = "torture-formatting";
pub(super) const CLAUDE: &str = "claude-tool-cards";
pub(super) const AGY: &str = "agy-tool-cards";
const MERMAID: &str = "shapes/mermaid";

const fn torture_at(name: &'static str, setup: fn(&mut TestApp, (f32, f32))) -> Case {
    Case { name, seed: plain, setup, shows: &["transcript-scroll"], sidebar: false }
}

/// Two replies landed under a reader scrolled up.
fn scrolled_unread(app: &mut TestApp, _: (f32, f32)) {
    open(app, crate::transcript::unread::READ);
    up(app, 600.0);
    for _ in 0..2 {
        app.land_exchange(crate::transcript::unread::READ, "Moved the watermark to the scroll.");
    }
}

/// The shared fixtures holding the generated 2,000-turn session, `long`.
pub(super) fn long_seed() -> Seed {
    Seed::new().with_long()
}

/// Opens fixture `name` from the list and lets its transcript land at its end.
pub(super) fn open(app: &mut TestApp, name: &str) {
    crate::transcript::open(app, name);
}

/// Wheels the transcript up by `dy` points.
pub(super) fn up(app: &mut TestApp, dy: f32) {
    let rt = &mut app.rt;
    let Some((x, y)) = rt.find("transcript-scroll") else { panic!("no transcript") };
    rt.pointer_move(x, y);
    rt.wheel(x, y, dy);
    settle(rt);
}

fn shots_seed() -> Seed {
    with_screenshots(Seed::new())
}

/// The screenshots session in Everything, its images decoded, scrolled to `needle`.
fn shots(app: &mut TestApp, needle: &str) {
    open(app, NAME);
    app.rt.update(|s, _| s.session_mut().set_mode("everything"));
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    to_text(app, needle);
}

/// The screenshots session with the first wide screenshot open in the lightbox at Fit.
fn lightbox_fit(app: &mut TestApp) {
    shots(app, PROMPT);
    press_labelled(&mut app.rt, "Image 1, click to view");
    settle(&mut app.rt);
}

/// The screenshots session with the first wide screenshot zoomed to 200% and panned in the lightbox.
fn lightbox_zoomed(app: &mut TestApp) {
    lightbox_fit(app);
    click(&mut app.rt, "lightbox-actual");
    for _ in 0..3 {
        click(&mut app.rt, "lightbox-zoom-in");
    }
    app.rt.wheel_event(rune::WheelEvent::new(-180.0, -40.0).at(640.0, 400.0).precise(true));
    settle(&mut app.rt);
}

/// The image-links session, the files its reply names read and decoded, scrolled to the reply.
fn image_links(app: &mut TestApp) {
    open(app, LINKS);
    crate::transcript::images::read_named(app);
    to_text(app, LINKS_REPLY);
}

/// The relative-images session, the files its reply names read and decoded, scrolled to the reply.
fn relative_images(app: &mut TestApp) {
    open(app, RELATIVE);
    crate::transcript::images::read_named(app);
    to_text(app, RELATIVE_REPLY);
}

/// Captures relative images, deletes the first and overwrites the second, then reopens so both `archived` and
/// `snapshot` notes draw under their thumbnails.
fn archived_images(app: &mut TestApp) {
    use ccm_domain::backend::transcript::ImageSource;
    use ccm_ui::state::catalog::TurnPicture;
    open(app, RELATIVE);
    crate::transcript::images::read_named(app);
    let local = ccm_domain::MachineId::Local;
    let find = |app: &TestApp, file: &str| {
        app.rt.state.session().data().turn_pictures[&local]
            .keys()
            .find(|k| k.path.ends_with(&format!("/work/{file}")))
            .map(|k| k.path.clone())
            .unwrap_or_else(|| panic!("missing {file}"))
    };
    let bare = find(app, "shots/bare.png");
    let link = find(app, "shots/link shot.png");
    std::fs::remove_file(&bare).unwrap_or_else(|e| panic!("{bare}: {e}"));
    std::fs::write(&link, crate::test_app::screenshots::png(16, 16, 4)).unwrap_or_else(|e| panic!("{link}: {e}"));
    open(app, "inbox/dark");
    open(app, RELATIVE);
    app.pump_until("archived and snapshot sources loaded", |rt| {
        let pics = &rt.state.session().data().turn_pictures[&local];
        let is_arch = pics.iter().any(|(k, v)| k.path == bare && matches!(v, TurnPicture::Read(ti) if ti.source == ImageSource::Archived));
        let is_snap = pics.iter().any(|(k, v)| k.path == link && matches!(v, TurnPicture::Read(ti) if ti.source == ImageSource::Snapshot));
        is_arch && is_snap
    });
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    to_text(app, RELATIVE_REPLY);
}

/// Opens the deleted `shots/bare.png` link so its archived snapshot renders in the lightbox with the archived pill.
fn lightbox_archived(app: &mut TestApp) {
    archived_images(app);
    app.rt.update(|s, tx| s.session_mut().open_link("shots/bare.png", tx));
    settle(&mut app.rt);
}

/// The image-only session, its images decoded, scrolled to the prompt on line `n`.
fn image_only(app: &mut TestApp, n: u32) {
    images_at(app, IMAGE_ONLY, n);
}

/// Session `name`, its images decoded, scrolled to the prompt on line `n`.
fn images_at(app: &mut TestApp, name: &str, n: u32) {
    open(app, name);
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    crate::support::reveal_turn(&mut app.rt, &format!("turn:{}", uuid(n)));
}

/// `image_only`'s prompt on line `n` with its first thumbnail focused as the keyboard focuses it, its ring showing.
fn image_focused(app: &mut TestApp, n: u32) {
    image_only(app, n);
    let turn = format!("turn:{}", uuid(n));
    app.rt.update(move |_, tx| tx.focus(turn, true));
    settle(&mut app.rt);
}

pub(super) fn commands_seed() -> Seed {
    with_commands(Seed::new())
}

/// The slash-commands session at its end, the pointer on the long `/compact` that wraps short of its actions.
fn long_command_hover(app: &mut TestApp, _: (f32, f32)) {
    open(app, commands::NAME);
    let row = format!("turn:{}", uuid(commands::LONG_COMPACT_LINE));
    let [x, y, w, _] = rect_in(&app.rt, &row, "command");
    app.rt.pointer_move(x + w / 2.0, y + 2.0);
    app.rt.frame(0.0);
}

/// The slash-commands session at its top, the pointer on the skill's head.
fn commands_hover(app: &mut TestApp, _: (f32, f32)) {
    at_top(app, commands::NAME);
    let row = format!("turn:{}", uuid(commands::LINES[0]));
    let [x, y, w, _] = rect_in(&app.rt, &row, "head");
    app.rt.pointer_move(x + w / 2.0, y + 2.0);
    app.rt.frame(0.0);
}

fn long(app: &mut TestApp, _: (f32, f32)) {
    open(app, "long");
}

fn long_scrolled(app: &mut TestApp, _: (f32, f32)) {
    open(app, "long");
    up(app, SCROLLED);
}

fn torture(app: &mut TestApp, _: (f32, f32)) {
    open(app, TORTURE);
}

fn mid(app: &mut TestApp, name: &str, (_, h): (f32, f32)) {
    open(app, name);
    up(app, h * PAGES);
}

/// Fixture `name` open, scrolled to `needle`.
pub(super) fn at(app: &mut TestApp, name: &str, needle: &str) {
    open(app, name);
    to_text(app, needle);
}

pub(super) fn at_top(app: &mut TestApp, name: &str) {
    open(app, name);
    for _ in 0..TRIES {
        if app.rt.state.session().transcript_view().scroll.at_top() {
            return;
        }
        up(app, TO_TOP);
    }
    panic!("the transcript never reached its top");
}

/// Wheels the transcript up a page at a time from where it is until a text containing `needle` is drawn, and brings
/// that text a quarter of the way down the viewport (the row above it in view too), as a reader scrolls back to a turn.
pub(super) fn to_text(app: &mut TestApp, needle: &str) {
    to_text_at(app, needle, LAND);
}

/// Like `to_text`, landing `needle` at `land` of the viewport's height from its top.
pub(super) fn to_text_at(app: &mut TestApp, needle: &str, land: f32) {
    seek(app, needle, land, PAGE);
}

/// Like `to_text`, wheeling down from where it is and landing `needle` at the viewport's top.
pub(super) fn down_to_text(app: &mut TestApp, needle: &str) {
    seek(app, needle, 0.0, -PAGE);
}

fn seek(app: &mut TestApp, needle: &str, land: f32, page: f32) {
    let [_, top, _, h] = rect(&app.rt, "transcript-scroll");
    for _ in 0..TRIES {
        let found = app.rt.elements().into_iter().find(|e| {
            !e.exiting && e.visible[3] > 0.0 && e.path.contains("/transcript") && e.text.as_deref().is_some_and(|t| t.contains(needle))
        });
        if let Some(e) = found {
            up(app, top + h * land - e.rect[1]);
            return;
        }
        up(app, h * page);
    }
    panic!("{needle:?} never scrolled into view");
}

/// The screenshots session's reply, under its tool result.
const REPLY: &str = "The wide strip is cut off";
/// How far the scrolled cases wheel up: well off the bottom, short of the top.
const SCROLLED: f32 = 2400.0;
const PAGES: f32 = 1.5;
/// Pages a search wheels before giving up.
const TRIES: usize = 100;
/// One wheel towards the top, past any session's height.
const TO_TOP: f32 = 1.0e6;
/// A page, less a little so no text is skipped between two pages.
const PAGE: f32 = 0.8;
/// Where in the viewport the text a search finds lands, as a fraction of its height from the top.
const LAND: f32 = 0.25;
