use super::*;
use crate::session::reader::testkit::sample;
use crate::session::reader::treekit::*;
use crate::session::reader::{workflow, Addr};

fn run(tmp: &Tmp) -> Doc {
    claude(tmp);
    workflow::open(&project(tmp).join(SID).join("workflows").join(format!("{RUN}.json"))).unwrap()
}

fn all(doc: &Doc) -> Vec<Slice> {
    doc.slices(None, None).unwrap()
}

#[test]
fn a_whole_workflow_read_opens_with_its_run_and_sections_and_ends_with_its_result() {
    let tmp = Tmp::new("sections-read");
    let doc = run(&tmp);
    let o = opts("S/wf");
    let text = read(&doc, &all(&doc), None, &o);
    let head = "workflow S/wf · review-pr2155 · completed in 15m · 2 phases · 5 agents · 6.0K tok · 125 calls\nsummary  2 findings\n\
                section  script ~4 tok · 1 line · ccm session show S/wf script\n";
    assert!(text.starts_with(head), "{text}");
    assert!(text.contains("section  result ~4 tok · 3 lines · ccm session show S/wf result\n\n── #1 phase"), "{text}");
    assert!(text.ends_with("── result · ~4 tok · 3 lines\n    {\n      \"ok\": true\n    }\n"), "{text}");

    let from = doc.slices(Some(Addr { turn: 1, call: None }), None).unwrap();
    let rest = read(&doc, &from, None, &o);
    assert!(rest.starts_with("── #2 phase") && rest.contains("── result"), "a later start has no header: {rest}");
    let to = Some(Addr { turn: 0, call: None });
    let first = read(&doc, &doc.slices(None, to).unwrap(), to, &o);
    assert!(first.starts_with("workflow S/wf") && !first.contains("── result"), "an early end has no footer: {first}");

    let session = sample();
    assert_eq!(read(&session, &all(&session), None, &o), view::read(&session, &all(&session), None, &o));
}

#[test]
fn a_long_result_ends_the_read_with_its_head_and_where_the_rest_is() {
    let tmp = Tmp::new("sections-head");
    let mut doc = run(&tmp);
    let long: String = (1..=30).map(|i| format!("line {i}\n")).collect();
    doc.origin.sections.retain(|s| s.name != "result");
    doc.origin.sections.push(Section { name: "result".into(), text: long });
    let text = read(&doc, &all(&doc), None, &opts("S/wf"));
    assert!(text.ends_with("    line 20\n    …[all of it: ccm session show S/wf result]\n"), "{text}");
    assert!(!text.contains("line 21"), "{text}");
}

#[test]
fn show_prints_a_section_whole_or_paged_and_names_the_ones_there_are() {
    let tmp = Tmp::new("sections-show");
    let doc = run(&tmp);
    let o = opts("S/wf");
    let none = LineFilter::default();
    let script = show(&doc, "script", &none, &o).unwrap().unwrap();
    assert_eq!(script, "── S/wf script · ~4 tok · 1 line:\n    phase('Review')\n");
    let second = LineFilter { lines: Some((2, Some(2))), ..LineFilter::default() };
    assert_eq!(show(&doc, "logs", &second, &o).unwrap().unwrap(), "── S/wf logs · ~2 tok · 2 lines:\n    two\n");
    let err = show(&doc, "error", &none, &o).unwrap_err().to_string();
    assert_eq!(err, "S/wf has no error; its sections are script, args, logs, result");
    assert!(show(&doc, "1.1", &none, &o).unwrap().is_none(), "a call is not a section");
    assert!(show(&sample(), "script", &none, &o).unwrap().is_none(), "only a workflow has sections");
}

/// Each page of a budgeted read, following its continuation hints from the start.
fn pages(doc: &Doc, budget: usize) -> Vec<String> {
    let o = Opts { budget: Some(budget), ..opts("S/wf") };
    let mut out = Vec::new();
    let mut from = None;
    loop {
        let page = read(doc, &doc.slices(from, None).unwrap(), None, &o);
        let next = page.lines().last().unwrap().split_once("--from ").map(|(_, rest)| rest.split(' ').next().unwrap().to_string());
        out.push(page);
        match next {
            Some(at) => from = Some(doc.resolve(&at).unwrap()),
            None => return out,
        }
    }
}

#[test]
fn a_budgeted_workflow_read_counts_its_header_and_result_and_prints_the_result_once_at_the_end() {
    let tmp = Tmp::new("sections-budget");
    let doc = run(&tmp);
    let whole = read(&doc, &all(&doc), None, &opts("S/wf"));
    let budget = whole.chars().count() / 4 / 3;
    let pages = pages(&doc, budget);
    assert!(pages.len() >= 3, "{pages:#?}");
    for (i, page) in pages.iter().enumerate() {
        let (body, last) = page.trim_end_matches('\n').rsplit_once('\n').unwrap();
        // What the budget pays for: the text before a piece's cut note, or before the status line.
        let paid = body.split("\n…[cut at the budget").next().unwrap();
        assert!(paid.chars().count() <= budget * 4, "page {i} holds its budget: {page}");
        assert_eq!(page.starts_with("workflow S/wf"), i == 0, "only the first page has the header: {page}");
        let end = i + 1 == pages.len();
        assert_eq!(page.contains("── result · "), end, "only the last page has the result: {page}");
        assert_eq!(last.starts_with("── budget reached"), !end, "a continuation is the last line: {page}");
    }
}

#[test]
fn a_result_head_that_does_not_fit_the_last_page_is_named_by_how_to_show_it() {
    let tmp = Tmp::new("sections-tail");
    let mut doc = run(&tmp);
    doc.origin.sections.retain(|s| s.name != "result");
    doc.origin.sections.push(Section { name: "result".into(), text: "r".repeat(150).repeat(20).chars().collect::<Vec<_>>().chunks(150).map(|c| c.iter().collect::<String>() + "\n").collect() });
    let last = doc.slices(Some(Addr { turn: 2, call: None }), None).unwrap();
    let text = read(&doc, &last, None, &Opts { budget: Some(200), ..opts("S/wf") });
    assert!(!text.contains("── result · "), "{text}");
    assert!(text.ends_with("── budget reached: #3–#3 shown · then its result: ccm session show S/wf result\n"), "{text}");
}

#[test]
fn a_forks_board_read_and_outline_open_naming_the_boards_owner() {
    let tmp = Tmp::new("sections-fork-board");
    let root = agy(&tmp);
    let fork = address_open(&tmp, "a9d23263/board");
    let note = "note     a fork's copy: the swarm and its board are 0a572bd7's → ccm session read 0a572bd7/board\n\n";
    let o = opts("a9d23263/board");
    assert!(read(&fork, &all(&fork), None, &o).starts_with(note));
    assert!(outline(&fork, &all(&fork), None, view::DEFAULT_PREVIEW, &o).starts_with(note));
    let later = fork.slices(Some(Addr { turn: 1, call: None }), None).unwrap();
    assert!(!read(&fork, &later, None, &o).contains("note "), "only a read from the start has it");
    let own = address_open(&tmp, "0a572bd7/board");
    assert!(!read(&own, &all(&own), None, &o).contains("note "));
    drop(root);
}

fn address_open(tmp: &Tmp, s: &str) -> Doc {
    crate::session::reader::address::open(&tmp.roots(), s).unwrap().doc
}
