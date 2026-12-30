//! The app's icons as `rune::Icon::svg` statics (line glyphs on Lucide's 24-point grid, ISC), the providers' and
//! Zed's marks (Claude's and Zed's from Simple Icons, CC0; Antigravity's, Codex's and OpenCode's from Lobe Icons, MIT), and the
//! session status dots. Path data lives only here, since its decimals would read as literals anywhere else.

use ccm_domain::Provider;
use rune::Icon;

use super::palette::Palette;

/// A Lucide glyph drawn at `$stroke`: 2 for most, 1.75 for the sidebar's lighter glyphs, 2.25 in the mark lane and
/// 2.75 for a picked answer's mark.
macro_rules! stroked_icon {
    ($name:literal, $stroke:literal, $body:literal) => {
        Icon::svg(
            $name,
            concat!(
                r#"<svg viewBox="0 0 24 24"><g fill="none" stroke="currentColor" stroke-width=""#,
                $stroke,
                r#"" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g></svg>"
            ),
        )
    };
}

macro_rules! line_icon {
    ($name:literal, $body:literal) => {
        stroked_icon!($name, "2", $body)
    };
}

/// The sidebar's tab and tool glyphs, drawn at Lucide's lighter 1.75 stroke.
macro_rules! thin_icon {
    ($name:literal, $body:literal) => {
        stroked_icon!($name, "1.75", $body)
    };
}

pub mod chat;

