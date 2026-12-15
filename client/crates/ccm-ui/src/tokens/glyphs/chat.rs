//! The chat pane's glyphs: the composer's button marks and paperclip, the queue tray's
//! pencil, a card's own-answer pen at the card's stroke, and the start screen's branch.

use rune::Icon;

/// Send: an up arrow at the heavier 2.25 stroke.
pub static ARROW_UP_BOLD: Icon = stroked_icon!("arrow-up-bold", "2.25", r#"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"#);
/// Stop: a filled square.
pub static SQUARE_FILLED: Icon = line_icon!("square-filled", r#"<rect width="18" height="18" x="3" y="3" rx="2" fill="currentColor"/>"#);
/// ⏎ after a pill's label, and a queued row's Send now.
pub static CORNER_DOWN_LEFT: Icon = line_icon!("corner-down-left", r#"<path d="m9 10-5 5 5 5"/><path d="M20 4v7a4 4 0 0 1-4 4H4"/>"#);
/// A narrow pane's Interrupt.
pub static ZAP: Icon = line_icon!(
    "zap",
    r#"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>"#
);
/// A narrow pane's Steer.
pub static CORNER_UP_RIGHT: Icon = line_icon!("corner-up-right", r#"<path d="m15 14 5-5-5-5"/><path d="M4 20v-7a4 4 0 0 1 4-4h12"/>"#);
pub static PAPERCLIP: Icon = line_icon!(
    "paperclip",
    r#"<path d="m16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.379 8.551a6 6 0 1 0 8.485 8.485l8.379-8.551"/>"#
);
/// A queued row's Edit.
pub static PENCIL: Icon = line_icon!(
    "pencil",
    r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"#
);
/// A card's own-answer row, at the card's stroke (the transcript's `PEN_LINE` marks a picked answer heavier).
pub static PEN_LINE_THIN: Icon = line_icon!(
    "pen-line-thin",
    r#"<path d="M13 21h8"/><path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/>"#
);
/// The start screen's branch, beside the folder.
pub static GIT_BRANCH: Icon = line_icon!(
    "git-branch",
    r#"<path d="M6 3v12"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"#
);
