//! Lineage: `lineage-family` (a root with forks and copies three levels deep, plus two sessions forked from each other,
//! which the tree's cycle guard must survive) and `rewound-branch` (a session whose file holds a rewound branch beside
//! its tip, viewed read-only at the branch's leaf).

use ccm_domain::backend::transcript::{Transcript, Turn};
use ccm_domain::{LineageRefs, Provider, SessionId};

use super::ScenarioData;
use super::build::{Book, Scene, chat, line, sid};

const EXCHANGES: [(&str, &str); 4] = [
    ("Design the storage layer.", "A repository trait with one SQLite implementation."),
    ("Add migrations.", "Migrations run at startup, in order."),
    ("Add an index on title.", "Added; lookups by title are now fast."),
    ("Write the tests.", "Twelve tests cover the repository."),
];

/// A child of `parent_turns` cut after `cut` turns: a fork re-ids the copied turns (it is a new file), a copy keeps them
/// (shared uuids are how a copy is found). Then its own `exchanges`.
pub(super) fn child(ns: u32, parent_turns: &[Turn], cut: usize, keep_ids: bool, exchanges: &[(&str, &str)]) -> (Vec<Turn>, String) {
    let mut book = Book::new(ns);
    for turn in &parent_turns[..cut.min(parent_turns.len())] {
        book.copy(turn, keep_ids);
    }
    let boundary = book.last();
    for (prompt, answer) in exchanges {
        book.user(prompt).reply(vec![super::build::text(answer)]);
    }
    (book.turns(), boundary)
}

pub(super) fn refs(parent: u32, message: String, boundary: String, fork: bool, overlap: u32, label: &str) -> LineageRefs {
    let parent = Some(sid(parent));
    let label = Some(label.to_owned());
    match fork {
        true => LineageRefs {
            forked_from: parent,
            forked_from_message: Some(message),
            fork_boundary: Some(boundary),
            fork_label: label,
            ..LineageRefs::default()
        },
        false => LineageRefs {
            copied_from: parent,
            copied_from_message: Some(message),
            copied_overlap: Some(overlap),
            fork_boundary: Some(boundary),
            fork_label: label,
            ..LineageRefs::default()
        },
    }
}

pub(super) fn lineage_family() -> ScenarioData {
    let mut scene = Scene::new("lineage-family");
    let root = chat(0xc01, &EXCHANGES).turns();
    let (f1, f1_cut) = child(0xc02, &root, 4, false, &[("Try Postgres instead.", "Switched to Postgres.")]);
    let (f2, f2_cut) = child(0xc03, &root, 6, false, &[("Use a full-text index.", "Added an FTS index.")]);
    let (c1, c1_cut) = child(0xc04, &root, 6, true, &[("Copy this for the mobile app.", "Copied.")]);
    let (f1a, f1a_cut) = child(0xc05, &f1, 6, false, &[("Add connection pooling.", "Pooled with 8 connections.")]);
    let (c1a, c1a_cut) = child(0xc06, &c1, 8, true, &[("Trim it for the watch.", "Trimmed.")]);
    let x = chat(0xc07, &[("Loop A.", "A.")]).turns();
    let y = chat(0xc08, &[("Loop B.", "B.")]).turns();
    let p = Provider::Claude;
    let ids: Vec<SessionId> = vec![
        scene.session(0xc01, p, "Storage layer", "web-app", root.clone()),
        scene.session(0xc02, p, "Storage on Postgres", "web-app", f1.clone()),
        scene.session(0xc03, p, "Storage with FTS", "web-app", f2),
        scene.session(0xc04, p, "Mobile storage", "mobile", c1.clone()),
        scene.session(0xc05, p, "Postgres pooling", "web-app", f1a),
        scene.session(0xc06, p, "Watch storage", "watch", c1a),
        scene.session(0xc07, p, "Loop A", "web-app", x),
        scene.session(0xc08, p, "Loop B", "web-app", y),
    ];
    let lineage = [
        (1, refs(0xc01, line(0xc01, 4), f1_cut, true, 0, "Try Postgres instead.")),
        (2, refs(0xc01, line(0xc01, 6), f2_cut, true, 0, "Use a full-text index.")),
        (3, refs(0xc01, line(0xc01, 6), c1_cut, false, 6, "Copy this for the mobile app.")),
        (4, refs(0xc02, line(0xc02, 6), f1a_cut, true, 0, "Add connection pooling.")),
        (5, refs(0xc04, c1.get(7).map(|t| t.uuid.clone()).unwrap_or_default(), c1a_cut, false, 8, "Trim it for the watch.")),
        (6, refs(0xc08, line(0xc08, 2), line(0xc07, 2), true, 0, "Loop A.")),
        (7, refs(0xc07, line(0xc07, 2), line(0xc08, 2), true, 0, "Loop B.")),
    ];
    for (at, lineage) in lineage {
        if let Some(row) = ids.get(at).cloned().and_then(|id| scene.row(&id)) {
            row.lineage = lineage;
        }
    }
    scene.finish()
}

pub(super) fn rewound_branch() -> ScenarioData {
    let mut scene = Scene::new("rewound-branch");
    let mut book = chat(0xd01, &EXCHANGES[..2]);
    let shared = book.len();
    book.user("Add an index on title.").reply(vec![super::build::text("Added a B-tree index.")]);
    let tip = book.turns();
    let forked = book.len();
    book.user("Actually, index the due date instead.").reply(vec![super::build::text("Indexed due_date instead.")]);
    let mut branch: Vec<Turn> = tip[..shared].to_vec();
    branch.extend(book.turns()[forked..].iter().cloned());
    let id = scene.session(0xd01, Provider::Claude, "Index the todos", "web-app", tip);
    let leaf = branch.last().map(|t| t.uuid.clone());
    let Some(at_tip) = scene.transcript(&id).cloned() else { return scene.finish() };
    scene.branch(Transcript { branch: leaf, latest_prompt: Some("Actually, index the due date instead.".into()), turns: branch, ..at_tip });
    scene.finish()
}
