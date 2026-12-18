use super::*;
use crate::session::render::render_tests::sess;

fn line(json: &str) -> Event {
    serde_json::from_str(json).unwrap()
}

fn id(n: u8) -> String {
    format!("00000000-0000-0000-0000-0000000003{n:02x}")
}

fn parent(p: Option<u8>) -> String {
    p.map_or("null".to_string(), |p| format!("\"{}\"", id(p)))
}

fn user(n: u8, p: Option<u8>, text: &str) -> Event {
    line(&format!(
        r#"{{"type":"user","uuid":"{}","parentUuid":{},"timestamp":"2026-09-18T10:00:00Z","message":{{"role":"user","content":"{text}"}}}}"#,
        id(n),
        parent(p)
    ))
}

fn result(n: u8, p: u8, call: &str) -> Event {
    line(&format!(
        r#"{{"type":"user","uuid":"{}","parentUuid":{},"timestamp":"2026-09-18T10:00:01Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"{call}","content":"ok"}}]}}}}"#,
        id(n),
        parent(Some(p))
    ))
}

/// A reply line from `model` whose request read `input` fresh, wrote `write` to the cache and read `read` from it.
fn reply(n: u8, p: u8, model: &str, content: &str, [input, write, read]: [u64; 3]) -> Event {
    line(&format!(
        r#"{{"type":"assistant","uuid":"{}","parentUuid":{},"timestamp":"2026-09-18T10:00:02Z","message":{{"id":"msg_{n}","role":"assistant","model":"{model}","content":[{content}],"usage":{{"input_tokens":{input},"output_tokens":7,"cache_creation_input_tokens":{write},"cache_read_input_tokens":{read}}}}}}}"#,
        id(n),
        parent(Some(p))
    ))
}

