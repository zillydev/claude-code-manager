//! The picture matrix: each case (`cases.rs`) built in its own runtime at both window sizes and in both appearances (a sidebar case once
//! more with the sidebar at its narrowest; `chat::SHORT` only at the smallest window), its finished replies landed while it runs so they
//! read as unread, brought to its state through Rune's real input, settled, checked for the keys it must show and for every layout
//! invariant (`invariants.rs`), then drawn offscreen on one shared GPU device. With `CCM_PICTURES=<dir>` each picture is also written there
//! as `<case>[-min-sidebar]-<dark|light>-<W>x<H>.png` for the visual pass; the dev-profile PNG encoder costs about a second a picture, so a
//! plain run skips it. `CCM_PICTURES_ONLY=<prefix>,…` runs only the cases whose names start so.

mod cards;
mod cases;
mod chat;
mod chat_cards;
mod chat_menus;
mod find;
mod invariants;
mod marks;
mod negative;
mod negative_transcript;
mod select;
mod transcript;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ccm_core::FakeBackend;
use ccm_core::fake::ScenarioData;
use ccm_ui::State;
use rune::Runtime;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};

use ccm_ui::tokens::layout::SIDEBAR_MIN;

use crate::support::{NARROW, SCALE, data, fresh_replies, runtime_with};
use invariants::{Node, violations};

/// What the dark pictures of each mode's card stops show of each card, by mode and size.
type Coverage = BTreeMap<String, cards::Seen>;

/// The window's opening size and the narrow one.
const SIZES: [(f32, f32); 2] = [ccm_ui::tokens::WINDOW, NARROW];
/// The cases whose picture is of what the pointer hovers. Every other case's pointer leaves the window before its
/// picture, so no hover left from its clicks and wheels shows.
const HOVERS: [&str; 1] = ["turn-actions"];
/// At most this much virtual time settles a case: entrances take 300 ms, and a running dot pulses for ever.
const SETTLE_S: f64 = 1.0;
const FRAME: f64 = 1.0 / 60.0;

/// A case: its scenario, a change to the scenario's data before it starts, the input that brings it to its state,
/// the keys its picture must show, and whether what it shows is in the sidebar (so it renders at the narrowest too).
pub struct Case {
    pub name: &'static str,
    pub scenario: &'static str,
    pub data: fn(&mut ScenarioData),
    pub setup: fn(&mut Runtime<State>, (f32, f32)),
    pub shows: &'static [&'static str],
    pub sidebar: bool,
}

