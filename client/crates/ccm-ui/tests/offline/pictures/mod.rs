//! The picture matrix: each case (`cases.rs` and the files beside it) a `TestApp` on the captured sessions at both window
//! sizes and in both appearances (a sidebar case once more with the sidebar at its narrowest; `chat::SHORT` at the
//! smallest window and the narrow one; `chat::NARROW_PANE` and `tasks::NARROW_PANE` at the smallest window in large type; `chat_menus::EVERY_SIZE`
//! at all three), brought to its state
//! through Rune's real input and the hosts `ccm-replay` plays, settled, checked for the keys it must show and for every
//! layout invariant (`invariants.rs`). Every runtime runs with `support::strict`'s `set_paint_keep_strict(true)`, the
//! in-process equal of `RUNE_PAINT_KEEP_STRICT=1`. Plain runs smoke-draw the first case offscreen on Metal;
//! `CCM_WRITE_SNAPS=1` draws every case and writes each picture as `<case>[-min-sidebar]-<dark|light>-<W>x<H>.png` under
//! `target/tmp/snaps/` (`support::snap_path`) for the visual pass; `CCM_SNAPS_ONLY=<prefix>,…` runs only the cases whose
//! names start so.

mod cards;
mod cases;
mod chat;
mod chat_cards;
mod chat_menus;
mod codex;
mod dialogs;
mod find;
mod invariants;
mod marks;
mod negative;
mod negative_transcript;
mod notices;
mod remote;
mod retitle;
mod select;
mod sidebar_states;
mod tasks;
mod transcript;
mod update;
mod usage;

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ccm_ui::State;
use rune::Runtime;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};

use ccm_ui::tokens::layout::SIDEBAR_MIN;

use crate::support::{NARROW, SCALE, Seed, TestApp, gpu_slot, snap_path};
use invariants::{Node, violations};

/// What the dark pictures of each mode's card stops show of each card, by mode and size.
type Coverage = BTreeMap<String, cards::Seen>;

/// The window's opening size and the narrow one.
const SIZES: [(f32, f32); 2] = [ccm_ui::tokens::WINDOW, NARROW];
/// `chat::SHORT`'s sizes: the smallest window, which squeezes the header and the box, and the narrow one.
const SHORT_SIZES: [(f32, f32); 2] = [ccm_ui::tokens::MIN_WINDOW, NARROW];
/// `chat::NARROW_PANE`'s one size: the smallest window, whose main pane its large type makes narrow.
const NARROW_PANE_SIZES: [(f32, f32); 1] = [ccm_ui::tokens::MIN_WINDOW];
/// `chat_menus::EVERY_SIZE`'s: the opening window, the narrow one and the smallest.
const EVERY_SIZES: [(f32, f32); 3] = [ccm_ui::tokens::WINDOW, NARROW, ccm_ui::tokens::MIN_WINDOW];
/// Every case run at `SIZES`, one line a file.
const GROUPS: &[&[Case]] = &[
    &cases::CASES,
    &transcript::CASES,
    &cards::EVERYTHING,
    &cards::DEFAULT,
    &cards::CASES,
    &find::CASES,
    &marks::CASES,
    &select::CASES,
    &chat::CASES,
    &chat_cards::CASES,
    &chat_menus::CASES,
    &tasks::CASES,
    &dialogs::CASES,
    &sidebar_states::CASES,
    &notices::CASES,
    &codex::CASES,
    &retitle::CASES,
    &remote::CASES,
    &update::CASES,
    &usage::CASES,
];
/// The cases whose picture is of what the pointer hovers. Every other case's pointer leaves the window before its
/// picture, so no hover left from its clicks and wheels shows.
const HOVERS: [&str; 7] = [
    "turn-actions",
    "turn-actions-prompt",
    "transcript-commands-hover",
    "transcript-commands-long-hover",
    "row-origin-hover",
    "usage-popover",
    "usage-states",
];
/// Layout bugs the captured sessions show, each tracked by its `proj todo`: the todo and what its failures say. Each
/// must still fail in a full run, so a fix fails here until its line goes.
const KNOWN: [(&str, &str); 0] = [];
/// At most this much virtual time settles a case.
const SETTLE_S: f64 = 1.0;
const FRAME: f64 = 1.0 / 60.0;

