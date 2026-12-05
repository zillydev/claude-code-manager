use serde_json::json;

use super::*;
use crate::session::reader::family::Family;
use crate::session::reader::treekit::*;
use crate::session::reader::{call_summary, input_text};

fn run(tmp: &Tmp) -> Doc {
    claude(tmp);
    open(&project(tmp).join(SID).join("workflows").join(format!("{RUN}.json"))).unwrap()
}

fn call(doc: &Doc, p: usize, k: usize) -> &Call {
    doc.turns[p - 1].calls().nth(k - 1).unwrap()
}

#[test]
fn each_phase_is_a_turn_and_each_agent_a_call_numbered_by_its_global_index() {
    let tmp = Tmp::new("wf-layout");
    let doc = run(&tmp);
    let headings: Vec<(usize, Kind, String, String)> = doc.turns.iter().map(|t| (t.n, t.kind, t.addr(), t.prose())).collect();
    assert_eq!(
        headings,
        [
            (1, Kind::Phase, "1".to_string(), "Review — one finder per dimension · 2 agents".to_string()),
            (2, Kind::Phase, "2".to_string(), "Verify · 1 agent".to_string()),
            (3, Kind::Phase, "3".to_string(), "(no phase) · 2 agents".to_string()),
        ]
    );
    let ids: Vec<Vec<&str>> = doc.turns.iter().map(|t| t.calls().map(|c| c.id.as_str()).collect()).collect();
    assert_eq!(ids, [vec![REVIEW, LATE], vec![FAILING], vec![STRAY, EXTRA]]);
    assert!(doc.turns.iter().flat_map(|t| t.calls()).all(|c| c.name == "workflow_agent"));
    assert_eq!(doc.turns[0].ts, DateTime::<Utc>::from_timestamp_millis(1791299033685), "a phase starts with its first agent");
    assert_eq!(doc.turns[2].ts, DateTime::<Utc>::from_timestamp_millis(1791299060000), "a file-only agent has no start");
    assert_eq!((doc.session_id.as_str(), doc.title.as_str(), doc.models.clone()), (RUN, "review-pr2155", vec!["claude-opus-5-5".to_string()]));
    assert_eq!(doc.file_bytes, std::fs::metadata(&doc.path).unwrap().len());
    assert_eq!(doc.origin.kind, DocKind::Workflow);
    assert_eq!(doc.resolve("1.2").unwrap(), crate::session::reader::Addr { turn: 0, call: Some(2) });

    // The family numbers each agent's call the same way.
    let family = Family::at(&project(&tmp).join(format!("{SID}.jsonl")), Provider::Claude, SID);
    for (p, turn) in doc.turns.iter().enumerate() {
        for c in turn.calls() {
            assert_eq!(family.get(&c.id).unwrap().meta["call"], json!(format!("{}.{}", p + 1, c.k)), "{}", c.id);
        }
    }
}

#[test]
fn an_agent_call_holds_its_whole_prompt_and_its_last_journal_result() {
    let tmp = Tmp::new("wf-uncut");
    let doc = run(&tmp);
    let review = call(&doc, 1, 1);
    let prompt = review.input["prompt"].as_str().unwrap();
    assert!(prompt.starts_with("[Workflow harness — user request] review all new changes\n\n[Workflow harness — computed task]"), "{prompt}");
    assert!(prompt.contains(REVIEW_TASK) && prompt.len() > 500, "the framed prompt is whole");
    assert!(review.input.get("preview").is_none());
    assert_eq!(input_text("workflow_agent", &review.input), prompt);
    assert_eq!(call_summary("workflow_agent", &review.input), "review:topup-logic [a6563289 · claude-opus-5-5 · 25 calls · 240s]");
    let result = review.result.as_ref().unwrap();
    assert!(!result.is_error);
    let parsed: Value = serde_json::from_str(&result.text).unwrap();
    assert_eq!(parsed["findings"][0]["line"], json!(66), "the last result line wins");
    assert!(result.text.contains("\n  \"findings\"") && result.text.len() > 500, "pretty and uncut");
    assert_eq!(
        (review.input["label"].clone(), review.input["state"].clone(), review.input["tokens"].clone(), review.input["attempt"].clone()),
        (json!("review:topup-logic"), json!("done"), json!(1200), json!(1))
    );

    let late = call(&doc, 1, 2);
    assert_eq!(late.input["prompt"], json!("Check the late thing"), "text blocks are the prompt");
    assert_eq!(late.result.as_ref().unwrap().text, "plain text", "a string result is printed as written");
}

