//! Branch banners over `rewound-branch` (a session whose file holds a branch it rewound away from): a jump to a
//! message on that branch says so and offers it; `Show this branch` reopens the session there (a fresh view naming the
//! branch), frozen under its banner with no lane, landing on the message; `Back to current branch` reopens it at the
//! tip, lane and all.

use ccm_core::Command;
use ccm_core::fake::ScenarioData;
use ccm_domain::backend::meta::SessionMeta;

use super::opened;
use crate::session_rows::ns;
use crate::support::{click, data, elements, sent, settle, sid};

/// `rewound-branch` with the first message both lines share bookmarked, so the tip draws a lane; and the leaf of
/// its rewound branch.
fn scenario() -> (ScenarioData, String) {
    let mut d = data("rewound-branch");
    let Some(leaf) = d.branches.first().and_then(|b| b.branch.clone()) else { panic!("no branch") };
    let id = sid(&ns(0xd01));
    let Some(first) = d.transcripts.get(&id).and_then(|t| t.turns.first()).map(|t| t.uuid.clone()) else { panic!("no turns") };
    d.meta.sessions.insert(id.to_string(), SessionMeta { bookmarks: vec![first], ..SessionMeta::default() });
    (d, leaf)
}

#[test]
fn an_off_path_jump_shows_its_branch_frozen_and_back_to_current_reopens_the_tip() {
    let (d, leaf) = scenario();
    let (backend, mut rt) = opened(d, &ns(0xd01), ccm_ui::tokens::WINDOW);
    assert!(elements(&rt).has("mark-lane"), "the tip draws its bookmark's tick");
    rt.state.open_at(&sid(&ns(0xd01)), leaf.clone());
    settle(&mut rt);
    let tree = elements(&rt);
    assert_eq!(tree.text_in("miss-banner", "text"), Some("That message is on a branch this session rewound away from."));
    assert!(tree.has("miss-branch") && !tree.has("branch-banner"));

    click(&mut rt, "miss-branch");
    settle(&mut rt);
    let opens = sent(&backend, |c| match c {
        Command::OpenTranscript { branch, .. } => Some(branch),
        _ => None,
    });
    assert_eq!(opens.last(), Some(&Some(leaf.clone())), "the session again, at the branch through the message");
    let tree = elements(&rt);
    assert_eq!(
        tree.text_in("branch-banner", "text"),
        Some("Showing a branch this session rewound away from. It ends here, and new turns go to the current branch.")
    );
    assert!(!tree.has("miss-banner") && !tree.has("mark-lane"), "no miss and no lane on a branch view");
    let tv = rt.state.transcript_view();
    assert_eq!(tv.branch(), Some(leaf.as_str()));
    let landed = tv.rows().iter().find(|r| Some(r.key.as_str()) == tv.flashing()).map(|r| tv.turns()[r.turn].uuid.clone());
    assert_eq!(landed, Some(leaf), "it lands on the message and flashes it");

    click(&mut rt, "branch-back");
    settle(&mut rt);
    let opens = sent(&backend, |c| match c {
        Command::OpenTranscript { branch, .. } => Some(branch),
        _ => None,
    });
    assert_eq!(opens.last(), Some(&None), "back at the file's tip");
    let tree = elements(&rt);
    assert!(!tree.has("branch-banner") && tree.has("mark-lane"));
    assert_eq!(rt.state.transcript_view().branch(), None);
}

#[test]
fn a_missed_jumps_banner_dismisses() {
    let (d, leaf) = scenario();
    let (_backend, mut rt) = opened(d, &ns(0xd01), ccm_ui::tokens::WINDOW);
    rt.state.open_at(&sid(&ns(0xd01)), leaf);
    settle(&mut rt);
    click(&mut rt, "miss-dismiss");
    assert!(!elements(&rt).has("miss-banner"));
}

#[test]
fn a_jump_from_a_branch_view_to_a_message_on_the_current_branch_lands_there_at_the_tip() {
    let (d, leaf) = scenario();
    let id = sid(&ns(0xd01));
    let Some(tip) = d.transcripts.get(&id).and_then(|t| t.turns.last()).map(|t| t.uuid.clone()) else { panic!("no turns") };
    let (backend, mut rt) = opened(d, &ns(0xd01), ccm_ui::tokens::WINDOW);
    rt.state.open_at(&id, leaf);
    settle(&mut rt);
    click(&mut rt, "miss-branch");
    settle(&mut rt);
    assert!(rt.state.transcript_view().branch().is_some(), "on the branch view");

    rt.state.open_at(&id, tip.clone());
    settle(&mut rt);
    let opens = sent(&backend, |c| match c {
        Command::OpenTranscript { branch, .. } => Some(branch),
        _ => None,
    });
    assert_eq!(opens.last(), Some(&None), "a jump opens the session at its tip, as any open does");
    let tv = rt.state.transcript_view();
    assert_eq!(tv.branch(), None);
    assert_eq!(tv.miss(), None, "the message is on the current branch: no banner");
    let landed = tv.rows().iter().find(|r| Some(r.key.as_str()) == tv.flashing()).map(|r| tv.turns()[r.turn].uuid.clone());
    assert_eq!(landed, Some(tip), "it lands on the message");
    assert!(!elements(&rt).has("miss-banner") && !elements(&rt).has("branch-banner"));
}
