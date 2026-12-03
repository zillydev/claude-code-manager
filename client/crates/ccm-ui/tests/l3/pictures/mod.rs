//! The picture matrix: each case (`cases.rs`) built in its own runtime at both window sizes and in both appearances
//! (a sidebar case once more with the sidebar at its narrowest), its finished replies landed while it runs so they
//! read as unread, brought to its state through Rune's real input, settled, checked for the keys it must show and for
//! every layout invariant (`invariants.rs`), then drawn offscreen on one shared GPU device. With `CCM_PICTURES=<dir>`
//! each picture is also written there as `<case>[-min-sidebar]-<dark|light>-<W>x<H>.png` for the visual pass; the
//! dev-profile PNG encoder costs about a second a picture, so a plain run skips it.

mod cases;
mod invariants;
mod negative;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ccm_core::FakeBackend;
use ccm_core::fake::ScenarioData;
use ccm_ui::State;
use rune::Runtime;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};

use ccm_ui::tokens::layout::SIDEBAR_MIN;

use crate::support::{NARROW, SCALE, data, fresh_replies, runtime_with};
use invariants::{Node, violations};

/// The window's opening size and the narrow one.
const SIZES: [(f32, f32); 2] = [ccm_ui::tokens::WINDOW, NARROW];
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

fn render(case: &Case, size: (f32, f32), dark: bool, min_sidebar: bool, gpu: &Gpu) -> Vec<String> {
    let variant = if min_sidebar { "-min-sidebar" } else { "" };
    let name = format!("{}{variant}-{}-{}x{}", case.name, if dark { "dark" } else { "light" }, size.0, size.1);
    let what = name.clone();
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
    rest(&mut rt);
    let nodes: Vec<Node> = rt.elements().into_iter().map(Node::from_info).collect();
    let ids: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    let mut failures: Vec<String> = violations(&nodes, size, &ids).into_iter().map(|v| format!("{what}: {v}")).collect();
    for key in case.shows {
        if !nodes.iter().any(|n| n.live && n.key.as_deref() == Some(key)) {
            failures.push(format!("{what}: shows no {key:?}"));
        }
    }
    picture(&mut rt, gpu, size, &name);
    failures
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
    let runs: Vec<(&Case, (f32, f32), bool, bool)> = cases::CASES
        .iter()
        .flat_map(|case| {
            variants(case)
                .into_iter()
                .flat_map(move |min| SIZES.into_iter().flat_map(move |size| [true, false].map(|dark| (case, size, dark, min))))
        })
        .collect();
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut failures = Vec::new();
                    while let Some((case, size, dark, min)) = runs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        failures.extend(render(case, *size, *dark, *min, &gpu));
                    }
                    failures
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    assert!(failures.is_empty(), "{} layout failures:\n{}", failures.len(), failures.join("\n"));
}