fn render(case: &Case, size: (f32, f32), dark: bool, min_sidebar: bool, gpu: &Gpu, seen: &Mutex<Coverage>) -> Vec<String> {
    let variant = if min_sidebar { "-min-sidebar" } else { "" };
    let name = format!("{}{variant}-{}-{}x{}", case.name, if dark { "dark" } else { "light" }, size.0, size.1);
    let what = name.clone();
    let mut rt = staged(case, size, dark, min_sidebar);
    if let Some(mode) = cards::coverage(case).filter(|_| dark) {
        let mut seen = seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cards::gather(&rt, seen.entry(format!("{mode} at {size:?}")).or_default());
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
    picture(&mut rt, gpu, size, &name);
    failures
}

/// `case` brought to its state at `size` in its appearance, settled.
fn staged(case: &Case, size: (f32, f32), dark: bool, min_sidebar: bool) -> Runtime<State> {
    let mut d = data(case.scenario);
    (case.data)(&mut d);
    d.settings.theme = if dark { "github-dark" } else { "light" }.to_owned();
    if min_sidebar {
        d.settings.ui.sidebar_width = SIDEBAR_MIN;
    }
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_with(Arc::clone(&backend), size, dark);
    fresh_replies(&mut rt, &backend);
    (case.setup)(&mut rt, size);
    if !HOVERS.contains(&case.name) {
        rt.pointer_leave();
    }
    rest(&mut rt);
    rt
}

/// Frames until nothing moves, or `SETTLE_S` of them while a running dot keeps pulsing.
fn rest(rt: &mut Runtime<State>) {
    let mut t = 0.0;
    while t < SETTLE_S && rt.frame(FRAME) {
        t += FRAME;
    }
}

/// Draws the runtime offscreen with its own renderer (a glyph atlas uploads only what changed since its last
/// render), writing the PNG only on request.
fn picture(rt: &mut Runtime<State>, gpu: &Gpu, (w, h): (f32, f32), name: &str) {
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let (pw, ph) = ((w * SCALE) as u32, (h * SCALE) as u32);
    let target = Offscreen::new(&gpu.device, pw, ph);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    let Some(dir) = std::env::var_os("CCM_PICTURES").map(PathBuf::from) else { return };
    let rgba = target.read(&gpu.device);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let path = dir.join(format!("{name}.png"));
    write_png(&path, pw, ph, &rgba).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
}

#[test]
fn every_case_renders_in_both_appearances_and_sizes_and_keeps_its_layout() {
    let gpu = Gpu::test_headless().unwrap_or_else(|| panic!("the pictures need a GPU adapter"));
    let variants = |case: &'static Case| if case.sidebar { vec![false, true] } else { vec![false] };
    // A visual pass over a few cases: `CCM_PICTURES_ONLY=chat-,find-` keeps the cases so named, and the card coverage,
    // which needs every stop, goes unchecked.
    let only = std::env::var("CCM_PICTURES_ONLY").ok();
    let runs: Vec<(&Case, (f32, f32), bool, bool)> = cases::CASES
        .iter()
        .chain(transcript::CASES.iter())
        .chain(cards::EVERYTHING.iter())
        .chain(cards::DEFAULT.iter())
        .chain(cards::CASES.iter())
        .chain(find::CASES.iter())
        .chain(marks::CASES.iter())
        .chain(select::CASES.iter())
        .chain(chat::CASES.iter())
        .chain(chat_cards::CASES.iter())
        .chain(chat_menus::CASES.iter())
        .flat_map(|case| {
            variants(case)
                .into_iter()
                .flat_map(move |min| SIZES.into_iter().flat_map(move |size| [true, false].map(|dark| (case, size, dark, min))))
        })
        .chain(chat::SHORT.iter().flat_map(|case| [true, false].map(|dark| (case, ccm_ui::tokens::MIN_WINDOW, dark, false))))
        .filter(|(case, ..)| only.as_ref().is_none_or(|names| names.split(',').any(|n| case.name.starts_with(n))))
        .collect();
    if let Some(names) = &only {
        // A typo or stale prefix would otherwise pass having rendered nothing.
        assert!(!runs.is_empty(), "CCM_PICTURES_ONLY={names} names no case");
        let mut kept: Vec<&str> = runs.iter().map(|(case, ..)| case.name).collect();
        kept.dedup();
        eprintln!("CCM_PICTURES_ONLY={names}: {} renders of {}", runs.len(), kept.join(", "));
    }
    let next = AtomicUsize::new(0);
    let seen = Mutex::new(Coverage::new());
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut failures = Vec::new();
                    while let Some((case, size, dark, min)) = runs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        failures.extend(render(case, *size, *dark, *min, &gpu, &seen));
                    }
                    failures
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    assert!(failures.is_empty(), "{} layout failures:\n{}", failures.len(), failures.join("\n"));
    let seen = seen.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    if only.is_some() {
        return;
    }
    assert_eq!(seen.len(), 2 * SIZES.len(), "each mode's stops at each size: {:?}", seen.keys().collect::<Vec<_>>());
    let unseen: Vec<String> = seen.iter().flat_map(|(what, cards)| cards::unseen(what, cards)).collect();
    assert!(unseen.is_empty(), "{} cards no picture shows whole:\n{}", unseen.len(), unseen.join("\n"));
}