/// A case: what its app starts on, the input that brings it to its state, the keys its picture must show, and whether
/// what it shows is in the sidebar (so it renders at the narrowest too).
pub struct Case {
    pub name: &'static str,
    pub seed: fn() -> Seed,
    pub setup: fn(&mut TestApp, (f32, f32)),
    pub shows: &'static [&'static str],
    pub sidebar: bool,
}

/// The captured sessions with nothing seeded.
pub fn plain() -> Seed {
    Seed::new()
}

fn render(case: &Case, size: (f32, f32), dark: bool, min_sidebar: bool, draw: Option<&Gpu>, seen: &Mutex<Coverage>) -> Vec<String> {
    let variant = if min_sidebar { "-min-sidebar" } else { "" };
    let name = format!("{}{variant}-{}-{}x{}", case.name, if dark { "dark" } else { "light" }, size.0, size.1);
    let what = name.clone();
    let mut app = staged(case, size, dark, min_sidebar);
    let rt = &mut app.rt;
    if let Some(mode) = cards::coverage(case).filter(|_| dark) {
        let mut seen = seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cards::gather(rt, seen.entry(format!("{mode} at {size:?}")).or_default());
    }
    let nodes: Vec<Node> = rt.elements().into_iter().map(Node::from_info).collect();
    let ids: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    let mut failures: Vec<String> = violations(&nodes, size, &ids).into_iter().map(|v| format!("{what}: {v}")).collect();
    for key in case.shows {
        if !nodes.iter().any(|n| n.live && n.key.as_deref() == Some(key)) {
            failures.push(format!("{what}: shows no {key:?}"));
        }
    }
    if !HOVERS.contains(&case.name) {
        let drawn = |n: &&Node| n.live && n.visible[2] > 0.0 && n.visible[3] > 0.0;
        let left = nodes.iter().filter(drawn).filter(|n| n.key.as_deref() == Some("actions"));
        failures.extend(left.map(|n| format!("{what}: a turn's hover actions show at {:?}, left by the pointer", n.rect)));
    }
    if let Some(gpu) = draw {
        picture(rt, gpu, size, &name);
    }
    failures
}

/// `case` brought to its state at `size` in its appearance, settled.
fn staged(case: &Case, size: (f32, f32), dark: bool, min_sidebar: bool) -> TestApp {
    let mut seed = (case.seed)().size(size);
    if !dark {
        seed = seed.light();
    }
    if min_sidebar {
        seed = seed.settings(|c| c.ui.sidebar_width = SIDEBAR_MIN);
    }
    let mut app = seed.start();
    (case.setup)(&mut app, size);
    if !HOVERS.contains(&case.name) {
        app.rt.pointer_leave();
    }
    rest(&mut app.rt);
    app
}

/// Frames until two in a row move nothing (the second lands what a layout handler changed in the first), or `SETTLE_S`
/// of them.
fn rest(rt: &mut Runtime<State>) {
    let (mut t, mut quiet) = (0.0, 0);
    while t < SETTLE_S && quiet < 2 {
        quiet = if rt.frame(FRAME) { 0 } else { quiet + 1 };
        t += FRAME;
    }
}

/// Draws the runtime offscreen with its own renderer (a glyph atlas uploads only what changed since its last
/// render), writing the PNG only under `CCM_WRITE_SNAPS=1`.
fn picture(rt: &mut Runtime<State>, gpu: &Gpu, (w, h): (f32, f32), name: &str) {
    let _slot = gpu_slot::take();
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let (pw, ph) = ((w * SCALE) as u32, (h * SCALE) as u32);
    let target = Offscreen::new(&gpu.device, pw, ph);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    let Some(path) = snap_path(name) else { return };
    let rgba = target.read(&gpu.device);
    write_png(&path, pw, ph, &rgba).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
}

