//! The GPU slots sibling worktrees' suites share: a slot has one holder at a time, however many files open it, and is
//! free again once its holder drops it.

use crate::support::gpu_slot::try_take_in;

#[test]
fn a_slot_stays_taken_until_its_holder_drops_it() {
    let dir = tempfile::tempdir().unwrap();
    let first = try_take_in(dir.path(), 2).expect("slot 0 is free");
    let _second = try_take_in(dir.path(), 2).expect("slot 1 is free");
    assert!(try_take_in(dir.path(), 2).is_none(), "both slots are held");
    drop(first);
    assert!(try_take_in(dir.path(), 2).is_some(), "the dropped slot is free again");
}