#[test]
fn an_agent_with_no_files_falls_back_to_its_previews_and_a_failed_one_is_an_error() {
    let tmp = Tmp::new("wf-preview");
    let doc = run(&tmp);
    let failed = call(&doc, 2, 1);
    assert_eq!(failed.input["prompt"], json!(format!("{PROMPT_PREVIEW}\nYou are reviewing")));
    let result = failed.result.as_ref().unwrap();
    assert_eq!((result.text.clone(), result.is_error), (format!("{RESULT_PREVIEW}\n{{\"verdict\":"), true));
    use crate::session::reader::view::{self, Detail, LineFilter, Opts};
    let shown = view::show(&doc, doc.resolve("2.1").unwrap(), &LineFilter::default(), &opts("w")).unwrap();
    assert!(shown.contains(&format!("{PROMPT_PREVIEW}\n")) && shown.contains(&format!("{RESULT_PREVIEW}\n")), "{shown}");
    let read = view::read(&doc, &doc.slices(None, None).unwrap(), None, &Opts { detail: Detail::Full, ..opts("w") });
    assert!(read.contains(PROMPT_PREVIEW) && read.contains(RESULT_PREVIEW), "{read}");
    use crate::session::reader::find::{self, Fields, Query};
    let q = |re: &str| Query { re: find::pattern(re, false, false).unwrap(), fields: Fields::ALL, user_side: None, tool: None, op: None, max: 50 };
    let hits = find::find(&doc, &doc.slices(None, None).unwrap(), &q("reviewing|verdict"), &opts("w"));
    assert!(hits.contains("#2 2.1 call (preview)    ") && hits.contains("#2 2.1 result (preview)  L2 "), "a hit on a preview says so: {hits}");
    assert!(hits.contains("#1 1.1 call    "), "a hit on a whole prompt does not: {hits}");

    let extra = call(&doc, 3, 2);
    assert_eq!((extra.input["label"].clone(), extra.input["agentId"].clone()), (json!("extra:label"), json!(EXTRA)), "the journal names it");
    assert!(extra.result.is_none() && extra.input.get("model").is_none());
    assert_eq!(call_summary("workflow_agent", &extra.input), "extra:label [a0000000]");
}

#[test]
fn the_run_s_texts_are_sections_and_its_record_is_the_metadata() {
    let tmp = Tmp::new("wf-sections");
    let doc = run(&tmp);
    let sections: Vec<(&str, &str)> = doc.origin.sections.iter().map(|s| (s.name.as_str(), s.text.as_str())).collect();
    assert_eq!(
        sections,
        [("script", "phase('Review')"), ("args", "{\n  \"pr\": 2155\n}"), ("logs", "one\ntwo"), ("result", "{\n  \"ok\": true\n}")]
    );
    let meta = &doc.origin.meta;
    assert_eq!((meta["runId"].clone(), meta["taskId"].clone(), meta["status"].clone()), (json!(RUN), json!("w1"), json!("completed")));
    assert_eq!(meta["scriptPath"], json!("/elsewhere/x.js"));
    assert_eq!(
        meta["phases"],
        json!([
            {"title": "Review", "detail": "one finder per dimension", "agents": 2},
            {"title": "Verify", "detail": null, "agents": 1},
            {"title": "(no phase)", "detail": null, "agents": 2},
        ])
    );
    assert!(!meta.contains_key("workflowProgress") && !meta.contains_key("script"));
}

#[test]
fn a_run_with_no_phases_and_an_error_puts_every_agent_in_one_turn() {
    let tmp = Tmp::new("wf-bare");
    let record = tmp.0.join("s").join("workflows").join("wf_bare.json");
    put_json(
        &record,
        json!({"workflowProgress": [{"type": "workflow_agent", "index": 1, "agentId": "a1", "label": "only"}], "error": "boom", "logs": []}),
    );
    let doc = open(&record).unwrap();
    assert_eq!((doc.session_id.as_str(), doc.title.as_str()), ("wf_bare", "(untitled)"));
    assert_eq!(doc.turns.len(), 1);
    assert_eq!(doc.turns[0].prose(), "(no phase) · 1 agent");
    let sections: Vec<&str> = doc.origin.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(sections, ["error"]);
    assert!(open(&tmp.0.join("missing.json")).unwrap_err().to_string().contains("is not a workflow run record"));
}

