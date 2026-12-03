//! `long-session`: one Claude session of about 2000 turns of every kind (replies with thinking, tools and diffs, slash
//! commands, shell commands, system lines, task notifications, peer messages, API errors, interrupts and a compaction),
//! for scrolling, find and mark tests.

use ccm_domain::Provider;
use ccm_domain::backend::transcript::{PeerKind, TurnKind};

use super::ScenarioData;
use super::build::{Book, Scene, text, thinking, working};
use crate::fake::script::DriverScript;

/// How many turns the session reaches before it stops growing.
pub const LONG_TURNS: usize = 2000;

pub(super) fn long_session() -> ScenarioData {
    let mut scene = Scene::new("long-session");
    let mut book = Book::new(0xa01);
    let mut step = 0u32;
    while book.len() < LONG_TURNS {
        step += 1;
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
        extras(&mut book, step);
    }
    let turns = book.turns();
    let id = scene.session(0xa01, Provider::Claude, "Migrate every module", "core", turns);
    scene.script(&id, DriverScript::claude(vec![working("the next module")]));
    scene.finish()
}

/// The rarer turn kinds, each at its own period.
fn extras(book: &mut Book, step: u32) {
    if step.is_multiple_of(25) {
        book.push(TurnKind::Command { command: "/cost".into(), output: Some(format!("Total cost: ${}.{:02}", step / 25, step % 100)) });
    }
    if step.is_multiple_of(40) {
        book.push(TurnKind::Bash { command: "git status --short".into(), output: Some(" M core/src/lib.rs".into()) });
    }
    if step.is_multiple_of(50) {
        book.push(TurnKind::System { text: "Context left until auto-compact: 12%".into() });
    }
    if step.is_multiple_of(60) {
        book.push(TurnKind::TaskNotification { text: format!("Background task {step} finished: build ok") });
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
