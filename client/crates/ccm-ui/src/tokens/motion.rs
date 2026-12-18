//! The app holds still: every change lands in the frame that commits it, with no fade, spring or glide; the one loop
//! is the Usage popover's refresh icon while a fetch is out.

use rune::{GrowthSpec, LoopSpec, Spring, edge};

/// The window root's spring for every layout and colour change under it.
pub const STILL: Spring = Spring::NONE;

/// A virtual list's growth stack (Rune requires one under `virtual_rows`): rows take their height at once, unmasked,
/// their words shown whole.
pub const STILL_GROWTH: GrowthSpec = GrowthSpec { spring: Spring::NONE, edge: edge::NO_MASK };

/// The Usage header's refresh icon while any provider's fetch is running.
pub const REFRESH_SPIN: LoopSpec = LoopSpec::rotation(0.9);
