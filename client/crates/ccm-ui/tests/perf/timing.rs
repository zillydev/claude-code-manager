//! Frame timing: `Instant` around one `rt.frame`, percentiles over the sorted times, and the best of up to three runs.

use std::fmt::Display;
use std::time::Instant;

use ccm_ui::WindowShell;
use rune::Runtime;

pub const FRAME_120: f64 = 1.0 / 120.0;
pub const ATTEMPTS: usize = 3;

/// One run's frame times in ms, sorted, and what else it measured for its gates and its printed line.
pub struct Report<T> {
    pub times: Vec<f64>,
    pub detail: T,
}

impl<T> Report<T> {
    pub fn new(mut times: Vec<f64>, detail: T) -> Report<T> {
        times.sort_by(f64::total_cmp);
        Report { times, detail }
    }

    pub fn at(&self, q: usize) -> f64 {
        pct(&self.times, q)
    }
}

/// How long one frame of `dt` virtual seconds takes, in ms.
pub fn timed_frame(rt: &mut Runtime<WindowShell>, dt: f64) -> f64 {
    let start = Instant::now();
    rt.frame(dt);
    start.elapsed().as_secs_f64() * 1e3
}

/// The `q`th percentile of `sorted`.
pub fn pct(sorted: &[f64], q: usize) -> f64 {
    sorted.get((sorted.len() * q / 100).min(sorted.len().saturating_sub(1))).copied().unwrap_or(f64::NAN)
}

/// Up to `ATTEMPTS` runs of `measure`, stopping at the first whose p90 is under `gate_ms`, each printed; the best by
/// p90. Load on the machine moves p90, so one slow run is not a failure on its own.
pub fn best_of<T: Display>(name: &str, gate_ms: f64, mut measure: impl FnMut() -> Report<T>) -> Report<T> {
    let profile = if cfg!(debug_assertions) { "dev (Rune and its text stack at opt-level 2)" } else { "release" };
    let mut best: Option<Report<T>> = None;
    for attempt in 1..=ATTEMPTS {
        let run = measure();
        let p90 = run.at(90);
        eprintln!(
            "perf {name} run {attempt} [{profile}]: p50 {:.2} p90 {p90:.2} p99 {:.2} max {:.2} ms over {} frames; {}",
            run.at(50),
            run.at(99),
            run.at(100),
            run.times.len(),
            run.detail,
        );
        if best.as_ref().is_none_or(|b| p90 < b.at(90)) {
            best = Some(run);
        }
        if p90 < gate_ms {
            break;
        }
    }
    best.unwrap_or_else(|| panic!("{name}: no run"))
}
