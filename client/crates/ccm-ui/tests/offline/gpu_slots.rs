//! The GPU slots sibling worktrees' suites share: a slot has one holder at a time, however many files open it, and is
//! free again once its holder drops it. A process the suite starts (a CLI's host) holds a copy of every open file from
//! its fork to its exec, so the slot frees once any such start has passed its exec.

use std::sync::mpsc;
use std::time::Duration;

use crate::support::gpu_slot::{count_from, take_in, try_take_in};

#[test]
fn a_slot_stays_taken_until_its_holder_drops_it() {
    let dir = tempfile::tempdir().unwrap();
    let first = try_take_in(dir.path(), 2).expect("slot 0 is free");
    let _second = try_take_in(dir.path(), 2).expect("slot 1 is free");
    assert!(try_take_in(dir.path(), 2).is_none(), "both slots are held");
    drop(first);
    let free = ccm_core::timing::poll_until(Duration::from_secs(5), || try_take_in(dir.path(), 2).is_some());
    assert!(free, "the dropped slot is free again");
}

#[test]
fn a_waiter_takes_whichever_slot_frees_first() {
    for freed in [1, 0] {
        let dir = tempfile::tempdir().unwrap();
        let mut held: Vec<_> = (0..2).map(|i| try_take_in(dir.path(), 2).unwrap_or_else(|| panic!("slot {i} is free"))).collect();
        let (taken, heard) = mpsc::channel();
        let path = dir.path().to_path_buf();
        let waiter = std::thread::spawn(move || {
            let _slot = take_in(&path, 2);
            taken.send(()).unwrap();
        });
        assert!(heard.recv_timeout(Duration::from_millis(100)).is_err(), "the waiter took a held slot");
        drop(held.remove(freed));
        heard.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|e| panic!("slot {freed} freed and the waiter still waits: {e}"));
        waiter.join().unwrap();
    }
}

#[test]
fn the_slot_count_is_four_unless_the_environment_holds_a_positive_one() {
    for (set, count) in [(None, 4), (Some("7"), 7), (Some(" 2 "), 2), (Some("0"), 4), (Some("-1"), 4), (Some("many"), 4), (Some(""), 4)] {
        assert_eq!(count_from(set), count, "CCM_GPU_SLOTS={set:?}");
    }
}