/// The empty state: two speech bubbles.
pub static SESSIONS: Icon = line_icon!(
    "sessions",
    r#"<path d="M14 9a2 2 0 0 1-2 2H6l-4 4V4a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2z"/><path d="M18 9h2a2 2 0 0 1 2 2v11l-4-4h-6a2 2 0 0 1-2-2v-1"/>"#
);
/// The Sessions tab: an open folder.
pub static SESSIONS_TAB: Icon = thin_icon!(
    "sessions-tab",
    r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#
);
/// The Bookmarks tab: a bookmark ribbon.
pub static BOOKMARK: Icon = thin_icon!("bookmark", r#"<path d="m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z"/>"#);
/// The Machine filter: a server.
pub static SERVER: Icon = thin_icon!(
    "server",
    r#"<rect x="3" y="3" width="18" height="8" rx="2"/><rect x="3" y="13" width="18" height="8" rx="2"/><path d="M7 7h.01"/><path d="M7 17h.01"/>"#
);
/// The sidebar footer's Usage button: a gauge.
pub static GAUGE: Icon = thin_icon!("gauge", r#"<path d="m12 14 4-4"/><path d="M3.34 19a10 10 0 1 1 17.32 0"/>"#);
/// Fetches again: two chasing arrows.
pub static REFRESH: Icon = thin_icon!(
    "refresh",
    r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
);
/// The Find tab: a magnifier.
pub static FIND: Icon = thin_icon!("find", r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#);
/// The Open tab: a terminal in a square.
pub static OPEN: Icon =
    thin_icon!("open", r#"<path d="m7 11 2-2-2-2"/><path d="M11 13h4"/><rect x="3" y="3" width="18" height="18" rx="2" ry="2"/>"#);
/// The Automations tab: a stopwatch.
pub static TIMER: Icon = thin_icon!("timer", r#"<path d="M10 2h4"/><path d="m12 14 3-3"/><circle cx="12" cy="14" r="8"/>"#);
/// Starts an automation's run, and stops and resumes its schedule.
pub static PLAY: Icon = thin_icon!("play", r#"<path d="M7 4.5v15l12-7.5z"/>"#);
pub static PAUSE: Icon =
    thin_icon!("pause", r#"<rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/>"#);
/// An automation's conversations.
pub static MESSAGE: Icon = thin_icon!("message", r#"<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>"#);
pub static ARROW_LEFT: Icon = thin_icon!("arrow-left", r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#);
pub static ARROW_RIGHT: Icon = thin_icon!("arrow-right", r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#);
/// Hide the sidebar (⌘B).
pub static COLLAPSE: Icon = thin_icon!("collapse", r#"<path d="m11 17-5-5 5-5"/><path d="m18 17-5-5 5-5"/>"#);
/// Show the sidebar (⌘B).
pub static EXPAND: Icon = thin_icon!("expand", r#"<path d="m6 17 5-5-5-5"/><path d="m13 17 5-5-5-5"/>"#);
/// The provider filter, while it lists every CLI.
pub static LAYERS: Icon = thin_icon!(
    "layers",
    r#"<path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z"/><path d="M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12"/><path d="M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17"/>"#
);
/// Settings: a gear.
pub static SETTINGS: Icon = thin_icon!(
    "settings",
    r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#
);
pub static CLOSE: Icon = line_icon!("close", r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#);
/// A session's note.
pub static NOTE: Icon = line_icon!("note", r#"<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/>"#);
/// A session's unsent composer draft.
pub static DRAFT: Icon = line_icon!(
    "draft",
    r#"<path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"/>"#
);
/// A folder: the session's working directory.
pub static FOLDER: Icon = line_icon!(
    "folder",
    r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#
);
/// A session's forks and copies.
pub static FORK: Icon = line_icon!(
    "fork",
    r#"<circle cx="12" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><circle cx="18" cy="6" r="3"/><path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9"/><path d="M12 12v3"/>"#
);
/// The workers a session spawned: one node over two, solid where a fork's are rings.
pub static WORKERS: Icon = line_icon!(
    "workers",
    r#"<circle cx="12" cy="5.5" r="2.25" fill="currentColor"/><circle cx="5" cy="18.5" r="2.25" fill="currentColor"/><circle cx="19" cy="18.5" r="2.25" fill="currentColor"/><path d="M12 7v4.5L6 17"/><path d="m12 11.5 6 5.5"/>"#
);
/// Where a session was forked or copied from.
pub static FORKED_FROM: Icon = line_icon!("forked-from", r#"<path d="m9 14-5-5 5-5"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/>"#);
/// A picked session row's mark, in its status dot's place.
pub static CIRCLE_CHECK: Icon = line_icon!("circle-check", r#"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"#);
/// A menu item's check and a ticked checkbox.
pub static CHECK: Icon = line_icon!("check", r#"<path d="M20 6 9 17l-5-5"/>"#);
/// The time filter.
pub static CLOCK: Icon = thin_icon!("clock", r#"<circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/>"#);
/// The font size stepper's −.
pub static MINUS: Icon = line_icon!("minus", r#"<path d="M5 12h14"/>"#);
/// A new session, and the font size stepper's +.
pub static PLUS: Icon = line_icon!("plus", r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#);
/// Open in Zed: Zed's mark, its viewBox widened so it keeps the inner margin Lucide's glyphs have.
pub static ZED: Icon = Icon::svg(
    "zed",
    r#"<svg viewBox="-2 -2 28 28"><path fill="currentColor" d="M2.25 1.5a.75.75 0 0 0-.75.75v16.5H0V2.25A2.25 2.25 0 0 1 2.25 0h20.095c1.002 0 1.504 1.212.795 1.92L10.764 14.298h3.486V12.75h1.5v1.922a1.125 1.125 0 0 1-1.125 1.125H9.264l-2.578 2.578h11.689V9h1.5v9.375a1.5 1.5 0 0 1-1.5 1.5H5.185L2.562 22.5H21.75a.75.75 0 0 0 .75-.75V5.25H24v16.5A2.25 2.25 0 0 1 21.75 24H1.655C.653 24 .151 22.788.86 22.08L13.19 9.75H9.75v1.5h-1.5V9.375A1.125 1.125 0 0 1 9.375 8.25h5.314l2.625-2.625H5.625V15h-1.5V5.625a1.5 1.5 0 0 1 1.5-1.5h13.19L21.438 1.5z"/></svg>"#,
);

/// A todo another one holds up.
pub static BAN: Icon = line_icon!("ban", r#"<circle cx="12" cy="12" r="10"/><path d="m4.9 4.9 14.2 14.2"/>"#);
/// What opens a window of its own.
pub static ARROW_UP_RIGHT: Icon = line_icon!("arrow-up-right", r#"<path d="M7 7h10v10"/><path d="M7 17 17 7"/>"#);

/// The transcript's ↑/↓ jump buttons and find's previous/next.
pub static ARROW_UP: Icon = thin_icon!("arrow-up", r#"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"#);
pub static ARROW_DOWN: Icon = thin_icon!("arrow-down", r#"<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>"#);
pub static CHEVRON_LEFT: Icon = thin_icon!("chevron-left", r#"<path d="m15 18-6-6 6-6"/>"#);
pub static CHEVRON_RIGHT: Icon = thin_icon!("chevron-right", r#"<path d="m9 18 6-6-6-6"/>"#);
/// An open fold's mark; a closed one's is `CHEVRON_RIGHT`.
pub static FOLD_OPEN: Icon = thin_icon!("fold-open", r#"<path d="m6 9 6 6 6-6"/>"#);
/// The mark lane's ticks: a bookmark's flag, a fork's branch and where this fork began.
pub static FLAG: Icon = stroked_icon!(
    "flag",
    "2.25",
    r#"<path d="M4 22V4a1 1 0 0 1 .4-.8A6 6 0 0 1 8 2c3 0 5 2 7.333 2q2 0 3.067-.8A1 1 0 0 1 20 4v10a1 1 0 0 1-.4.8A6 6 0 0 1 16 16c-3 0-5-2-8-2a6 6 0 0 0-4 1.528"/>"#
);
pub static FORK_LANE: Icon = stroked_icon!(
    "fork-lane",
    "2.25",
    r#"<circle cx="12" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><circle cx="18" cy="6" r="3"/><path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9"/><path d="M12 12v3"/>"#
);
pub static UNDO: Icon =
    stroked_icon!("undo", "2.25", r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"/>"#);
/// The header's Tree button: the fork glyph at the lighter stroke.
pub static FORK_THIN: Icon = thin_icon!(
    "fork-thin",
    r#"<circle cx="12" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><circle cx="18" cy="6" r="3"/><path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9"/><path d="M12 12v3"/>"#
);
/// The find bar's toggles (match case, whole word, regex, include tools), its hand-off to global find and its close.
pub static CASE: Icon = thin_icon!(
    "case",
    r#"<path d="m2 16 4.039-9.69a.5.5 0 0 1 .923 0L11 16"/><path d="M22 9v7"/><path d="M3.304 13h6.392"/><circle cx="18.5" cy="12.5" r="3.5"/>"#
);
pub static WHOLE_WORD: Icon = thin_icon!(
    "whole-word",
    r#"<circle cx="7" cy="12" r="3"/><path d="M10 9v6"/><circle cx="17" cy="12" r="3"/><path d="M14 7v8"/><path d="M22 17v1c0 .5-.5 1-1 1H3c-.5 0-1-.5-1-1v-1"/>"#
);
pub static REGEX: Icon = thin_icon!(
    "regex",
    r#"<path d="M17 3v10"/><path d="m12.67 5.5 8.66 5"/><path d="m12.67 10.5 8.66-5"/><path d="M9 17a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v2a2 2 0 0 0 2 2h2a2 2 0 0 0 2-2v-2z"/>"#
);
pub static WRENCH: Icon = thin_icon!(
    "wrench",
    r#"<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z"/>"#
);
pub static GLOBE: Icon = thin_icon!(
    "globe",
    r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#
);
pub static CLOSE_THIN: Icon = thin_icon!("close-thin", r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#);
/// An answered question's marks: a single choice's circle, a multiple choice's square, a typed answer's pen and the
/// picked one's heavy check.
pub static CIRCLE: Icon = line_icon!("circle", r#"<circle cx="12" cy="12" r="10"/>"#);
pub static SQUARE: Icon = line_icon!("square", r#"<rect width="18" height="18" x="3" y="3" rx="2"/>"#);
pub static PEN_LINE: Icon = stroked_icon!(
    "pen-line",
    "2.75",
    r#"<path d="M13 21h8"/><path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/>"#
);
pub static CHECK_HEAVY: Icon = stroked_icon!("check-heavy", "2.75", r#"<path d="M20 6 9 17l-5-5"/>"#);
/// `⎿` before what a command printed or how a turn ended: drawn, since the UI font has no U+23BF and its fallback is a
/// low half-height mark. On a `text-sm` line's box it runs from the cap height down to the baseline.
pub static OUTCOME: Icon = stroked_icon!("outcome", "1.25", r#"<path d="M9 6v12h7"/>"#);
/// A path chip's copy button, and an image that is not there.
pub static COPY: Icon = line_icon!(
    "copy",
    r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
);
pub static IMAGE_OFF: Icon = line_icon!(
    "image-off",
    r#"<line x1="2" x2="22" y1="2" y2="22"/><path d="M10.41 10.41a2 2 0 1 1-2.83-2.83"/><line x1="13.5" x2="6" y1="13.5" y2="21"/><line x1="18" x2="21" y1="12" y2="15"/><path d="M3.59 3.59A1.99 1.99 0 0 0 3 5v14a2 2 0 0 0 2 2h14c.55 0 1.052-.22 1.41-.59"/><path d="M21 15V5a2 2 0 0 0-2-2H9"/>"#
);
/// An archived transcript image snapshot: a small archive box.
pub static ARCHIVE: Icon = thin_icon!(
    "archive",
    r#"<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"#
);

/// A row's actions menu, and a turn's: ⋯.
pub static MORE: Icon =
    line_icon!("more", r#"<circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/>"#);

/// A provider's filled mark on the 24-point grid, drawn in the text colour around it.
macro_rules! mark {
    ($name:literal, $d:literal) => {
        Icon::svg($name, concat!(r#"<svg viewBox="0 0 24 24"><path fill="currentColor" fill-rule="evenodd" d=""#, $d, r#""/></svg>"#))
    };
}

/// Claude Code's mark: its burst of uneven rays.
pub static CLAUDE: Icon = mark!(
    "claude",
    "m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z"
);
/// Antigravity's mark: its arch.
pub static AGY: Icon = mark!(
    "agy",
    "M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z"
);

/// Codex's mark: a rounded blob with `>_` cut out.
pub static CODEX: Icon = mark!(
    "codex",
    "M8.086.457a6.105 6.105 0 013.046-.415c1.333.153 2.521.72 3.564 1.7a.117.117 0 00.107.029c1.408-.346 2.762-.224 4.061.366l.063.03.154.076c1.357.703 2.33 1.77 2.918 3.198.278.679.418 1.388.421 2.126a5.655 5.655 0 01-.18 1.631.167.167 0 00.04.155 5.982 5.982 0 011.578 2.891c.385 1.901-.01 3.615-1.183 5.14l-.182.22a6.063 6.063 0 01-2.934 1.851.162.162 0 00-.108.102c-.255.736-.511 1.364-.987 1.992-1.199 1.582-2.962 2.462-4.948 2.451-1.583-.008-2.986-.587-4.21-1.736a.145.145 0 00-.14-.032c-.518.167-1.04.191-1.604.185a5.924 5.924 0 01-2.595-.622 6.058 6.058 0 01-2.146-1.781c-.203-.269-.404-.522-.551-.821a7.74 7.74 0 01-.495-1.283 6.11 6.11 0 01-.017-3.064.166.166 0 00.008-.074.115.115 0 00-.037-.064 5.958 5.958 0 01-1.38-2.202 5.196 5.196 0 01-.333-1.589 6.915 6.915 0 01.188-2.132c.45-1.484 1.309-2.648 2.577-3.493.282-.188.55-.334.802-.438.286-.12.573-.22.861-.304a.129.129 0 00.087-.087A6.016 6.016 0 015.635 2.31C6.315 1.464 7.132.846 8.086.457zm-.804 7.85a.848.848 0 00-1.473.842l1.694 2.965-1.688 2.848a.849.849 0 001.46.864l1.94-3.272a.849.849 0 00.007-.854l-1.94-3.393zm5.446 6.24a.849.849 0 000 1.695h4.848a.849.849 0 000-1.696h-4.848z"
);

/// OpenCode's mark: an upright hollow rectangle.
pub static OPENCODE: Icon = mark!("opencode", "M16 6H8v12h8V6zm4 16H4V2h16v20z");

/// A provider's mark and what it says to assistive tools, together so the two never disagree.
pub fn provider(provider: Provider) -> (&'static Icon, &'static str) {
    match provider {
        Provider::Claude => (&CLAUDE, "claude"),
        Provider::Agy => (&AGY, "agy"),
        Provider::Codex => (&CODEX, "codex"),
        Provider::OpenCode => (&OPENCODE, "opencode"),
    }
}

/// What a session's dot says, most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// A turn is streaming: green.
    Running,
    /// Only background tasks or detached work run on: teal.
    Background,
    /// A question or permission card waits: amber.
    Waiting,
    /// A finished reply not yet read: accent.
    Unread,
    Idle,
    /// Running, background, or waiting when its machine went offline: a hollow muted ring.
    Offline,
}

impl Status {
    pub fn color(self, p: &Palette) -> Option<rune::Color> {
        match self {
            Status::Running => Some(p.working),
            Status::Background => Some(p.background),
            Status::Waiting => Some(p.warning),
            Status::Unread => Some(p.accent),
            Status::Idle | Status::Offline => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Background => "background",
            Status::Waiting => "waiting for you",
            Status::Unread => "unread",
            Status::Idle => "idle",
            Status::Offline => "offline",
        }
    }
}
