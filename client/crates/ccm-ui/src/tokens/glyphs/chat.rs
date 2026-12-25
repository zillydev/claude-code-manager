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
/// A narrow pane's Queue.
pub static LIST_PLUS: Icon =
    line_icon!("list-plus", r#"<path d="M11 12H3"/><path d="M16 6H3"/><path d="M16 18H3"/><path d="M18 9v6"/><path d="M21 12h-6"/>"#);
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
/// A background task's kind in its chip and panel row: a shell, a subagent, a workflow; a timer takes `CLOCK`.
pub static SQUARE_TERMINAL: Icon = line_icon!(
    "square-terminal",
    r#"<path d="m7 11 2-2-2-2"/><path d="M11 13h4"/><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/>"#
);
pub static USER: Icon = line_icon!("user", r#"<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>"#);
pub static WORKFLOW: Icon = line_icon!(
    "workflow",
    r#"<rect width="8" height="8" x="3" y="3" rx="2"/><path d="M7 11v4a2 2 0 0 0 2 2h4"/><rect width="8" height="8" x="13" y="13" rx="2"/>"#
);
/// The task chip's opener.
pub static CHEVRON_DOWN: Icon = line_icon!("chevron-down", r#"<path d="m6 9 6 6 6-6"/>"#);
/// The start screen's branch, beside the folder.
pub static GIT_BRANCH: Icon = line_icon!(
    "git-branch",
    r#"<path d="M6 3v12"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"#
);
/// The composer's Prompt Stash chip and popover header.
pub static ARCHIVE: Icon = line_icon!(
    "archive",
    r#"<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"#
);
/// Dropping a stashed prompt row.
pub static TRASH: Icon = line_icon!(
    "trash",
    r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/>"#
);
/// A refusal's or a failure's card.
pub static TRIANGLE_ALERT: Icon = line_icon!(
    "triangle-alert",
    r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
);
/// A space's hook on the start screen.
pub static TERMINAL: Icon = line_icon!("terminal", r#"<path d="m4 17 6-6-6-6"/><path d="M12 19h8"/>"#);
