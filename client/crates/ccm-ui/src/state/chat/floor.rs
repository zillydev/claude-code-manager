//! The dock's floors in a short pane: the waiting card keeps its head, its keys line and its rows down to the first
//! option (`RequestFrame`'s `onFloor`) while the rows between scroll, and the box its lines in what is left. A column's
//! own minimum is its whole content and these heights are known only once laid out, so the dock measures them and the
//! next view floors it.

use rune::Tx;

use crate::state::State;
use crate::tokens::size;
use crate::tokens::transcript::MEASURE_SLOP;

/// The parts of the dock whose layout makes its floors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockPart {
    /// The whole card.
    Frame,
    /// The scroller its rows sit in.
    Scroller,
    /// The rows' column inside the scroller.
    Rows,
    /// The first option row.
    First,
    /// The notices over the card.
    Notices,
}

/// The dock's parts as last laid out: heights, and the tops and bottom in window points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DockFloors {
    frame_h: f32,
    scroller_h: f32,
    rows_top: f32,
    rows_h: f32,
    first_bottom: Option<f32>,
    notices_h: f32,
}

impl DockFloors {
    /// The least height the card is squeezed to: all of it but its scroller, and its rows down to the first option's
    /// bottom (all of them when shorter); zero until the card has been laid out.
    pub fn px(&self) -> f32 {
        let Some(bottom) = self.first_bottom else { return size::ZERO };
        let one = (bottom - self.rows_top).min(self.rows_h);
        (self.frame_h - self.scroller_h + one).max(size::ZERO).ceil()
    }

    fn laid(&mut self, part: DockPart, [_, y, _, h]: [f32; 4]) {
        match part {
            DockPart::Frame => self.frame_h = h,
            DockPart::Scroller => self.scroller_h = h,
            DockPart::Rows => (self.rows_top, self.rows_h) = (y, h),
            DockPart::First => self.first_bottom = Some(y + h),
            DockPart::Notices => self.notices_h = h,
        }
    }
}

impl State {
    /// `part` of the dock laid out at `rect`: the view runs again only when a floor moved.
    pub fn dock_laid(&mut self, part: DockPart, rect: [f32; 4], tx: &mut Tx) {
        let floors = |f: &DockFloors| (f.px(), f.notices_h);
        let before = floors(&self.chat.floors);
        self.chat.floors.laid(part, rect);
        let after = floors(&self.chat.floors);
        if (after.0 - before.0).abs() < MEASURE_SLOP && (after.1 - before.1).abs() < MEASURE_SLOP {
            tx.live_only();
        }
    }

    /// The shown card's floor, for its view.
    pub fn card_floor(&self) -> f32 {
        self.chat.floors.px()
    }

    /// The notices' height as last laid out.
    pub fn notices_h(&self) -> f32 {
        self.chat.floors.notices_h
    }
}

#[cfg(test)]
mod tests;
