//! Branch banners over `rewound-branch` (a session whose file holds an exchange it rewound away from): a jump to a
//! message on that branch says so and offers it; `Show this branch` reopens the session there (a fresh view naming the
//! branch), frozen under its banner with no lane, landing on the message; `Back to current branch` reopens it at the
//! tip, lane and all.

use ccm_domain::backend::meta::SessionMeta;

use super::opened;
use crate::support::{Seed, TestApp, click, elements, prompt, settle};

const SESSION: &str = "rewound-branch";

/// `rewound-branch` with its first prompt (on both branches) bookmarked, so the tip draws a lane; and the rewound
/// branch's prompt, a message off the current branch.
fn rewound() -> (TestApp, String) {
    let seed = Seed::new().meta(|m, ids| {
        m.sessions.insert(ids[SESSION].clone(), SessionMeta { bookmarks: vec![prompt(SESSION, 0)], ..SessionMeta::default() });
    });
    (opened(seed, SESSION), prompt(SESSION, 1))
}

/// Frames until the view shows the session on the branch it names (`None`: the tip), with its turns.
fn on_branch(app: &mut TestApp, branch: bool) {
    app.pump_until("the reopened view", |rt| {
        let tv = rt.state.transcript_view();
        tv.branch().is_some() == branch && !tv.turns().is_empty()
    });
    settle(&mut app.rt);
}

/// The message the view flashed after landing.
fn landed(app: &TestApp) -> Option<String> {
    let tv = app.rt.state.transcript_view();
    tv.rows().iter().find(|r| Some(r.key.as_str()) == tv.flashing()).map(|r| tv.turns()[r.turn].uuid.clone())
}

#[test]
fn an_off_path_jump_shows_its_branch_frozen_and_back_to_current_reopens_the_tip() {
    let (mut app, off) = rewound();
    let id = app.sid(SESSION);
    assert!(elements(&app.rt).has("mark-lane"), "the tip draws its bookmark's tick");
    app.rt.state.open_at(&id, off.clone());
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    assert_eq!(tree.text_in("miss-banner", "text"), Some("That message is on a branch this session rewound away from."));
    assert!(tree.has("miss-branch") && !tree.has("branch-banner"));

    click(&mut app.rt, "miss-branch");
    on_branch(&mut app, true);
    let tree = elements(&app.rt);
    assert_eq!(
        tree.text_in("branch-banner", "text"),
        Some("Showing a branch this session rewound away from. It ends here, and new turns go to the current branch.")
    );
    assert!(!tree.has("miss-banner") && !tree.has("mark-lane"), "no miss and no lane on a branch view");
    assert_eq!(landed(&app), Some(off), "it lands on the message and flashes it");

    click(&mut app.rt, "branch-back");
    on_branch(&mut app, false);
    let tree = elements(&app.rt);
    assert!(!tree.has("branch-banner") && tree.has("mark-lane"), "back at the file's tip");
}

#[test]
fn a_missed_jumps_banner_dismisses() {
    let (mut app, off) = rewound();
    let id = app.sid(SESSION);
    app.rt.state.open_at(&id, off);
    settle(&mut app.rt);
    click(&mut app.rt, "miss-dismiss");
    assert!(!elements(&app.rt).has("miss-banner"));
}

#[test]
fn a_jump_from_a_branch_view_to_a_message_on_the_current_branch_lands_there_at_the_tip() {
    let (mut app, off) = rewound();
    let id = app.sid(SESSION);
    let Some(tip) = app.rt.state.transcript_view().turns().last().map(|t| t.uuid.clone()) else { panic!("no turns") };
    app.rt.state.open_at(&id, off);
    settle(&mut app.rt);
    click(&mut app.rt, "miss-branch");
    on_branch(&mut app, true);

    app.rt.state.open_at(&id, tip.clone());
    on_branch(&mut app, false);
    let tv = app.rt.state.transcript_view();
    assert_eq!(tv.miss(), None, "the message is on the current branch: no banner");
    assert_eq!(landed(&app), Some(tip), "it lands on the message");
    assert!(!elements(&app.rt).has("miss-banner") && !elements(&app.rt).has("branch-banner"));
}
