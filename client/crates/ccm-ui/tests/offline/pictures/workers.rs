//! Spawned workers' picture cases: the Workers popover over 86 of them while one of its workers is open and another waits
//! for the user, the same popover once all have finished, an open worker with no popover, the sidebar's rows
//! (waiting, active, resting and a kept worker, with a deleted parent's workers hidden), the Open tab's folded card and the delete
//! confirm that takes a family.

use ccm_domain::SessionState;

use super::Case;
use crate::support::{Seed, TestApp, click, click_with, cmd, reveal, settle};
use crate::transcript::open;
use crate::workers::family::{GONE, MIN, ROOT, Worker, eighty_six, family, small, worker};
use crate::workers::{asking, prompt, running};

pub const CASES: [Case; 6] = [
    Case {
        name: "workers-popover",
        seed: at_work,
        setup: popover,
        shows: &["workers-popover", "viewing-line", "workers-waiting", "workers-delete"],
        sidebar: false,
    },
    Case { name: "workers-finished", seed: finished, setup: all_finished, shows: &["workers-popover"], sidebar: false },
    Case { name: "workers-open", seed: at_work, setup: worker_open, shows: &["viewing-line", "header-workers"], sidebar: false },
    Case { name: "workers-rows", seed: rows, setup: rows_shown, shows: &["workers-count", "spawned-by"], sidebar: true },
    Case { name: "workers-hosts", seed: at_work, setup: hosts, shows: &["host-workers"], sidebar: true },
    Case { name: "workers-delete", seed: finished, setup: delete, shows: &["delete-dialog", "delete-more"], sidebar: false },
];

/// Waits for the user, under a name too long for its row.
const WAITS: &str = "Review auth patch for the session refresh race, its retries and the sign-in tests";

/// 86 workers on models of their own, the owner titled.
fn at_work() -> Seed {
    let mut workers = eighty_six();
    for (at, w) in workers.iter_mut().enumerate() {
        w.model = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"][at % 3];
    }
    workers.retain(|w| w.name != "Phase 4 step 13");
    workers.push(worker(WAITS, ROOT, 4 * MIN));
    let seed = titled(family(workers));
    let seed = running(running(running(seed, "Build phase", "a"), "Sidebar rows", "b"), "Header button", "c");
    asking(seed, WAITS)
}

fn titled(seed: Seed) -> Seed {
    seed.meta(|meta, ids| {
        meta.sessions.entry(ids[ROOT].clone()).or_default().alias = Some("Implement amphetamine in blood-lang".into());
    })
}

fn finished() -> Seed {
    titled(family(eighty_six()))
}

fn live(app: &mut TestApp) {
    for name in ["Build phase", "Sidebar rows", "Header button"] {
        prompt(app, name, SessionState::Running);
    }
    prompt(app, WAITS, SessionState::AwaitingInput);
    app.advance_clock(3 * MIN);
}

fn worker_open(app: &mut TestApp, _: (f32, f32)) {
    live(app);
    let id = app.sid("Sidebar rows");
    app.rt.update(|s, _| s.session_mut().select(&id));
    app.until_shown(&id);
    settle(&mut app.rt);
}

fn popover(app: &mut TestApp, size: (f32, f32)) {
    worker_open(app, size);
    cmd(&mut app.rt, 'j');
    settle(&mut app.rt);
}

fn all_finished(app: &mut TestApp, _: (f32, f32)) {
    open(app, ROOT);
    cmd(&mut app.rt, 'j');
    settle(&mut app.rt);
}

/// Four families and a kept worker: one waits, one works, one rests and one lost its parent.
fn rows() -> Seed {
    let mut workers = small();
    let under = |parent: &'static str| {
        (1..=4).map(move |n| Worker { model: "claude-sonnet-5-5", ..worker(&format!("{parent} {n}"), parent, n * MIN) })
    };
    workers.extend(under("inbox/dark"));
    workers.extend(under("inbox/store"));
    workers.extend(under(GONE));
    workers.push(worker("Kept in sight", ROOT, 3 * MIN));
    let seed = family(workers).meta(|meta, ids| meta.sessions.get_mut(&ids["Kept in sight"]).unwrap().promoted = true);
    running(asking(titled(seed), "Rows"), "inbox/dark 2", "a")
}

fn rows_shown(app: &mut TestApp, _: (f32, f32)) {
    prompt(app, "Rows", SessionState::AwaitingInput);
    prompt(app, "inbox/dark 2", SessionState::Running);
}

fn hosts(app: &mut TestApp, _: (f32, f32)) {
    live(app);
    cmd(&mut app.rt, '4');
    settle(&mut app.rt);
}

fn delete(app: &mut TestApp, _: (f32, f32)) {
    let row = app.row(ROOT);
    reveal(&mut app.rt, &row);
    click_with(&mut app.rt, &row, crate::support::CMD);
    click(&mut app.rt, "bulk-delete");
    settle(&mut app.rt);
}
