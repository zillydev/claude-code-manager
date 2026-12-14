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
