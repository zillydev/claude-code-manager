//! `long-session`: one Claude session of about 2000 turns of every kind (replies with thinking, tools and diffs, slash
//! commands, shell commands, system lines, task notifications, peer messages, API errors, interrupts and a compaction),
//! for scrolling, find and mark tests. Bookmarks and two forks and a copy of it give the mark lane ⑂ and ⚑ ticks (one
//! on a line the conversation mode hides), and the forks a ⮌ origin.

use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::backend::transcript::{PeerKind, Turn, TurnKind};
use ccm_domain::{Provider, SessionId};

use super::ScenarioData;
use super::build::{Book, Scene, text, thinking, working};
use super::family::{child, refs};
use crate::fake::script::DriverScript;

/// How many turns the session reaches before it stops growing.
pub const LONG_TURNS: usize = 2000;

/// Plays `step` with step numbers from 1 until `book` holds `turns` turns.
pub(super) fn grow(book: &mut Book, turns: usize, mut step: impl FnMut(&mut Book, u32)) {
    let mut n = 0u32;
    while book.len() < turns {
        n += 1;
        step(book, n);
    }
}

pub(super) fn long_session() -> ScenarioData {
    let mut scene = Scene::new("long-session");
    let mut book = Book::new(0xa01);
    grow(&mut book, LONG_TURNS, |book, step| {
        book.user(&format!("Step {step}: carry on with the migration of module {}.", step % 37));
        let reply = match step % 4 {
            0 => vec![text(&format!("Module {} is migrated.", step % 37))],
            1 => vec![thinking("Check the callers first."), text("The callers are already on the new API.")],
            2 => {
                let run = book.tool("Bash", r#"{"command":"cargo test -p ccm-core"}"#, "test result: ok. 48 passed; 0 failed", false);
                vec![thinking("Run the tests."), run, text("Tests pass.")]
            }
            _ => {
                let input = r#"{"file_path":"/fake/code/core/src/lib.rs","old_string":"fn old()","new_string":"fn new()"}"#;
                let edit = book.tool("Edit", input, "-fn old()\n+fn new()", false);
                vec![edit, text("Renamed old to new.")]
            }
        };
        book.reply(reply);
        extras(book, step);
    });
    let turns = book.turns();
    let id = scene.session(0xa01, Provider::Claude, "Migrate every module", "core", turns.clone());
    scene.script(&id, DriverScript::claude(vec![working("the next module")]));
    lineage(&mut scene, &turns);
    bookmark(&mut scene, &id, &turns);
    scene.finish()
}

/// Two forks at one reply (a two-fork tick) and a copy further down, each carrying on with its own exchange.
fn lineage(scene: &mut Scene, parent: &[Turn]) {
    let at = |cut: usize| parent.get(cut - 1).and_then(|t| t.fork_uuid.clone()).unwrap_or_default();
    let children = [
        (0xa02, 40, true, "Migrate with a macro", "Try a macro instead.", "Every module now derives Migrate."),
        (0xa04, 40, true, "Migrate in parallel", "Run the migrations in parallel.", "Eight modules at a time now."),
        (0xa03, 100, false, "Migrate the mobile modules", "Copy this for mobile.", "Copied for the mobile app."),
    ];
    for (ns, cut, fork, title, prompt, answer) in children {
        let (turns, boundary) = child(ns, parent, cut, !fork, &[(prompt, answer)]);
        let child = scene.session(ns, Provider::Claude, title, "core", turns);
        let overlap = u32::try_from(cut).unwrap_or(u32::MAX);
        if let Some(row) = scene.row(&child) {
            row.lineage = refs(0xa01, at(cut), boundary, fork, overlap, prompt);
        }
    }
}

/// A prompt early on, a reply mid-way, a task notification the conversation mode drops (its tick moves up a turn) and
/// the last prompt. Each is a line the real store gives a uuid; a system line has none, so it is never bookmarked.
fn bookmark(scene: &mut Scene, id: &SessionId, turns: &[Turn]) {
    let reply = (turns.len() / 2..turns.len()).find(|&i| matches!(turns[i].kind, TurnKind::Assistant { .. }));
    let task = turns.iter().position(|t| matches!(t.kind, TurnKind::TaskNotification { .. }));
    let last_prompt = turns.iter().rposition(|t| matches!(t.kind, TurnKind::User { .. }));
    let heads = [Some(10), reply, task, last_prompt].into_iter().flatten().filter_map(|i| turns.get(i)).map(|t| t.uuid.clone());
    let meta = SessionMeta { bookmarks: heads.collect(), ..SessionMeta::default() };
    scene.meta().sessions.insert(id.to_string(), meta);
}

/// The rarer turn kinds, each at its own period.
fn extras(book: &mut Book, step: u32) {
    if step.is_multiple_of(25) {
        book.push(TurnKind::Command { command: "/cost".into(), output: Some(format!("Total cost: ${}.{:02}", step / 25, step % 100)) });
    }
    if step.is_multiple_of(40) {
        let stderr = step.is_multiple_of(80).then(|| "warning: could not open .git/index.lock".to_owned());
        book.push(TurnKind::Bash { command: "git status --short".into(), output: Some(" M core/src/lib.rs".into()), stderr });
    }
    if step.is_multiple_of(50) {
        book.push(TurnKind::System { text: "Context left until auto-compact: 12%".into() });
    }
    if step.is_multiple_of(60) {
        let (status, result) = if step.is_multiple_of(120) { ("failed", "error: build failed") } else { ("completed", "build ok") };
        book.push(TurnKind::TaskNotification {
            text: result.into(),
            status: Some(status.into()),
            summary: Some(format!("Background command \"cargo build\" {status} (step {step})")),
        });
    }
    if step.is_multiple_of(65) {
        book.push(TurnKind::PeerMessage {
            kind: PeerKind::Teammate,
            from: "reviewer".into(),
            color: Some("green".into()),
            tag: None,
            text: "Looks good, ship it.".into(),
        });
    }
    if step.is_multiple_of(75) {
        book.push(TurnKind::ApiError { text: "API Error: 529 Overloaded. Retrying.".into() });
    }
    if step.is_multiple_of(90) {
        book.push(TurnKind::Interrupted);
    }
    if step == 300 {
        book.push(TurnKind::Compaction { messages_before: 900, summary: Some("Migrated modules 0-36 once; tests pass.".into()) });
    }
}
