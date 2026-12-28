//! An automation's pages: the columns of its run list and of its setup card, and the output's lines.

/// The gap over each block of a page, and over a section's caption.
pub const BLOCK_GAP: f32 = 12.0;
pub const SECTION_GAP: f32 = 24.0;
/// The run list's columns: the mark's slot, when it was due, and its status.
pub const MARK_W: f32 = 20.0;
pub const DUE_W: f32 = 124.0;
pub const STATUS_W: f32 = 84.0;
/// The narrowest a pane fits those columns beside what the run says; a narrower one drops the facts.
pub const WIDE_ROW_W: f32 = 520.0;
/// A run's mark: its dot, the small one of a run with nothing to say, and the ring of one that never ran.
pub const DOT: f32 = 7.0;
pub const SMALL_DOT: f32 = 3.0;
pub const RING: f32 = 7.0;
/// The setup card's label column.
pub const LABEL_W: f32 = 60.0;
/// The most cards that say what an automation needs before the rest are counted.
pub const NEEDS_SHOWN: usize = 3;
/// The output's time column, and the line height its rows are estimated at.
pub const TIME_W: f32 = 68.0;
pub const LINE_H: f32 = 19.0;
/// The most lines a run's page shows its output in at least, in a window too short for more.
pub const OUTPUT_MIN_H: f32 = 160.0;
