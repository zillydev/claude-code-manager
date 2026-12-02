//! A runtime per test over a named fake scenario, its elements for the shared lookups, and clicks.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_ui::State;
use rune::{Env, Runtime};

#[path = "../shared/elements.rs"]
mod shared;
use shared::Element;
pub use shared::Elements;

/// The app on scenario `name`, its first frame built: `poll` has drained the session list.
pub fn runtime(name: &str) -> Runtime<State> {
    let Some(backend) = FakeBackend::scenario(name) else { panic!("no fake scenario {name:?}") };
    runtime_on(Arc::new(backend))
}

/// The app on `backend`, which the test keeps to inspect.
pub fn runtime_on(backend: Arc<FakeBackend>) -> Runtime<State> {
    let mut rt = ccm_ui::app(backend).headless_runtime(ccm_ui::tokens::WINDOW, Env::new(true, 2.0));
    // A paint a release build would have copied stale panics here, naming the subtree.
    rt.set_paint_keep_strict(true);
    rt.frame(0.0);
    rt
}

/// The runtime's laid-out elements, for the shared lookups.
pub fn elements(rt: &Runtime<State>) -> Elements {
    Elements(
        rt.elements()
            .into_iter()
            .map(|e| Element { key: e.key, path: e.path, text: e.text, top: f64::from(e.rect[1]), exiting: e.exiting })
            .collect(),
    )
}

/// A click at the centre of `key`, then a frame for its handler's commit. The frame steps past the
/// double-click interval: presses at one virtual instant count as one multi-click, and the third drops.
pub fn click(rt: &mut Runtime<State>, key: &str) {
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to click") };
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let past_double_click = rt.double_click_interval + 0.01;
    rt.frame(past_double_click);
}