fn text(t: &str) -> String {
    format!(r#"{{"type":"text","text":"{t}"}}"#)
}

fn call(id: &str) -> String {
    format!(r#"{{"type":"tool_use","id":"{id}","name":"Read","input":{{"file_path":"/a"}}}}"#)
}

fn contexts(turns: &[RenderedTurn]) -> Vec<Option<u64>> {
    turns
        .iter()
        .filter_map(|t| match t {
            RenderedTurn::Assistant { context_tokens, .. } => Some(*context_tokens),
            _ => None,
        })
        .collect()
}

/// A tool-calling reply is one turn over several requests: it shows the last one's whole input.
#[test]
fn a_reply_carries_the_context_of_its_last_request() {
    let events = vec![
        user(1, None, "go"),
        reply(2, 1, "claude-opus-5", &call("c1"), [10, 100, 0]),
        result(3, 2, "c1"),
        reply(4, 3, "claude-opus-5", &text("done"), [5, 50, 1000]),
        user(5, Some(4), "again"),
        reply(6, 5, "claude-opus-5", &text("ok"), [0, 0, 0]),
    ];
    let r = render_session(&sess(events));
    assert_eq!(contexts(&r.turns), vec![Some(1055), None], "a request that reported no usage shows none");
}

/// Claude Code's `<synthetic>` filler is no request: the reply keeps the real one's figure.
#[test]
fn a_synthetic_line_leaves_the_context_alone() {
    let events = vec![
        user(1, None, "go"),
        reply(2, 1, "claude-opus-5", &text("half"), [100, 0, 900]),
        reply(3, 2, "<synthetic>", &text("No response requested."), [0, 0, 0]),
    ];
    assert_eq!(contexts(&render_session(&sess(events)).turns), vec![Some(1000)]);
}

/// After a compaction the next reply's smaller request is what the window holds.
#[test]
fn a_compaction_drops_the_next_replys_context() {
    let boundary = line(&format!(
        r#"{{"type":"system","subtype":"compact_boundary","uuid":"{}","parentUuid":null,"logicalParentUuid":"{}","compactMetadata":{{"trigger":"auto","preTokens":150000}}}}"#,
        id(3),
        id(2)
    ));
    let events = vec![
        user(1, None, "go"),
        reply(2, 1, "claude-opus-5", &text("long"), [0, 1_000, 149_000]),
        boundary,
        user(4, Some(3), "next"),
        reply(5, 4, "claude-opus-5", &text("short"), [15_000, 0, 0]),
    ];
    let session = sess(events.clone());
    assert_eq!(contexts(&render_session(&session).turns), vec![Some(150_000), Some(15_000)]);

    let opened = sess(events[..2].to_vec());
    let mut seam = tail_seam(&opened, &render_session(&opened));
    let tailed = render_appended(&events[2..], &mut seam).expect("the batch carries the view on");
    assert_eq!(contexts(&tailed), vec![Some(15_000)]);
}

/// The live tail draws a reply's later request as a turn that joins the shown one, which then shows its figure.
#[test]
fn a_tailed_request_updates_the_shown_reply() {
    let events = vec![
        user(1, None, "go"),
        reply(2, 1, "claude-opus-5", &call("c1"), [10, 100, 0]),
        result(3, 2, "c1"),
        reply(4, 3, "claude-opus-5", &text("done"), [5, 50, 1000]),
    ];
    let opened = sess(events[..2].to_vec());
    let mut shown = render_session(&opened).turns;
    assert_eq!(contexts(&shown), vec![Some(110)]);
    let mut seam = tail_seam(&opened, &render_session(&opened));
    for t in render_appended(&events[2..], &mut seam).expect("the batch carries the view on") {
        push_turn(&mut shown, t);
    }
    assert_eq!(contexts(&shown), vec![Some(1055)]);
    assert_eq!(contexts(&shown), contexts(&render_session(&sess(events)).turns), "as a whole render draws it");
}

fn call_tokens(turns: &[RenderedTurn]) -> Vec<(String, Option<ToolTokens>)> {
    turns
        .iter()
        .filter_map(|t| match t {
            RenderedTurn::Assistant { blocks, .. } => Some(blocks),
            _ => None,
        })
        .flatten()
        .filter_map(|b| match b {
            RenderedBlock::ToolCall { id, context_tokens, .. } => Some((id.clone(), *context_tokens)),
            _ => None,
        })
        .collect()
}

/// A single-call step attributes its exact next-request delta; parallel calls in one API message split
/// their step delta proportionally as approximate; a call with no next request stays `None`.
#[test]
fn tool_calls_attribute_exact_and_parallel_step_deltas_across_splits() {
    let reply_with_msg = |n: u8, p: u8, mid: &str, content: &str, [input, write, read]: [u64; 3]| {
        line(&format!(
            r#"{{"type":"assistant","uuid":"{}","parentUuid":{},"timestamp":"2026-09-18T10:00:{n:02}Z","message":{{"id":"{mid}","role":"assistant","model":"claude-opus-5","content":[{content}],"usage":{{"input_tokens":{input},"output_tokens":7,"cache_creation_input_tokens":{write},"cache_read_input_tokens":{read}}}}}}}"#,
            id(n),
            parent(Some(p))
        ))
    };
    let result_text = |n: u8, p: u8, cid: &str, body: &str| {
        line(&format!(
            r#"{{"type":"user","uuid":"{}","parentUuid":{},"timestamp":"2026-09-18T10:00:{n:02}Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"{cid}","content":"{body}"}}]}}}}"#,
            id(n),
            parent(Some(p))
        ))
    };
    let small = "x".repeat(980);
    let big = "y".repeat(2_980);
    let events = vec![
        user(1, None, "go"),
        reply_with_msg(2, 1, "msg_1", &call("c1"), [100, 0, 10_000]),
        result_text(3, 2, "c1", "short"),
        reply_with_msg(4, 3, "msg_2", &call("p1"), [100, 0, 14_200]),
        reply_with_msg(5, 4, "msg_2", &call("p2"), [100, 0, 14_200]),
        result_text(6, 5, "p1", &small),
        result_text(7, 6, "p2", &big),
        reply_with_msg(8, 7, "msg_3", &call("last"), [100, 0, 22_200]),
        result_text(9, 8, "last", "unfollowed"),
    ];
    let whole = render_session(&sess(events.clone()));
    let got = call_tokens(&whole.turns);
    assert_eq!(got[0], ("c1".into(), Some(ToolTokens { tokens: 4_200, exact: true })));
    assert_eq!(got[1].0, "p1");
    assert_eq!(got[2].0, "p2");
    let (t1, t2) = (got[1].1.unwrap(), got[2].1.unwrap());
    assert!(!t1.exact && !t2.exact);
    assert_eq!(t1.tokens + t2.tokens, 8_000);
    assert!(t2.tokens > t1.tokens * 2, "larger result takes the larger share: {t1:?} vs {t2:?}");
    assert_eq!(got[3], ("last".into(), None), "no next request means UI falls back to estimate");

    // Splitting mid-message (between p1 and p2) still matches the whole render.
    let opened = sess(events[..4].to_vec());
    let mut shown = render_session(&opened).turns;
    let mut seam = tail_seam(&opened, &render_session(&opened));
    let rest = render_appended(&events[4..], &mut seam).expect("carries on");
    let results = tool_result_updates(&events[4..]);
    for t in &mut shown {
        if let RenderedTurn::Assistant { blocks, .. } = t {
            for b in blocks {
                if let RenderedBlock::ToolCall { id, result: slot @ None, .. } = b {
                    if let Some(u) = results.iter().find(|u| &u.tool_use_id == id) {
                        *slot = Some(ToolCallResult {
                            text: u.text.clone(),
                            is_error: u.is_error,
                            images: u.images.clone(),
                            file_changes: u.file_changes.clone().map(Box::new),
                        });
                    }
                }
            }
        }
    }
    for t in rest {
        push_turn(&mut shown, t);
    }
    assert_eq!(call_tokens(&shown), got, "split mid-parallel-message matches whole render");
}

#[test]
fn merged_assistant_messages_preserve_per_block_timestamps() {
    let at = |n: u8, p: u8, ts: &str, content: &str| {
        line(&format!(
            r#"{{"type":"assistant","uuid":"{}","parentUuid":{},"timestamp":"{ts}","message":{{"id":"msg_{n}","role":"assistant","model":"claude-opus-5","content":[{content}]}}}}"#,
            id(n),
            parent(Some(p))
        ))
    };
    let events = vec![
        user(1, None, "go"),
        at(2, 1, "2026-09-18T10:00:05Z", &call("c1")),
        result(3, 2, "c1"),
        at(4, 3, "2026-09-18T10:04:12Z", &text("done")),
    ];
    let r = render_session(&sess(events));
    let RenderedTurn::Assistant { blocks, block_times, .. } = &r.turns[1] else { panic!() };
    assert_eq!(blocks.len(), 2);
    let iso: Vec<String> = block_times.iter().map(|t| t.unwrap().to_rfc3339()).collect();
    assert_eq!(iso, ["2026-09-18T10:00:05+00:00", "2026-09-18T10:04:12+00:00"]);
}
