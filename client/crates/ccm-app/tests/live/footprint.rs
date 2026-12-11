//! The binary's `phys_footprint` on the generated 2,000-turn session (`make perf-client`): idle on it, after wheeling to
//! its top and back, and after ten switches between it and the lineage family's sessions, each read while the run goes
//! on.

use crate::support::live::{Action, Backend, FIRST, LAST, LiveJob, SESSION, last_row, reply_row, spawn_live};
use crate::support::{Seed, Store, TALL, read_back};

const MIB: u64 = 1024 * 1024;

#[test]
#[ignore = "perf: make perf-client"]
fn a_long_session_walk_keeps_its_phys_footprint_bounded() {
    let actions = [("idle", Action::Footprint), ("scrolled", Action::Footprint), ("switched", Action::Footprint)];
    // The script's last switch shows `lineage-family/fork-a`.
    let [(long, opened), (_, last_shown)] = read_back("footprint-store", Store::Long, ["long", "lineage-family/fork-a"]);
    // `top` waits on the long session's first reply, `switched` on that fork's last row, so each footprint is read
    // once its transcript is in.
    let tokens = [(SESSION, long), (FIRST, reply_row(&opened)), (LAST, last_row(&last_shown))];
    let job = LiveJob {
        name: "footprint-long-session",
        script: "footprint-walk.json",
        at: "end",
        backend: Backend::Fixtures(Seed::LONG),
        size: Some(TALL),
        tokens: &tokens,
        actions: &actions,
        config: &[],
        unwaited: &[],
    };
    let run = spawn_live(&job);
    run.reached(&["start", "idle", "top", "scrolled", "switched", "end"]);
    let at = |mark: &str| run.footprints.iter().find(|(m, _)| m == mark).map_or(0, |(_, bytes)| *bytes);
    let mib = |mark: &str| at(mark) as f64 / MIB as f64;
    println!("footprint: idle {:.1} MiB, scrolled {:.1} MiB, switched {:.1} MiB", mib("idle"), mib("scrolled"), mib("switched"));
    assert_eq!(run.footprints.len(), 3, "a footprint at every mark: {:?} (marks {:?})", run.footprints, run.marks);
    // Rows a scroll built and a switched-away transcript must be let go of; the bound leaves the allocator its slack.
    let bound = 2 * at("idle") + 64 * MIB;
    assert!(at("scrolled") <= bound, "scrolled {} B against idle {} B", at("scrolled"), at("idle"));
    assert!(at("switched") <= bound, "switched {} B against idle {} B", at("switched"), at("idle"));
}
