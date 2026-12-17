//! The sidebar's update notice under the session list: ready with Restart, waiting on a running turn, and a restart that
//! failed with Retry.

use super::{Case, plain};
use crate::support::{Seed, TestApp};
use crate::update::{FakeHost, blocked, failed, ready};

pub const CASES: [Case; 3] = [
    Case { name: "update-ready", seed: ready_seed, setup: settled, shows: &["update-ready", "update-restart"], sidebar: true },
    Case { name: "update-blocked", seed: blocked_seed, setup: settled, shows: &["update-blocked", "update-reason"], sidebar: true },
    Case { name: "update-failed", seed: failed_seed, setup: settled, shows: &["update-failed", "update-retry"], sidebar: true },
];

fn ready_seed() -> Seed {
    plain().update(FakeHost::new(ready("24")))
}

fn blocked_seed() -> Seed {
    plain().update(FakeHost::new(blocked("24")))
}

fn failed_seed() -> Seed {
    plain().update(FakeHost::new(failed("24")))
}

fn settled(app: &mut TestApp, _: (f32, f32)) {
    app.settle();
}
