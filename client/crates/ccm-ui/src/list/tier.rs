//! The list's status tiers: rows asking for the user come first, then unread replies, then running work, then the rest;
//! the sort orders rows within a tier.

use crate::tokens::glyphs::Status;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Waiting,
    Unread,
    Running,
    Background,
    Other,
}

impl Tier {
    pub fn of(status: Status) -> Tier {
        match status {
            Status::Waiting => Tier::Waiting,
            Status::Unread => Tier::Unread,
            Status::Running => Tier::Running,
            Status::Background => Tier::Background,
            Status::Idle | Status::Offline => Tier::Other,
        }
    }
}

/// Groups `at`, already in the sort's order, by `tier`; the regroup is stable, so the sort still orders each tier.
pub fn group(at: &mut [usize], tier: impl Fn(usize) -> Tier) {
    at.sort_by_cached_key(|&i| tier(i));
}
