use serde_json::json;

use super::*;
use crate::session::reader::find::{pattern, Fields, DEFAULT_MAX};
use crate::session::reader::testkit::Lines;
use crate::session::reader::treekit::*;

fn query(p: &str) -> Query {
    Query { re: pattern(p, false, false).unwrap(), fields: Fields::ALL, user_side: None, tool: None, op: None, max: DEFAULT_MAX }
}

/// The Claude Code fixture with `SUB` reading a file, and a subagent whose transcript is gone.
fn session(tmp: &Tmp) -> (Doc, Kin) {
    let file = claude(tmp);
    let sub = project(tmp).join(SID).join("subagents");
    let mut l = Lines::new();
    l.sidechain = true;
    l.user("f0", "Review the diff")
        .assistant("e1", "", &[("t1", "Read", json!({ "file_path": "/work/app/src/lib.rs" })), ("t2", "Bash", json!({ "command": "go test ./..." }))])
        .result("e2", "t1", "fn main() {}", false)
        .result("e3", "t2", "FAIL", true);
    l.write(&sub.join(format!("agent-{SUB}.jsonl")));
    put_json(&sub.join("agent-a2222222222222222.meta.json"), json!({"agentType": "Plan"}));
    let doc = Doc::open(&file).unwrap();
    let kin = Kin::new(&doc, None);
    (doc, kin)
}

#[test]
fn find_tags_each_hit_with_its_document_and_sums_the_header_across_them() {
    let tmp = Tmp::new("fanout-find");
    let (doc, kin) = session(&tmp);
    let out = find(&doc, "da50b299", &doc.slices(None, None).unwrap(), &kin, &query("go test|review the"), &opts("da50b299"));
    let expected = "\
        7 matches in 7 turns across 6 of 8 documents, 1 not read: da50b299/a2222222 (prose 2 · calls 5 · results 0)\n\
        [da50b299 session #1]                            prose   review the PR\n\
        [da50b299/a70cd75c subagent #1]                  prose   Review the diff\n\
        [da50b299/a70cd75c subagent #2.2]                call    Bash: go test ./...\n\
        [da50b299/companion-main teammate #2.1]          call    Bash: go test ./...\n\
        [da50b299/a6563289 workflow_agent #3.1]          call    Bash: go test ./...\n\
        [da50b299/a0000000000000004 workflow_agent #2.1] call    Bash: go test ./...\n\
        [da50b299/a00000000000000f workflow_agent #2.1]  call    Bash: go test ./...\n";
    // The run's agents follow it in run order; one with no transcript is read through the run's document.
    assert_eq!(out, expected);
    assert!(!out.contains(FAILING), "{out}");
}

#[test]
fn a_range_cuts_only_the_root_and_the_tree_says_so_when_max_cuts_it() {
    let tmp = Tmp::new("fanout-range");
    let (doc, kin) = session(&tmp);
    let from = doc.resolve("2").unwrap();
    let mut q = query("review the|go test");
    q.max = 1;
    let out = find(&doc, "da50b299", &doc.slices(Some(from), None).unwrap(), &kin, &q, &opts("da50b299"));
    assert!(out.starts_with("6 matches in 6 turns across 5 of 8 documents"), "{out}");
    assert!(out.contains("first 1 of 6 places shown: narrow with --in, --tool, --op or --role (--from/--to cut only the root)"), "{out}");
    assert!(out.contains("[da50b299/a70cd75c subagent #1] prose   Review the diff") && !out.contains("[da50b299 session"), "{out}");
}

#[test]
fn files_and_commands_list_each_documents_rows_under_its_tag() {
    let tmp = Tmp::new("fanout-touch");
    let (doc, kin) = session(&tmp);
    let all = doc.slices(None, None).unwrap();
    let files = files(&doc, "da50b299", &all, &kin, &opts("da50b299"));
    assert_eq!(
        files,
        "1 files in 1 of 8 documents, 1 not read: da50b299/a2222222 · R read · E edit · W write (files touched only by shell commands are not listed)\n\
         [da50b299/a70cd75c subagent] R1         src/lib.rs  #2\n"
    );
    let failed = commands(&doc, "da50b299", &all, &kin, true, &opts("da50b299"));
    assert_eq!(failed, "1 commands in 1 of 8 documents, 1 not read: da50b299/a2222222\n[da50b299/a70cd75c subagent #2.2] ERROR go test ./...\n");
    let every = commands(&doc, "da50b299", &all, &kin, false, &opts("da50b299"));
    assert!(every.starts_with("5 commands in 5 of 8 documents"), "{every}");
    let budget = commands(&doc, "da50b299", &all, &kin, false, &crate::session::reader::view::Opts { budget: Some(30), ..opts("da50b299") });
    assert!(budget.ends_with("narrow with one document's address in place of --tree, or add -o <file> to write all of `commands`\n"), "{budget}");
}

#[test]
fn a_fork_searches_only_itself_and_a_coordinator_its_workers_and_board() {
    let tmp = Tmp::new("fanout-agy");
    let root = agy(&tmp);
    let open = |cid: &str| {
        let doc = Doc::open(&root.join("conversations").join(format!("{cid}.db"))).unwrap();
        let kin = Kin::new(&doc, None);
        (doc, kin)
    };
    let (coord, kin) = open(COORD);
    let out = find(&coord, "0a572bd7", &coord.slices(None, None).unwrap(), &kin, &query("integrat|mapped|audit"), &opts("0a572bd7"));
    assert!(out.starts_with("6 matches in 6 turns across 4 of 4 documents"), "{out}");
    for tag in ["[0a572bd7 session #1]", "[0a572bd7/stage2-integrator swarm_worker #1]", "[0a572bd7/5c873c79 subagent #1]", "[0a572bd7/board swarm_board #2]"] {
        assert!(out.contains(tag), "{tag}: {out}");
    }

    let (fork, kin) = open(FORK);
    let out = find(&fork, "a9d23263", &fork.slices(None, None).unwrap(), &kin, &query("integrat"), &opts("a9d23263"));
    assert_eq!(out, "no match for /integrat/ in 1 document (it has no children)\n");
}