#[test]
fn a_queued_agent_with_no_agent_id_is_still_a_call_and_counts_in_its_phase() {
    let tmp = Tmp::new("wf-queued");
    let file = project(&tmp).join(format!("{SID}.jsonl"));
    put(&file, "");
    let record = project(&tmp).join(SID).join("workflows").join("wf_q.json");
    let item = |index: u64, id: Option<&str>, state: &str| {
        let mut o = json!({"type": "workflow_agent", "index": index, "phaseIndex": 1, "label": format!("check{index}"), "state": state,
                           "promptPreview": "Deployer worktree"});
        if let Some(id) = id {
            o["agentId"] = json!(id);
        }
        o
    };
    put_json(
        &record,
        json!({"agentCount": 2, "phases": [{"title": "Verify"}], "workflowProgress": [item(1, Some(REVIEW), "done"), item(2, None, "start")]}),
    );
    let doc = open(&record).unwrap();
    assert_eq!(doc.turns[0].prose(), "Verify · 2 agents", "the phase counts every agent the record lists, as agentCount does");
    let queued = call(&doc, 1, 2);
    assert_eq!((queued.id.as_str(), queued.input["label"].clone(), queued.input["state"].clone()), ("", json!("check2"), json!("start")));
    assert!(queued.input.get("agentId").is_none() && queued.input["prompt"].as_str().unwrap().starts_with(PROMPT_PREVIEW));
    assert_eq!(call_summary("workflow_agent", &queued.input), "check2");

    let family = Family::at(&file, Provider::Claude, SID);
    let agents: Vec<&str> = family.children.iter().filter(|c| c.kind == DocKind::WorkflowAgent).map(|c| c.id.as_str()).collect();
    assert_eq!(agents, [REVIEW], "an agent that never started has no files to open as a child");
    let tree = crate::session::reader::tree::build(&doc, &crate::session::reader::about::Kin::new(&doc, Some(family)), "da50b299/wf_q");
    let rows: Vec<(&str, Option<&str>)> = tree.phases[0].agents.iter().map(|a| (a.call.as_str(), a.addr.as_deref())).collect();
    assert_eq!(rows, [("1.1", Some("da50b299/a6563289")), ("1.2", None)]);
    let queued = &crate::session::reader::tree::json(&tree)["phases"][0]["agents"][1];
    assert_eq!((queued["addr"].clone(), queued["id"].clone()), (json!(null), json!(null)), "absent, not '-' or ''");
    assert!(crate::session::reader::tree::text(&tree, &opts("da50b299/wf_q")).contains("1.2  -  "), "text marks it '-'");
}

#[test]
fn op_agent_finds_a_workflow_s_agent_calls() {
    use crate::session::reader::find::{self, Fields, Query};
    let tmp = Tmp::new("wf-op");
    let doc = run(&tmp);
    let q = Query { re: find::pattern("reviewing", false, false).unwrap(), fields: Fields::parse("calls").unwrap(), user_side: None, tool: None, op: Some(Fields::op("agent").unwrap()), max: 50 };
    let hits = find::find(&doc, &doc.slices(None, None).unwrap(), &q, &opts("w"));
    assert!(hits.starts_with("2 matches") && hits.contains("#1 1.1 call") && hits.contains("#2 2.1 call"), "{hits}");
}

#[test]
fn a_run_with_no_record_is_read_from_its_journal_and_agent_files() {
    let tmp = Tmp::new("wf-unrecorded");
    claude(&tmp);
    let dir = project(&tmp).join(SID).join("subagents").join("workflows").join("wf_03738997-1f4");
    let (writer, checker, late, bare) = ("ab0000000000000001", "ab0000000000000002", "ab0000000000000003", "ab0000000000000004");
    let journal = [
        json!({"type": "launched"}),
        json!({"type": "started", "agentId": writer, "label": "write:env", "phase": "Write"}),
        json!({"type": "started", "agentId": checker, "label": "check:env", "phase": "Check"}),
        json!({"type": "result", "agentId": writer, "result": "wrote it"}),
    ];
    put(&dir.join("journal.jsonl"), &journal.map(|j| j.to_string()).join("\n"));
    for id in [writer, checker, late, bare] {
        agent(&dir.join(format!("agent-{id}.jsonl")), &[&format!("task {id}")], "");
    }
    put_json(&dir.join(format!("agent-{late}.meta.json")), json!({"description": "write:late", "workflowPhase": "Write"}));

    let doc = open(&dir).unwrap();
    let turns: Vec<String> = doc.turns.iter().map(|t| t.prose()).collect();
    assert_eq!(turns, ["Write · 2 agents", "Check · 1 agent", "(no phase) · 1 agent"], "phases in the order agents started in them");
    let ids: Vec<Vec<&str>> = doc.turns.iter().map(|t| t.calls().map(|c| c.id.as_str()).collect()).collect();
    assert_eq!(ids, [vec![writer, late], vec![checker], vec![bare]]);
    assert_eq!((call(&doc, 1, 1).result.as_ref().unwrap().text.as_str(), call(&doc, 1, 2).input["label"].clone()), ("wrote it", json!("write:late")));
    assert_eq!((doc.session_id.as_str(), doc.origin.meta["status"].clone()), ("wf_03738997-1f4", json!("no run record")));

    let roots = tmp.roots();
    let opened = crate::session::reader::address::open(&roots, "da50b299/wf_03738997").unwrap();
    assert_eq!((opened.name.as_str(), opened.doc.turns.len()), ("da50b299/wf_03738997", 3));
    assert_eq!(crate::session::reader::address::open(&roots, "wf_0373").unwrap().name, "da50b299/wf_03738997", "by id, its dir is found");
    let session = Doc::open(&project(&tmp).join(format!("{SID}.jsonl"))).unwrap();
    let kin = crate::session::reader::about::Kin::new(&session, None);
    let tree = crate::session::reader::tree::build(&session, &kin, "da50b299");
    let runs: Vec<(&str, Option<u64>)> = tree.workflows.iter().map(|r| (r.addr.as_str(), r.agents)).collect();
    assert_eq!(runs, [("da50b299/wf_c9ba42b7", Some(5)), ("da50b299/wf_03738997", Some(4))]);
    assert_eq!((tree.children.workflows, tree.children.workflow_agents), (2, 9), "the header counts the agents the listed runs hold");
}
