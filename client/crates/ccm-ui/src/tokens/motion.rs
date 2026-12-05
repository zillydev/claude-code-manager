//! The app holds still: every change lands in the frame that commits it, with no fade, spring, glide or loop.

use rune::{GrowthSpec, Spring, edge};

/// The window root's spring for every layout and colour change under it.
pub const STILL: Spring = Spring::NONE;

/// A virtual list's growth stack (Rune requires one under `virtual_rows`): rows take their height at once, unmasked,
/// their words shown whole.
pub const STILL_GROWTH: GrowthSpec = GrowthSpec { spring: Spring::NONE, edge: edge::NO_MASK };
