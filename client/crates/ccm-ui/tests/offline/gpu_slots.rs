//! The GPU slots sibling worktrees' suites share: a slot has one holder at a time, however many files open it, and is
//! free again once its holder drops it. A process the suite starts (a CLI's host) holds a copy of every open file from
//! its fork to its exec, so the slot frees once any such start has passed its exec.

use crate::support::gpu_slot::try_take_in;

#[test]
fn a_slot_stays_taken_until_its_holder_drops_it() {
    let dir = tempfile::tempdir().unwrap();
    let first = try_take_in(dir.path(), 2).expect("slot 0 is free");
    let _second = try_take_in(dir.path(), 2).expect("slot 1 is free");
    assert!(try_take_in(dir.path(), 2).is_none(), "both slots are held");
    drop(first);
    let free = ccm_core::timing::poll_until(std::time::Duration::from_secs(5), || try_take_in(dir.path(), 2).is_some());
    assert!(free, "the dropped slot is free again");
}
