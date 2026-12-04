//! The binary's `phys_footprint` on `long-session` (`make perf-client`): idle on the 2,000-turn session, after wheeling
//! to its top and back, and after ten switches between it and its forks, each read while the run goes on.

use ccm_core::fake::scenario_data;
use ccm_domain::SessionId;

use crate::support::live::{Action, Backend, LAST, LiveJob, last_row, spawn_live};

const MIB: u64 = 1024 * 1024;
/// The fork the walk's last switch shows.
const LAST_SHOWN: &str = "00000a03-5e55-4000-8000-000000000a03";

#[test]
#[ignore = "perf: make perf-client"]
fn a_long_session_walk_keeps_its_phys_footprint_bounded() {
    let actions = [("idle", Action::Footprint), ("scrolled", Action::Footprint), ("switched", Action::Footprint)];
    let data = scenario_data("long-session").unwrap_or_else(|| panic!("no long-session scenario"));
    let id = SessionId::new(LAST_SHOWN).unwrap_or_else(|e| panic!("{e:?}"));
    let transcript = data.transcripts.get(&id).unwrap_or_else(|| panic!("long-session has no {LAST_SHOWN}"));
    // `switched` waits on that fork's last row, so the footprint is read once the last switch's transcript is in.
    let tokens = [(LAST, last_row(transcript))];
    let job = LiveJob {
        name: "footprint-long-session",
        script: "footprint-walk.json",
        at: "end",
        backend: Backend::Fake("long-session"),
        size: None,
        tokens: &tokens,
        actions: &actions,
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
