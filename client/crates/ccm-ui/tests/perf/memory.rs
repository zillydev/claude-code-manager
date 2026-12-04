//! What a second window over `long-session` adds to this process's footprint, and what five more opened and closed
//! leave behind. Read in-process from `phys_footprint`: CPU-side only, since a headless runtime draws to no GPU
//! target, so not comparable to the app binary's footprint. Runs alone (`--exact`), since earlier tests in the same
//! process leave the allocator's high-water mark behind.

use ccm_ui::State;
use ccm_ui::state::on_close;
use rune::Runtime;

use crate::support::{second_window, settle, sid};
use crate::{LONG, WINDOW, ns, opened, wheel_to_bottom, wheel_to_top};

const SECOND_WINDOW_MAX_MIB: f64 = 128.0;
const CYCLE_GROWTH_MAX_MIB: f64 = 16.0;
const CYCLES: usize = 5;
const MIB: f64 = 1024.0 * 1024.0;

fn footprint_mib() -> f64 {
    let pid = i32::try_from(std::process::id()).unwrap_or_else(|e| panic!("{e}"));
    let bytes = ccm_core::process::phys_footprint(pid).unwrap_or_else(|| panic!("no phys_footprint for {pid}"));
    bytes as f64 / MIB
}

/// A second window on `long-session`'s session beside `first`, settled with it.
fn another(first: &mut Runtime<State>) -> Runtime<State> {
    let (_, mut rt) = second_window(first, Some(sid(&ns(LONG))));
    settle(&mut rt);
    settle(first);
    assert!(!rt.state.transcript_view().rows().is_empty(), "the second window shows the session");
    rt
}

/// Closes `window` as Rune does (its `on_close`, then the runtime goes) and lets `first` take that in.
fn close(first: &mut Runtime<State>, mut window: Runtime<State>) {
    window.update(on_close);
    drop(window);
    settle(first);
}

#[test]
#[ignore = "perf: make perf-client"]
fn a_second_window_and_five_open_close_cycles_keep_phys_footprint_bounded() {
    let (_backend, mut rt) = opened("long-session", LONG, WINDOW);
    wheel_to_top(&mut rt);
    settle(&mut rt);
    wheel_to_bottom(&mut rt);
    settle(&mut rt);
    let one = footprint_mib();
    let second = another(&mut rt);
    let two = footprint_mib();
    close(&mut rt, second);
    for _ in 0..CYCLES {
        let window = another(&mut rt);
        close(&mut rt, window);
    }
    let after = footprint_mib();
    eprintln!("memory (in-process, CPU-side, no GPU target): one {one:.1} MiB, two {two:.1} MiB, after {CYCLES} cycles {after:.1} MiB");
    assert!(two - one <= SECOND_WINDOW_MAX_MIB, "a second window added {:.1} MiB", two - one);
    assert!(after - two <= CYCLE_GROWTH_MAX_MIB, "{CYCLES} open/close cycles grew {:.1} MiB", after - two);
}
