//! Branch banners over `rewound-branch` (a session whose file holds an exchange it rewound away from): a jump to a
//! message on that branch says so and offers it; `Show this branch` reopens the session there (a fresh view naming the
//! branch), frozen under its banner with no lane, landing on the message; `Back to current branch` reopens it at the
//! tip, lane and all. A branch view of a session whose tip runs a turn offers no box, draws no live tail, and its
//! Escape and ⌘. leave that turn running.

use ccm_domain::backend::meta::SessionMeta;
use ccm_ui::WindowShell;
use rune::Runtime;

use super::{open, opened};
use crate::support::{BEFORE_RESULT, INTERRUPT, Replay, Seed, TestApp, click, cmd, elements, escape, prompt, settle};

const SESSION: &str = "rewound-branch";

/// `rewound-branch` with its first prompt (on both branches) bookmarked, so the tip draws a lane; and the rewound
/// branch's prompt, a message off the current branch.
fn rewound() -> (TestApp, String) {
    (opened(bookmarked(), SESSION), prompt(SESSION, 1))
}

fn bookmarked() -> Seed {
    Seed::new().meta(|m, ids| {
        m.sessions.insert(ids[SESSION].clone(), SessionMeta { bookmarks: vec![prompt(SESSION, 0)], ..SessionMeta::default() });
    })
}

/// The view draws the session's live turn: rows of its own, or blocks continuing the last settled row.
fn draws_live(rt: &Runtime<WindowShell>) -> bool {
    let tv = rt.state.session().transcript_view();
    !tv.live_rows().is_empty() || tv.rows().iter().any(|r| tv.extension(&r.key).is_some())
}

/// `rewound-branch` with a turn running at its tip, held before its result, shown with that
/// reply drawn live and then on its rewound branch.
fn running_on_branch() -> TestApp {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT);
    let mut app = bookmarked().replay(SESSION, play).start();
    app.send(SESSION, "Fix it without a retry.");
    app.hold("end");
    open(&mut app, SESSION);
    app.pump_until("the live reply at the tip", |rt| rt.find("dock").is_some() && draws_live(rt));
    let id = app.sid(SESSION);
    app.rt.state.session_mut().open_at(&id, prompt(SESSION, 1));
    settle(&mut app.rt);
    click(&mut app.rt, "miss-branch");
    on_branch(&mut app, true);
    app
}

/// Frames until the view shows the session on the branch it names (`None`: the tip), with its turns.
fn on_branch(app: &mut TestApp, branch: bool) {
    app.pump_until("the reopened view", |rt| {
        let tv = rt.state.session().transcript_view();
        tv.branch().is_some() == branch && !tv.turns().is_empty()
    });
    settle(&mut app.rt);
}

/// The message the view flashed after landing.
fn landed(app: &TestApp) -> Option<String> {
    let tv = app.rt.state.session().transcript_view();
    tv.rows().iter().find(|r| Some(r.key.as_str()) == tv.flashing()).map(|r| tv.turns()[r.turn].uuid.clone())
}

#[test]
fn an_off_path_jump_shows_its_branch_frozen_and_back_to_current_reopens_the_tip() {
    let (mut app, off) = rewound();
    let id = app.sid(SESSION);
    assert!(elements(&app.rt).has("mark-lane"), "the tip draws its bookmark's tick");
    app.rt.state.session_mut().open_at(&id, off.clone());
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
    app.rt.state.session_mut().open_at(&id, off);
    settle(&mut app.rt);
    click(&mut app.rt, "miss-dismiss");
    assert!(!elements(&app.rt).has("miss-banner"));
}

#[test]
fn a_jump_from_a_branch_view_to_a_message_on_the_current_branch_lands_there_at_the_tip() {
    let (mut app, off) = rewound();
    let id = app.sid(SESSION);
    let Some(tip) = app.rt.state.session().transcript_view().turns().last().map(|t| t.uuid.clone()) else { panic!("no turns") };
    app.rt.state.session_mut().open_at(&id, off);
    settle(&mut app.rt);
    click(&mut app.rt, "miss-branch");
    on_branch(&mut app, true);

    app.rt.state.session_mut().open_at(&id, tip.clone());
    on_branch(&mut app, false);
    let tv = app.rt.state.session().transcript_view();
    assert_eq!(tv.miss(), None, "the message is on the current branch: no banner");
    assert_eq!(landed(&app), Some(tip), "it lands on the message");
    assert!(!elements(&app.rt).has("miss-banner") && !elements(&app.rt).has("branch-banner"));
}

#[test]
fn a_branch_view_of_a_running_session_offers_no_box_and_draws_no_live_tail() {
    let mut app = running_on_branch();
    assert!(!elements(&app.rt).has("dock"), "nothing sent from a branch could show on it");
    assert!(!draws_live(&app.rt) && !app.rt.state.session().transcript_view().running(), "the tip's turn is not this branch's");
    app.rt.state.session_mut().chat.draft.replace_text("Sent from the branch.".to_owned());
    assert_eq!(app.rt.state.session_mut().submit(false), None, "Enter sends nothing to the tip");

    click(&mut app.rt, "branch-back");
    on_branch(&mut app, false);
    app.pump_until("the live reply back at the tip", |rt| rt.find("dock").is_some());
    assert!(draws_live(&app.rt), "back at the tip, the live turn draws again");
}

#[test]
fn escape_and_the_stop_chord_on_a_branch_view_leave_the_tips_turn_running() {
    let mut app = running_on_branch();
    escape(&mut app.rt);
    cmd(&mut app.rt, '.');
    settle(&mut app.rt);
    app.barrier(SESSION);
    assert_eq!(app.wire(SESSION).matches(INTERRUPT).count(), 0, "the turn runs on: {}", app.wire(SESSION));
}
