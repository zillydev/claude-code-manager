//! A Claude tail's view, every delta applied, equals a cold open of the file as it now stands, whatever the file did
//! between reads: grew by the real `--resume-session-at` rewind (`rewound-branch.jsonl`, whose third prompt hangs off
//! the first exchange's reply) or a recorded run (parallel calls answered in later reads, a hook landing with its
//! call's result, a queued prompt) at any partition, or shrank and was replaced under the same path. Only a rewind's
//! read renders the file whole; every other delta replaces at most the last turn shown.

use std::path::Path;

use ccm_core::store::{Generating, SessionFile, Tail};
use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Transcript, TranscriptDelta, TurnKind};
use serde_json::Value;

use super::{append, store, temp, write_session};
use crate::sid;

const REWOUND: &str = include_str!("../../fixtures/store/rewound-branch.jsonl");
const ID: &str = "f6661688-c599-4280-9ace-ea0bd0505582";
/// The line holding the prompt that rewinds to the first exchange's reply.
const SWITCH: usize = 74;

fn lines() -> Vec<&'static str> {
    REWOUND.split_inclusive('\n').collect()
}

/// A real session file's lines, and the line its rewind's prompt is on.
struct Trace {
    name: &'static str,
    lines: Vec<String>,
    rewinds_at: Option<usize>,
}

fn traces() -> Vec<Trace> {
    let rewound = Trace { name: "rewound-branch", lines: lines().iter().map(|l| (*l).to_owned()).collect(), rewinds_at: Some(SWITCH) };
    [rewound].into_iter().chain(["two-requests", "activity-hooks", "queue-fold"].map(capture)).collect()
}

/// The session file a `claude-wire` capture recorded: its `file` rows written to the session's own path.
fn capture(name: &'static str) -> Trace {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/claude-wire/{name}.jsonl"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut own: Option<String> = None;
    let mut lines = Vec::new();
    for row in text.lines().filter(|l| !l.trim().is_empty()) {
        let row: Value = serde_json::from_str(row).unwrap_or_else(|e| panic!("{name}: {e}"));
        let (Some(line), Some(to)) = (row["file"].as_str(), row["path"].as_str()) else { continue };
        // A subagent's file lives in a folder beside the session's.
        if to.contains('/') || own.get_or_insert_with(|| to.to_owned()) != to {
            continue;
        }
        lines.push(format!("{line}\n"));
    }
    assert!(!lines.is_empty(), "{name}: no session-file rows");
    Trace { name, lines, rewinds_at: None }
}

fn claude_file(path: &Path) -> SessionFile {
    SessionFile { id: sid(ID), provider: Provider::Claude, path: path.to_path_buf(), project: "app".to_owned() }
}

fn cold(file: &SessionFile) -> Transcript {
    store(None, None).open(file, None, Generating::Draw).unwrap_or_else(|e| panic!("open: {e}")).transcript
}

/// A view opened on `file` and the tail that keeps it.
fn live(file: &SessionFile) -> (Transcript, Tail) {
    let opened = store(None, None).open(file, None, Generating::Draw).unwrap_or_else(|e| panic!("open: {e}"));
    (opened.transcript, opened.tail.unwrap_or_else(|| panic!("the live branch has a tail")))
}

/// Steps `tail` and folds its delta into `view`, as the window does; the delta it applied.
fn step(view: &mut Transcript, tail: &mut Tail) -> Option<TranscriptDelta> {
    let d = tail.step(Generating::Draw).unwrap_or_else(|e| panic!("step: {e}"))?;
    view.apply(d.clone());
    Some(d)
}

fn prompts(t: &Transcript) -> Vec<&str> {
    t.turns.iter().filter_map(|t| if let TurnKind::User { text, .. } = &t.kind { Some(text.as_str()) } else { None }).collect()
}

#[track_caller]
fn same(view: &Transcript, file: &SessionFile, at: &str) {
    let want = cold(file);
    assert_eq!(prompts(view), prompts(&want), "{at}: prompts");
    assert_eq!(view.turns.len(), want.turns.len(), "{at}: turns");
    for (i, (got, want)) in view.turns.iter().zip(&want.turns).enumerate() {
        assert_eq!(got, want, "{at}: turn {i}");
    }
    assert_eq!((&view.title, &view.latest_prompt), (&want.title, &want.latest_prompt), "{at}: heading");
    assert_eq!(view.stats, want.stats, "{at}: stats");
    assert!(*view == want, "{at}: the tailed view differs from a cold open");
}