/// The device every worker draws with, made on a slot. Each `picture` takes its own: one held across the workers would
/// leave a waiter blocked on this process's own slot once every slot is busy.
fn device() -> Gpu {
    let _slot = gpu_slot::take();
    Gpu::test_headless().unwrap_or_else(|| panic!("the pictures need a GPU adapter"))
}

#[test]
fn every_case_renders_in_both_appearances_and_sizes_and_keeps_its_layout() {
    let gpu = device();
    let variants = |case: &'static Case| if case.sidebar { vec![false, true] } else { vec![false] };
    let each = |sizes: &'static [(f32, f32)]| {
        move |case: &'static Case| {
            variants(case)
                .into_iter()
                .flat_map(move |min| sizes.iter().flat_map(move |&size| [true, false].map(|dark| (case, size, dark, min))))
        }
    };
    // A visual pass over a few cases: `CCM_SNAPS_ONLY=chat-,find-` keeps the cases so named, and the card coverage,
    // which needs every stop, goes unchecked.
    let only = std::env::var("CCM_SNAPS_ONLY").ok();
    let runs: Vec<(&Case, (f32, f32), bool, bool)> = GROUPS
        .iter()
        .flat_map(|group| group.iter())
        .flat_map(each(&SIZES))
        .chain(chat::SHORT.iter().flat_map(each(&SHORT_SIZES)))
        .chain(chat::NARROW_PANE.iter().chain(&tasks::NARROW_PANE).flat_map(each(&NARROW_PANE_SIZES)))
        .chain(chat_menus::EVERY_SIZE.iter().flat_map(each(&EVERY_SIZES)))
        .filter(|(case, ..)| only.as_ref().is_none_or(|names| names.split(',').any(|n| case.name.starts_with(n))))
        .collect();
    if let Some(names) = &only {
        // A typo or stale prefix would otherwise pass having rendered nothing.
        assert!(!runs.is_empty(), "CCM_SNAPS_ONLY={names} names no case");
        let mut kept: Vec<&str> = runs.iter().map(|(case, ..)| case.name).collect();
        kept.dedup();
        eprintln!("CCM_SNAPS_ONLY={names}: {} renders of {}", runs.len(), kept.join(", "));
    }
    let write_snaps = std::env::var("CCM_WRITE_SNAPS").as_deref() == Ok("1");
    let next = AtomicUsize::new(0);
    let seen = Mutex::new(Coverage::new());
    // Half the cores (at most 8): uses lower-power cores under `taskpolicy -c utility` without oversubscribing sibling suites.
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(1, 8);
    let cases: std::collections::BTreeSet<&str> = runs.iter().map(|(case, ..)| case.name).collect();
    eprintln!("{} cases, {} renders on {workers} workers", cases.len(), runs.len());
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut failures = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some((case, size, dark, min)) = runs.get(i) else { break };
                        let draw = (write_snaps || i == 0).then_some(&gpu);
                        failures.extend(render(case, *size, *dark, *min, draw, &seen));
                    }
                    failures
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    let known = |f: &String| KNOWN.iter().any(|(_, says)| f.contains(says));
    let (tracked, failures): (Vec<String>, Vec<String>) = failures.into_iter().partition(known);
    assert!(failures.is_empty(), "{} layout failures:\n{}", failures.len(), failures.join("\n"));
    if only.is_none() {
        let fixed: Vec<&str> = KNOWN.iter().filter(|(_, says)| !tracked.iter().any(|f| f.contains(says))).map(|(todo, _)| *todo).collect();
        assert!(fixed.is_empty(), "known layout bugs no picture shows any more, so take them out of KNOWN: {fixed:?}");
    }
    let seen = seen.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    if only.is_some() {
        return;
    }
    assert_eq!(seen.len(), 2 * SIZES.len(), "each mode's stops at each size: {:?}", seen.keys().collect::<Vec<_>>());
    let unseen: Vec<String> = seen.iter().flat_map(|(what, cards)| cards::unseen(what, cards)).collect();
    assert!(unseen.is_empty(), "{} cards no picture shows whole:\n{}", unseen.len(), unseen.join("\n"));
}
