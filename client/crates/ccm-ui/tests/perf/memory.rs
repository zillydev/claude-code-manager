//! What a second window over the generated 2,000-turn session adds to this process's footprint, and what five more
//! opened and closed leave behind. Read in-process from `phys_footprint`: CPU-side only, since a headless runtime draws
//! to no GPU target, so not comparable to the app binary's footprint. Runs alone (`--exact`), since earlier tests in the
//! same process leave the allocator's high-water mark behind.

use ccm_ui::WindowShell;
use ccm_ui::state::on_close;
use rune::Runtime;

use crate::support::{TestApp, settle};
use crate::{LONG, WINDOW, opened, wheel_to_bottom, wheel_to_top};

const SECOND_WINDOW_MAX_MIB: f64 = 128.0;
const CYCLE_GROWTH_MAX_MIB: f64 = 16.0;
const CYCLES: usize = 5;
const MIB: f64 = 1024.0 * 1024.0;

fn footprint_mib() -> f64 {
    let pid = i32::try_from(std::process::id()).unwrap_or_else(|e| panic!("{e}"));
    let bytes = ccm_core::process::phys_footprint(pid).unwrap_or_else(|| panic!("no phys_footprint for {pid}"));
    bytes as f64 / MIB
}

/// A second window on the long session beside `first`'s, settled with it.
fn another(first: &mut TestApp) -> Runtime<WindowShell> {
    let (_, mut rt) = first.second_window(Some(first.sid(LONG)));
    first.pump_with(&mut [&mut rt], "the second window's transcript", |_, others| {
        !others[0].state.session().transcript_view().rows().is_empty()
    });
    settle(&mut rt);
    settle(&mut first.rt);
    rt
}

/// Closes `window` as Rune does (its `on_close`, then the runtime goes) and lets `first` take that in.
fn close(first: &mut TestApp, mut window: Runtime<WindowShell>) {
    window.update(on_close);
    drop(window);
    settle(&mut first.rt);
}

#[test]
#[ignore = "perf: make perf-client"]
fn a_second_window_and_five_open_close_cycles_keep_phys_footprint_bounded() {
    let mut app = opened(LONG, WINDOW);
    wheel_to_top(&mut app.rt);
    settle(&mut app.rt);
    wheel_to_bottom(&mut app.rt);
    settle(&mut app.rt);
    let one = footprint_mib();
    let second = another(&mut app);
    let two = footprint_mib();
    close(&mut app, second);
    for _ in 0..CYCLES {
        let window = another(&mut app);
        close(&mut app, window);
    }
    let after = footprint_mib();
    eprintln!("memory (in-process, CPU-side, no GPU target): one {one:.1} MiB, two {two:.1} MiB, after {CYCLES} cycles {after:.1} MiB");
    assert!(two - one <= SECOND_WINDOW_MAX_MIB, "a second window added {:.1} MiB", two - one);
    assert!(after - two <= CYCLE_GROWTH_MAX_MIB, "{CYCLES} open/close cycles grew {:.1} MiB", after - two);
}