#[test]
fn the_rewind_fixture_switches_branch_at_its_third_prompt() {
    let (_tmp, root) = temp();
    let ls = lines();
    let path = write_session(&root, "-work-app", ID, &ls[..SWITCH].concat());
    let before = cold(&claude_file(&path));
    append(&path, &ls[SWITCH..].concat());
    let after = cold(&claude_file(&path));
    assert_eq!(prompts(&before).len(), 2, "{:?}", prompts(&before));
    assert_eq!(prompts(&after)[0], prompts(&before)[0]);
    assert!(!prompts(&after).contains(&prompts(&before)[1]), "the second prompt is rewound away: {:?}", prompts(&after));
}

#[test]
fn a_tail_opened_at_any_line_ends_where_a_cold_open_does() {
    for Trace { name, lines: ls, .. } in traces() {
        for at in 1..ls.len() {
            let (_tmp, root) = temp();
            let path = write_session(&root, "-work-app", ID, &ls[..at].concat());
            let file = claude_file(&path);
            let (mut view, mut tail) = live(&file);
            append(&path, &ls[at..].concat());
            step(&mut view, &mut tail);
            same(&view, &file, &format!("{name}: opened at line {at}"));
        }
    }
}

#[test]
fn a_tail_read_line_by_line_matches_a_cold_open_at_every_read_and_renders_whole_only_for_a_rewind() {
    for Trace { name, lines: ls, rewinds_at } in traces() {
        let (_tmp, root) = temp();
        let path = write_session(&root, "-work-app", ID, &ls[0]);
        let file = claude_file(&path);
        let (mut view, mut tail) = live(&file);
        for (n, l) in ls.iter().enumerate().skip(1) {
            let shown = view.turns.len();
            append(&path, l);
            let at = format!("{name}: after line {n}");
            if let Some(d) = step(&mut view, &mut tail) {
                let rewinding = rewinds_at.is_some_and(|r| n >= r);
                assert!(rewinding || d.from as usize + 1 >= shown, "{at}: a delta from turn {} of {shown} shown", d.from);
            }
            same(&view, &file, &at);
        }
    }
}

#[test]
fn a_tail_reading_the_rewind_in_uneven_batches_matches_a_cold_open() {
    let ls = lines();
    // Batches that end just before, on and just after the branch switch, and one spanning it.
    for cuts in [[30, SWITCH - 1, SWITCH + 2], [40, SWITCH, SWITCH + 1], [SWITCH - 10, SWITCH + 1, SWITCH + 8], [10, 20, 80]] {
        let (_tmp, root) = temp();
        let path = write_session(&root, "-work-app", ID, &ls[..cuts[0]].concat());
        let file = claude_file(&path);
        let (mut view, mut tail) = live(&file);
        for w in cuts.windows(2).map(|w| (w[0], w[1])).chain([(cuts[2], ls.len())]) {
            append(&path, &ls[w.0..w.1].concat());
            step(&mut view, &mut tail);
            same(&view, &file, &format!("cuts {cuts:?}, through line {}", w.1));
        }
    }
}

#[test]
fn a_file_truncated_or_replaced_shorter_under_its_path_is_read_from_its_start() {
    let ls = lines();
    let (_tmp, root) = temp();
    let path = write_session(&root, "-work-app", ID, &ls.concat());
    let file = claude_file(&path);
    let (mut view, mut tail) = live(&file);

    // Truncated in place to its first exchange.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|f| f.set_len(ls[..30].concat().len() as u64))
        .unwrap_or_else(|e| panic!("truncate: {e}"));
    step(&mut view, &mut tail);
    same(&view, &file, "truncated to 30 lines");

    // Grows again from there: the tail reads on from the shorter file's end.
    append(&path, &ls[30..50].concat());
    step(&mut view, &mut tail);
    same(&view, &file, "grown to 50 lines");

    // Replaced by a new file, as an atomic rename writes it, shorter than what the tail has read.
    let next = path.with_extension("tmp");
    std::fs::write(&next, ls[..25].concat()).unwrap_or_else(|e| panic!("write: {e}"));
    std::fs::rename(&next, &path).unwrap_or_else(|e| panic!("rename: {e}"));
    step(&mut view, &mut tail);
    same(&view, &file, "replaced by 25 lines");
}
