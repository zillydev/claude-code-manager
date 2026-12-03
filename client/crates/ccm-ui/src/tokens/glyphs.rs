//! The app's icons as `rune::Icon::svg` statics (line glyphs on Lucide's 24-point grid, ISC), the providers' and
//! Zed's marks (Claude's and Zed's from Simple Icons, CC0; Antigravity's from Lobe Icons, MIT), and the session status
//! dots with the running dot's pulse. Path data lives only here, since its decimals would read as
//! literals anywhere else.

use ccm_domain::Provider;
use rune::{Cycle, Icon};

use super::palette::Palette;

macro_rules! line_icon {
    ($name:literal, $body:literal) => {
        Icon::svg(
            $name,
            concat!(
                r#"<svg viewBox="0 0 24 24"><g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g></svg>"
            ),
        )
    };
}

/// The sidebar's tab and tool glyphs, drawn at Lucide's lighter 1.75 stroke as the Tauri app draws them.
macro_rules! thin_icon {
    ($name:literal, $body:literal) => {
        Icon::svg(
            $name,
            concat!(
                r#"<svg viewBox="0 0 24 24"><g fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g></svg>"
            ),
        )
    };
}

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
/// The Find tab: a magnifier.
pub static FIND: Icon = thin_icon!("find", r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#);
/// The Open tab: a terminal in a square.
pub static OPEN: Icon =
    thin_icon!("open", r#"<path d="m7 11 2-2-2-2"/><path d="M11 13h4"/><rect x="3" y="3" width="18" height="18" rx="2" ry="2"/>"#);
/// Hide the sidebar (⌘B).
pub static COLLAPSE: Icon = thin_icon!("collapse", r#"<path d="m11 17-5-5 5-5"/><path d="m18 17-5-5 5-5"/>"#);
/// Show the sidebar (⌘B).
pub static EXPAND: Icon = thin_icon!("expand", r#"<path d="m6 17 5-5-5-5"/><path d="m13 17 5-5-5-5"/>"#);
/// The provider filter, while it lists both CLIs.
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
/// Where a session was forked or copied from.
pub static FORKED_FROM: Icon = line_icon!("forked-from", r#"<path d="m9 14-5-5 5-5"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/>"#);
/// A picked session row's mark, in its status dot's place.
pub static CIRCLE_CHECK: Icon = line_icon!("circle-check", r#"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"#);
/// A menu item's check and a ticked checkbox.
pub static CHECK: Icon = line_icon!("check", r#"<path d="M20 6 9 17l-5-5"/>"#);
/// A dropdown's ▾.
pub static CHEVRON_DOWN: Icon = line_icon!("chevron-down", r#"<path d="m6 9 6 6 6-6"/>"#);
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

/// A row's actions menu: ⋯.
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

/// A provider's mark and what it says to assistive tools, together so the two never disagree.
pub fn provider(provider: Provider) -> (&'static Icon, &'static str) {
    match provider {
        Provider::Claude => (&CLAUDE, "claude"),
        Provider::Agy => (&AGY, "agy"),
    }
}

/// What a session's dot says, most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// A turn is streaming: green, pulsing.
    Running,
    /// A question or permission card waits: amber.
    Waiting,
    /// A finished reply not yet read: accent.
    Unread,
    Idle,
}

impl Status {
    pub fn color(self, p: &Palette) -> Option<rune::Color> {
        match self {
            Status::Running => Some(p.working),
            Status::Waiting => Some(p.warning),
            Status::Unread => Some(p.accent),
            Status::Idle => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Waiting => "waiting for you",
            Status::Unread => "unread",
            Status::Idle => "idle",
        }
    }
}

/// The running dot's breath: full, dimmed halfway through, full again, stepped at 30 fps so it never asks for every
/// display frame; reduced motion holds it full.
pub const PULSE: Cycle = Cycle { period: 1.6, phase: 0.0, stops: &[(0.0, 1.0), (0.5, 0.35), (1.0, 1.0)], still: 1.0, fps: 30.0 };
