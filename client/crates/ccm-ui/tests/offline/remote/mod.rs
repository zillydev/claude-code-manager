//! This Mac beside two remotes (`support::fleet`): `omarchy` answering, with a session waiting and one running, and
//! `build-box` offline with a running one last seen; one project shares its name across machines.

mod actions;
mod composer;
mod details;
mod new;
pub mod seams;
mod sidebar;

use ccm_domain::SessionState;
use ccm_ui::state::catalog::GRACE_MS;

use crate::support::{Seed, TestApp};
use crate::test_app::fleet::Remote;

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;

pub fn omarchy() -> Remote {
    Remote::new("omarchy")
        .session("beeper-clone", "Run Android AVD smoke suite", 4 * MIN)
        .live(SessionState::AwaitingInput)
        .session("claude-manager", "Verify Linux cargo test & PSS stats", 20_000)
        .live(SessionState::Running)
        .folder("claude-manager", Some("remote-m1"))
        .folder("beeper-clone", Some("main"))
        .folder("dotfiles", Some("main"))
        .folder("scratch", None)
        .folder("Switchboard", Some("deploy"))
}

pub fn build_box() -> Remote {
    Remote::new("build-box")
        .session("dotfiles", "Update systemd user linger units", HOUR)
        .session("beeper-clone", "Rebuild matrix sync container", 2 * HOUR)
        .live(SessionState::Running)
        .draft(1, "When it comes back, re-run the matrix container build")
        .offline()
}

/// The fleet on a copy whose `inbox/login` ran in `work/claude-manager`, the sidebar 320 pt wide.
pub fn fleet() -> Seed {
    Seed::new()
        .copy(|root, ids| crate::test_app::relocate(root, &ids["inbox/login"], &root.join("work").join("claude-manager")))
        .remotes(vec![omarchy(), build_box()])
        .settings(|c| c.ui.sidebar_width = 320)
}

/// `fleet` with This Mac's `inbox/dark` able to ask a question (`claude-wire/question`).
pub fn fleet_live() -> Seed {
    fleet().replay("inbox/dark", crate::support::Replay::new("claude-wire/question"))
}

/// Past the grace an unreachable remote gets before it reads as offline, every remote session listed by its name.
pub fn past_grace(app: &mut TestApp) {
    named(app);
    app.advance_clock(GRACE_MS + 1);
    app.settle();
}

/// Frames until both remotes' sessions are listed under their aliases, so no picture catches a bare row.
pub fn named(app: &mut TestApp) {
    let Some(fleet) = app.fleet.clone() else { return };
    let ids: Vec<_> = ["omarchy", "build-box"].iter().flat_map(|label| (0..2).map(|at| fleet.session(label, at))).collect();
    app.pump_until("every remote session by name", |rt| {
        let data = rt.state.session().data();
        ids.iter().all(|id| data.row(id).is_some() && data.meta.sessions.get(id.as_str()).is_some_and(|m| m.alias.is_some()))
    });
}
