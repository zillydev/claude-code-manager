use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::session::reader::treekit::*;
use crate::session::reader::view::{self, LineFilter};
use crate::session::reader::Addr;
use crate::store::agy::testkit::Fixture;

const CID: &str = "c0ffee00-0000-4000-8000-000000000009";

/// A coordinator woken by board posts #3 and #4, each read in a silent turn; then by #5, which it answers with a shell
/// command that ends the run.
fn coordinator(tmp: &Tmp, board: bool) -> Doc {
    let read = |since: u64| ("read_board", json!({ "since": since }));
    let wait = |since: u64| ("swarm_wait", json!({ "since": since }));
    let mut f = Fixture::new(&agy_root(tmp), Uuid::parse_str(CID).unwrap(), "/work");
    f.user("run the swarm").planner("Started the workers.", &[("swarm", json!({ "action": "add" }))]).result(r#"{"status":"added"}"#);
    for n in [3, 4] {
        f.system(&format!("[swarm] new board message #{n}"))
            .system(&format!("[board] the latest message is #{n} (you have read up to #{}). Read anything you have missed.", n - 1))
            .planner("", &[read(n - 1), wait(n)])
            .result("{}")
            .result("Waiting");
    }
    f.system("[swarm] new board message #5")
        .system("[board] the latest message is #5 (you have read up to #4).")
        .planner("", &[read(4), ("run_command", json!({ "CommandLine": "make check" }))])
        .result("{}")
        .result("ok")
        .user("thanks");
    let files = f.write();
    let mut doc = Doc::open(&files.db).unwrap();
    if board {
        doc.origin.marks.board = Some("c0ffee00/board".into());
    }
    doc
}

fn kinds(doc: &Doc) -> Vec<&'static str> {
    doc.turns.iter().map(|t| t.kind.label()).collect()
}

#[test]
fn a_run_of_wakeups_is_one_outline_entry_and_ordinals_stay() {
    let tmp = Tmp::new("collapse-outline");
    let doc = coordinator(&tmp, true);
    let all = ["user", "assistant", "system", "system", "assistant", "system", "system", "assistant", "system", "system", "assistant", "user"];
    assert_eq!(kinds(&doc), all);
    let out = view::outline(&doc, &doc.slices(None, None).unwrap(), None, view::DEFAULT_PREVIEW, &opts("c0ffee00"));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[3], "#3–#10 board · 3 wakeups (seq #3–#5) · ccm session read c0ffee00/board --from 3 --to 5", "{out}");
    assert!(lines[4].starts_with("#11 assistant ") && lines[4].contains("run_command 1"), "{out}");
    assert!(lines[5].starts_with("#12 user "), "{out}");
}

#[test]
fn read_folds_a_run_unless_it_is_asked_for_in_full_and_show_prints_its_turns() {
    let tmp = Tmp::new("collapse-read");
    let doc = coordinator(&tmp, true);
    let all = doc.slices(None, None).unwrap();
    let calls = view::read(&doc, &all, None, &opts("c0ffee00"));
    assert!(calls.contains("\n── #3–#10 board · 3 wakeups (seq #3–#5) · ccm session read c0ffee00/board --from 3 --to 5\n\n── #11 assistant"), "{calls}");
    assert!(!calls.contains("[swarm] new board message"), "{calls}");

    let full = view::read(&doc, &all, None, &view::Opts { detail: view::Detail::Full, ..opts("c0ffee00") });
    assert!(full.contains("── #3 system") && full.contains("[swarm] new board message #3") && !full.contains(" board · "), "{full}");

    let shown = view::show(&doc, Addr { turn: 2, call: None }, &LineFilter::default(), &opts("c0ffee00")).unwrap();
    assert!(shown.contains("[swarm] new board message #3"), "{shown}");
}

#[test]
fn a_range_that_starts_inside_a_run_folds_from_the_next_wakeup() {
    let tmp = Tmp::new("collapse-range");
    let doc = coordinator(&tmp, true);
    let from = doc.resolve("4").unwrap();
    let out = view::outline(&doc, &doc.slices(Some(from), None).unwrap(), None, view::DEFAULT_PREVIEW, &opts("c0ffee00"));
    let heads: Vec<&str> = out.lines().map(|l| l.split("  ").next().unwrap_or(l)).collect();
    assert!(heads[0].starts_with("#4 system") && heads[1].starts_with("#5 assistant"), "{out}");
    assert!(heads[2].starts_with("#6–#10 board · 2 wakeups (seq #4–#5)"), "{out}");
}

#[test]
fn the_budget_continues_after_a_run_from_the_turn_after_it() {
    let tmp = Tmp::new("collapse-budget");
    let doc = coordinator(&tmp, true);
    let o = view::Opts { budget: Some(60), ..opts("c0ffee00") };
    let out = view::outline(&doc, &doc.slices(None, None).unwrap(), None, view::DEFAULT_PREVIEW, &o);
    let last = out.lines().last().unwrap();
    assert!(out.contains("#3–#10 board") && last.starts_with("── budget reached: #1–#10 shown,"), "{out}");
    assert!(last.contains(&format!("continue: ccm session outline c0ffee00 --from {} ·", doc.turns[10].addr())), "{out}");
}

#[test]
fn without_a_board_nothing_is_folded() {
    let tmp = Tmp::new("collapse-none");
    let doc = coordinator(&tmp, false);
    let out = view::outline(&doc, &doc.slices(None, None).unwrap(), None, view::DEFAULT_PREVIEW, &opts("c0ffee00"));
    assert!(out.contains("#3 system") && !out.contains(" board · "), "{out}");
}

#[test]
fn a_wakeup_turn_that_adds_a_worker_prints_on_its_own_and_a_status_read_stays_folded() {
    let tmp = Tmp::new("collapse-spawn");
    let mut f = Fixture::new(&agy_root(&tmp), Uuid::parse_str(CID).unwrap(), "/work");
    f.user("run the swarm");
    for (n, second) in [(3, json!({ "action": "status" })), (4, json!({ "action": "add", "name": "monitor" })), (5, json!({ "action": "status" }))] {
        f.system(&format!("[swarm] new board message #{n}"))
            .planner("", &[("read_board", json!({ "since": n - 1 })), ("swarm", second)])
            .result("{}")
            .result(if n == 4 { r#"{"status":"added","name":"monitor"}"# } else { "{}" });
    }
    let files = f.write();
    let mut doc = Doc::open(&files.db).unwrap();
    doc.origin.marks.board = Some("c0ffee00/board".into());
    let out = view::outline(&doc, &doc.slices(None, None).unwrap(), None, view::DEFAULT_PREVIEW, &opts("c0ffee00"));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[1], "#2–#4 board · 2 wakeups (seq #3–#4) · ccm session read c0ffee00/board --from 3 --to 4", "{out}");
    assert!(lines[2].starts_with("#5 assistant ") && lines[2].contains("swarm 1"), "the turn that adds a worker prints: {out}");
    assert_eq!(lines[3], "#6–#7 board · 1 wakeup (seq #5) · ccm session read c0ffee00/board --from 5 --to 5", "a status read folds: {out}");
}
