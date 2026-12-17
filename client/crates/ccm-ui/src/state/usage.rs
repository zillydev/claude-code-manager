//! The sidebar's Usage popover in one window: open while the pointer is over the footer's button or the card above it,
//! closing a grace after it left both (so crossing the gap between them never closes it), or at once on Escape. Opening
//! it fetches each provider whose limits are unknown or stale.

use std::time::Duration;

use ccm_domain::Provider;
use rune::Tx;

use super::State;
use super::moment::{Moment, flush};

/// How long the popover stays after the pointer left the button and the card.
pub const LEAVE_GRACE: Duration = Duration::from_millis(200);

/// What the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Button,
    Card,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsagePeek {
    pub open: bool,
    over_button: bool,
    over_card: bool,
    closing: Option<Moment<()>>,
}

impl State {
    pub fn usage_open(&self) -> bool {
        self.usage.open
    }

    /// A hover change on the button or the card: entering either opens the popover and keeps it; leaving the last of
    /// them starts the grace. The card's enter can land before the button's leave, hence a flag each.
    pub fn usage_hovered(&mut self, part: Part, inside: bool, tx: &mut Tx) {
        match part {
            Part::Button => self.usage.over_button = inside,
            Part::Card => self.usage.over_card = inside,
        }
        if inside {
            self.usage.closing = None;
            if !self.usage.open {
                self.usage.open = true;
                self.shared.refresh_stale_usage();
            }
        } else if self.usage.open && !self.usage.over_button && !self.usage.over_card && self.usage.closing.is_none() {
            self.usage.closing = Some(Moment::new(()));
            tx.request_poll();
        }
    }

    /// `poll`'s part: the popover closes once the grace has passed with the pointer outside both; true when it closed.
    pub(super) fn flush_usage(&mut self, now: f64, tx: &mut Tx) -> bool {
        if !flush(&mut self.usage.closing, LEAVE_GRACE, now, tx) {
            return false;
        }
        self.usage.open = false;
        true
    }

    /// Escape: closes it at once; false when it was not open.
    pub(super) fn close_usage(&mut self) -> bool {
        let was = self.usage.open;
        self.usage.open = false;
        self.usage.closing = None;
        was
    }

    /// The header's Refresh (every provider) or a row's Retry (that provider).
    pub fn refresh_usage(&mut self, provider: Option<Provider>) {
        self.shared.refresh_usage(provider);
    }
}
