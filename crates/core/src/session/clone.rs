//! Copy-on-edit fork of a Claude Code session: copy the source file's lines UP
//! TO the fork point in FILE order, byte-for-byte, and change only what session
//! identity requires. Nothing is flattened, dropped, trimmed, or re-uuid'd, so
//! the copy carries exactly the history the source had at that point.
//!
//! Deviations from a literal byte copy, and why each is unavoidable:
//!
//! 1. **`sessionId`** is rewritten on every line that has one. It is
//!    denormalized onto each line, and two files claiming one id would make
//!    `claude --resume <id>` ambiguous. This is what forces a parse-and-rewrite
//!    pass at all.
//! 2. **`forkedFrom`** is stamped on one line, the last copied line a
//!    transcript turn draws, naming the line the caller cut at — enough for
//!    [`summary`](super::summary) to resolve both the source session (first
//!    occurrence) and the branch point (last occurrence), and for the copy's
//!    origin row to sit under that turn. It is needed because uuid-overlap
//!    lineage inference explicitly rejects a candidate sharing the descendant's
//!    head, and a prefix copy always shares its source's head.
//! 3. A fresh **`last-prompt`** trailer is appended so the copy's leaf
//!    resolves against itself.
//! 4. A **synthesized `tool_result`** is appended ONLY when the copy would
//!    otherwise end on an unanswered `tool_use`. Mid-conversation the source
//!    already tolerates such a call, but as the FINAL message the API rejects
//!    it, so the copy would not resume at all.
//!
//! Timestamps are deliberately NOT backfilled: nothing here synthesizes a
//! message line out of thin air, so a null timestamp in the copy means the
//! source had one — in which case the source is equally undiscoverable.

use std::path::Path;

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::event::Event;
use super::local_command;
use super::raw::RawLine;
use super::summary::prompt_of;
use crate::store::paths;

/// A problem a fork found and repaired, which the result banner lists.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Violation {
    pub kind: String,
    pub detail: String,
}

/// The session a fork wrote, for either CLI.
#[derive(Debug, Clone, Serialize)]
pub struct CommitResult {
    pub new_session_id: String,
    pub new_path: String,
    pub repairs: Vec<Violation>,
    pub provider: crate::store::Provider,
}

#[derive(Debug, Clone)]
pub struct CloneOpts {
    /// Target project cwd — decides which project dir the copy lands in.
    pub target_cwd: String,
}

/// Whether `l` is a user line carrying nothing but `tool_result` blocks — the
/// machinery line claude appends when a tool finishes.
fn is_pure_tool_result(l: &RawLine) -> bool {
    if l.kind != "user" {
        return false;
    }
    match l.value.pointer("/message/content").and_then(Value::as_array) {
        Some(blocks) if !blocks.is_empty() => blocks
            .iter()
            .all(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")),
        _ => false,
    }
}

fn tool_use_ids(v: &Value) -> Vec<String> {
    v.pointer("/message/content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
                .filter_map(|b| b.get("id").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The `tool_use` ids still awaiting a result at the END of `values`.
///
/// Groups lines by `message.id`: claude writes each content block of ONE assistant
/// message as its own line, so a line sharing the previous line's id continues
/// that message rather than abandoning its calls. Only the trailing open set
/// matters here — an unanswered call in the middle is something the source
/// already carries, and copying it changes nothing.
fn trailing_unanswered(values: &[&Value]) -> Vec<String> {
    let mut open: Vec<String> = Vec::new();
    let mut open_msg: Option<String> = None;
    for v in values {
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "assistant" => {
                let msg_id = v.pointer("/message/id").and_then(Value::as_str).map(str::to_string);
                if !(msg_id.is_some() && msg_id == open_msg) {
                    open.clear();
                }
                open.extend(tool_use_ids(v));
                open_msg = msg_id;
            }
            "user" => {
                if let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) {
                    for b in blocks {
                        if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                            if let Some(id) = b.get("tool_use_id").and_then(Value::as_str) {
                                open.retain(|o| o != id);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    open
}

/// Last line to copy: `cut`'s own index, extended over the rest of its turn
/// (a command's output and skill body, a call's `tool_result` lines).
fn cut_index(lines: &[RawLine], cut: Uuid) -> Option<usize> {
    let mut idx = lines.iter().position(|l| l.uuid == Some(cut))?;
    let at = &lines[idx].value;
    if local_command::echoed(at).is_some() || local_command::follows_command(at) || prints_under(lines, idx) {
        idx = command_end(lines, idx);
    }
    while idx + 1 < lines.len() && is_pure_tool_result(&lines[idx + 1]) {
        idx += 1;
    }
    Some(idx)
}

/// Whether the next line hangs under `idx` and is a local command's output: a TUI forked skill's bare `/name args` line.
fn prints_under(lines: &[RawLine], idx: usize) -> bool {
    lines[idx + 1..].iter().find(|l| l.uuid.is_some()).is_some_and(|n| {
        n.parent == lines[idx].uuid && local_command::raw_text(&n.value).is_some_and(|t| local_command::output(&t).is_some())
    })
}

/// The last line of the command at `idx`: each later line that hangs under the
/// one before it and belongs to the command joins it.
fn command_end(lines: &[RawLine], mut idx: usize) -> usize {
    let mut tip = lines[idx].uuid;
    for (j, l) in lines.iter().enumerate().skip(idx + 1) {
        if l.uuid.is_none() {
            continue;
        }
        if l.parent != tip || !local_command::follows_command(&l.value) {
            break;
        }
        (idx, tip) = (j, l.uuid);
    }
    idx
}

/// Whether line `l` is one a transcript turn draws: the summary takes the stamped line as the copy's fork boundary,
/// where its origin row goes. A meta line (a skill body) belongs to no row.
fn drawn(l: &RawLine) -> bool {
    match l.kind.as_str() {
        "user" | "assistant" => !l.value.get("isMeta").and_then(Value::as_bool).unwrap_or(false),
        "system" => l.value.get("subtype").and_then(Value::as_str) == Some("local_command"),
        _ => false,
    }
}

/// Copy `lines[..=cut]` (file order) as a new session. See the module docs for
/// exactly what is and is not preserved. Never touches any existing file.
pub fn clone_prefix(
    root: &Path,
    lines: &[RawLine],
    cut: Uuid,
    opts: &CloneOpts,
) -> Result<CommitResult> {
    let Some(idx) = cut_index(lines, cut) else {
        bail!("fork point {cut} not found in session");
    };
    let slice = &lines[..=idx];
    let new_session = Uuid::new_v4();
    let source_session = slice
        .iter()
        .find_map(|l| l.value.get("sessionId").and_then(Value::as_str))
        .map(str::to_string);

    let branch_at = slice.iter().rposition(drawn);

    let mut values: Vec<Value> = slice.iter().map(|l| l.value.clone()).collect();
    for (i, v) in values.iter_mut().enumerate() {
        let Some(obj) = v.as_object_mut() else { continue };
        if obj.contains_key("sessionId") {
            obj.insert("sessionId".into(), Value::String(new_session.to_string()));
        }
        if Some(i) == branch_at {
            if let Some(src) = &source_session {
                let mut ff = serde_json::Map::new();
                ff.insert("sessionId".into(), Value::String(src.clone()));
                ff.insert("messageUuid".into(), Value::String(cut.to_string()));
                obj.insert("forkedFrom".into(), Value::Object(ff));
            }
        }
    }

    let mut out_lines: Vec<String> = values.iter().map(Value::to_string).collect();

    // Close a trailing tool call so the copy is resumable (see module docs).
    let msgs: Vec<&Value> = values
        .iter()
        .filter(|v| matches!(v.get("type").and_then(Value::as_str), Some("user") | Some("assistant")))
        .collect();
    let unanswered = trailing_unanswered(&msgs);
    let mut leaf = slice.iter().rev().find_map(|l| l.uuid);
    if !unanswered.is_empty() {
        let blocks: Vec<Value> = unanswered
            .iter()
            .map(|id| {
                json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": "[tool did not finish before this fork point]",
                    "is_error": false
                })
            })
            .collect();
        let synth_uuid = Uuid::new_v4();
        let last = slice.last();
        let mut synth = json!({
            "type": "user",
            "uuid": synth_uuid.to_string(),
            "parentUuid": leaf.map(|u| Value::String(u.to_string())).unwrap_or(Value::Null),
            "sessionId": new_session.to_string(),
            "message": { "role": "user", "content": blocks },
        });
        // Carry the neighbouring line's timestamp/cwd so the synthesized line
        // can't be the thing that makes the file undiscoverable.
        for key in ["timestamp", "cwd", "gitBranch"] {
            if let Some(val) = last.and_then(|l| l.value.get(key)).cloned() {
                synth[key] = val;
            }
        }
        out_lines.push(synth.to_string());
        leaf = Some(synth_uuid);
    }

    if let Some(leaf) = leaf {
        out_lines.push(
            json!({
                "type": "last-prompt",
                "leafUuid": leaf.to_string(),
                "lastPrompt": last_prompt(&values),
                "sessionId": new_session.to_string(),
            })
            .to_string(),
        );
    }

    let path = paths::session_file_path(root, &opts.target_cwd, new_session);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, out_lines.join("\n") + "\n")?;

    Ok(CommitResult {
        new_session_id: new_session.to_string(),
        new_path: path.to_string_lossy().into_owned(),
        // A verbatim copy repairs nothing; the synthesized closer (if any) is
        // reported so the UI can say why the file is not a literal copy.
        repairs: unanswered
            .into_iter()
            .map(|detail| Violation { kind: "closed_trailing_tool_use".into(), detail })
            .collect(),
        provider: crate::store::Provider::Claude,
    })
}

/// The copy's last prompt, read the way [`summary`](super::summary) reads one so the two cannot disagree.
fn last_prompt(values: &[Value]) -> String {
    values
        .iter()
        .rev()
        .filter_map(|v| serde_json::from_value::<Event>(v.clone()).ok())
        .find_map(|ev| prompt_of(&ev))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::raw::read_raw;

    fn write_tmp(name: &str, body: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("cm-clone-{}-{}.jsonl", name, std::process::id()));
        std::fs::write(&p, body).unwrap();
        p
    }

    fn tmp_root(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("cm-clone-root-{}-{}", name, std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    const A: &str = "00000000-0000-0000-0000-0000000000a1";
    const B: &str = "00000000-0000-0000-0000-0000000000b2";
    const C: &str = "00000000-0000-0000-0000-0000000000c3";
    const D: &str = "00000000-0000-0000-0000-0000000000d4";

    fn opts() -> CloneOpts {
        CloneOpts { target_cwd: "/tmp/proj".into() }
    }

    /// Read back the lines a clone wrote.
    fn clone_to_lines(body: &str, cut: &str, tag: &str) -> Vec<RawLine> {
        let src = write_tmp(tag, body);
        let root = tmp_root(tag);
        let lines = read_raw(&src).unwrap();
        let res = clone_prefix(&root, &lines, cut.parse().unwrap(), &opts()).unwrap();
        let out = read_raw(std::path::Path::new(&res.new_path)).unwrap();
        std::fs::remove_file(&src).ok();
        std::fs::remove_dir_all(&root).ok();
        out
    }

    #[test]
    fn clone_keeps_uuids_parents_and_off_path_lines() {
        // b2 is an ABANDONED branch (c3 also parents to a1). A verbatim copy keeps
        // it, exactly as the source had it, and keeps
        // every uuid/parentUuid untouched.
        let body = format!(
            concat!(
                r#"{{"type":"user","uuid":"{a}","parentUuid":null,"sessionId":"OLD","cwd":"/tmp/proj","timestamp":"2026-01-01T00:00:00.000Z","message":{{"role":"user","content":"hi"}}}}"#, "\n",
                r#"{{"type":"assistant","uuid":"{b}","parentUuid":"{a}","sessionId":"OLD","timestamp":"2026-01-01T00:00:01.000Z","message":{{"id":"m1","role":"assistant","content":[{{"type":"text","text":"abandoned"}}]}}}}"#, "\n",
                r#"{{"type":"assistant","uuid":"{c}","parentUuid":"{a}","sessionId":"OLD","timestamp":"2026-01-01T00:00:02.000Z","message":{{"id":"m2","role":"assistant","content":[{{"type":"text","text":"kept"}}]}}}}"#, "\n",
            ),
            a = A, b = B, c = C
        );
        let out = clone_to_lines(&body, C, "keep");
        let uuids: Vec<String> =
            out.iter().filter_map(|l| l.uuid.map(|u| u.to_string())).collect();
        assert!(uuids.contains(&B.to_string()), "abandoned branch is preserved");
        assert_eq!(uuids[0], A, "uuids are NOT regenerated");
        let c_line = out.iter().find(|l| l.uuid == Some(C.parse().unwrap())).unwrap();
        assert_eq!(c_line.parent, Some(A.parse().unwrap()), "parent links untouched");
    }

    #[test]
    fn clone_rewrites_session_id_on_every_line() {
        let body = format!(
            concat!(
                r#"{{"type":"user","uuid":"{a}","parentUuid":null,"sessionId":"OLD","timestamp":"2026-01-01T00:00:00.000Z","message":{{"role":"user","content":"hi"}}}}"#, "\n",
                r#"{{"type":"assistant","uuid":"{b}","parentUuid":"{a}","sessionId":"OLD","timestamp":"2026-01-01T00:00:01.000Z","message":{{"id":"m1","role":"assistant","content":[{{"type":"text","text":"yo"}}]}}}}"#, "\n",
            ),
            a = A, b = B
        );
        let out = clone_to_lines(&body, B, "sid");
        let ids: std::collections::HashSet<&str> =
            out.iter().filter_map(|l| l.value.get("sessionId").and_then(Value::as_str)).collect();
        assert_eq!(ids.len(), 1, "one session id across the file");
        assert!(!ids.contains("OLD"), "the source's id must not survive");
    }

    #[test]
    fn clone_stops_at_the_cut_and_drops_nothing_before_it() {
        let body = format!(
            concat!(
                r#"{{"type":"user","uuid":"{a}","parentUuid":null,"sessionId":"OLD","timestamp":"2026-01-01T00:00:00.000Z","message":{{"role":"user","content":"hi"}}}}"#, "\n",
                r#"{{"type":"attachment","uuid":"{b}","parentUuid":"{a}","sessionId":"OLD"}}"#, "\n",
                r#"{{"type":"assistant","uuid":"{c}","parentUuid":"{b}","sessionId":"OLD","timestamp":"2026-01-01T00:00:02.000Z","message":{{"id":"m1","role":"assistant","content":[{{"type":"text","text":"cut here"}}]}}}}"#, "\n",
                r#"{{"type":"user","uuid":"{d}","parentUuid":"{c}","sessionId":"OLD","timestamp":"2026-01-01T00:00:03.000Z","message":{{"role":"user","content":"after"}}}}"#, "\n",
            ),
            a = A, b = B, c = C, d = D
        );
        let out = clone_to_lines(&body, C, "cut");
        let uuids: Vec<String> =
            out.iter().filter_map(|l| l.uuid.map(|u| u.to_string())).collect();
        assert!(uuids.contains(&B.to_string()), "attachment lines survive (commit drops them)");
        assert!(uuids.contains(&C.to_string()));
        assert!(!uuids.contains(&D.to_string()), "nothing after the cut");
    }

    #[test]
    fn clone_extends_the_cut_over_the_answering_tool_result() {
        // Cutting at the tool_use alone would end the copy on an unanswered
        // call; the result line immediately after it comes along.
        let body = format!(
            concat!(
                r#"{{"type":"user","uuid":"{a}","parentUuid":null,"sessionId":"OLD","timestamp":"2026-01-01T00:00:00.000Z","message":{{"role":"user","content":"run"}}}}"#, "\n",
                r#"{{"type":"assistant","uuid":"{b}","parentUuid":"{a}","sessionId":"OLD","timestamp":"2026-01-01T00:00:01.000Z","message":{{"id":"m1","role":"assistant","content":[{{"type":"tool_use","id":"T1","name":"Bash","input":{{}}}}]}}}}"#, "\n",
                r#"{{"type":"user","uuid":"{c}","parentUuid":"{b}","sessionId":"OLD","timestamp":"2026-01-01T00:00:02.000Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"T1","content":"ok"}}]}}}}"#, "\n",
                r#"{{"type":"user","uuid":"{d}","parentUuid":"{c}","sessionId":"OLD","timestamp":"2026-01-01T00:00:03.000Z","message":{{"role":"user","content":"next"}}}}"#, "\n",
            ),
            a = A, b = B, c = C, d = D
        );
        let out = clone_to_lines(&body, B, "pair");
        let uuids: Vec<String> =
            out.iter().filter_map(|l| l.uuid.map(|u| u.to_string())).collect();
        assert!(uuids.contains(&C.to_string()), "the answering tool_result is included");
        assert!(!uuids.contains(&D.to_string()), "but nothing beyond it");
    }

    #[test]
    fn clone_closes_a_tool_call_that_never_got_a_result() {
        // An interrupted tool: no result exists anywhere. Mid-conversation the
        // source tolerates it, but as the copy's FINAL message the API would
        // reject it — so one closer is synthesized and reported.
        let body = format!(
            concat!(
                r#"{{"type":"user","uuid":"{a}","parentUuid":null,"sessionId":"OLD","timestamp":"2026-01-01T00:00:00.000Z","message":{{"role":"user","content":"run"}}}}"#, "\n",
                r#"{{"type":"assistant","uuid":"{b}","parentUuid":"{a}","sessionId":"OLD","timestamp":"2026-01-01T00:00:01.000Z","message":{{"id":"m1","role":"assistant","content":[{{"type":"tool_use","id":"T1","name":"Bash","input":{{}}}}]}}}}"#, "\n",
            ),
            a = A, b = B
        );
        let src = write_tmp("orphan", &body);
        let root = tmp_root("orphan");
        let lines = read_raw(&src).unwrap();
        let res = clone_prefix(&root, &lines, B.parse().unwrap(), &opts()).unwrap();
        assert_eq!(res.repairs.len(), 1);
        assert_eq!(res.repairs[0].detail, "T1");
        let out = read_raw(std::path::Path::new(&res.new_path)).unwrap();
        let msgs: Vec<&Value> = out
            .iter()
            .filter(|l| l.kind == "user" || l.kind == "assistant")
            .map(|l| &l.value)
            .collect();
        assert!(trailing_unanswered(&msgs).is_empty(), "copy ends fully paired");
        let last = msgs.last().unwrap();
        assert!(last.get("timestamp").is_some(), "synthesized line carries a timestamp");
        std::fs::remove_file(&src).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn clone_records_provenance_on_the_branch_point() {
        let body = format!(
            concat!(
                r#"{{"type":"user","uuid":"{a}","parentUuid":null,"sessionId":"OLD","timestamp":"2026-01-01T00:00:00.000Z","message":{{"role":"user","content":"hi"}}}}"#, "\n",
                r#"{{"type":"assistant","uuid":"{b}","parentUuid":"{a}","sessionId":"OLD","timestamp":"2026-01-01T00:00:01.000Z","message":{{"id":"m1","role":"assistant","content":[{{"type":"text","text":"yo"}}]}}}}"#, "\n",
            ),
            a = A, b = B
        );
        let out = clone_to_lines(&body, B, "prov");
        let tagged: Vec<&RawLine> =
            out.iter().filter(|l| l.value.get("forkedFrom").is_some()).collect();
        assert_eq!(tagged.len(), 1, "provenance goes on the branch point only");
        assert_eq!(tagged[0].uuid, Some(B.parse().unwrap()));
        let ff = tagged[0].value.get("forkedFrom").unwrap();
        assert_eq!(ff.get("sessionId").and_then(Value::as_str), Some("OLD"));
        assert_eq!(ff.get("messageUuid").and_then(Value::as_str), Some(B));
    }

    #[test]
    fn a_fork_of_a_fork_summarizes_to_its_direct_parent() {
        use crate::session::{parse::parse_file, summary::summarize};
        use std::io::Write;
        let body = format!(
            concat!(
                r#"{{"type":"user","uuid":"{a}","parentUuid":null,"sessionId":"OLD","timestamp":"2026-01-01T00:00:00.000Z","message":{{"role":"user","content":"hi"}}}}"#, "\n",
                r#"{{"type":"assistant","uuid":"{b}","parentUuid":"{a}","sessionId":"OLD","timestamp":"2026-01-01T00:00:01.000Z","message":{{"id":"m1","role":"assistant","content":[{{"type":"text","text":"yo"}}]}}}}"#, "\n",
            ),
            a = A, b = B
        );
        let src = write_tmp("fof", &body);
        let root = tmp_root("fof");
        let fork_b = clone_prefix(&root, &read_raw(&src).unwrap(), B.parse().unwrap(), &opts()).unwrap();
        let b_path = std::path::Path::new(&fork_b.new_path);
        let added = format!(
            r#"{{"type":"user","uuid":"{c}","parentUuid":"{b}","sessionId":"{sid}","timestamp":"2026-01-01T00:00:02.000Z","message":{{"role":"user","content":"only in B"}}}}"#,
            c = C, b = B, sid = fork_b.new_session_id
        );
        let mut f = std::fs::OpenOptions::new().append(true).open(b_path).unwrap();
        writeln!(f, "{added}").unwrap();
        drop(f);

        let fork_c = clone_prefix(&root, &read_raw(b_path).unwrap(), C.parse().unwrap(), &opts()).unwrap();
        let c_path = std::path::PathBuf::from(&fork_c.new_path);
        let events = parse_file(&c_path).unwrap().events;
        let s = summarize(&events, fork_c.new_session_id.parse().unwrap(), c_path, "p".into(), std::time::UNIX_EPOCH);
        assert_eq!(s.forked_from.as_deref(), Some(fork_b.new_session_id.as_str()));
        assert_eq!(s.forked_from_message.as_deref(), Some(C));
        std::fs::remove_file(&src).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    const E: &str = "00000000-0000-0000-0000-0000000000e5";
    const ECHO: &str = "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>opus</command-args>";

    /// A session line of `kind` with `uuid` under `parent`, carrying `extra`.
    fn line(kind: &str, uuid: &str, parent: Option<&str>, extra: Value) -> String {
        let mut v = json!({ "type": kind, "uuid": uuid, "parentUuid": parent, "sessionId": "OLD", "timestamp": "2026-01-01T00:00:00.000Z" });
        if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
            o.extend(e);
        }
        v.to_string()
    }

    fn said(text: &str) -> Value {
        json!({ "message": { "role": "user", "content": text } })
    }

    fn uuids_of(out: &[RawLine]) -> Vec<String> {
        out.iter().filter_map(|l| l.uuid.map(|u| u.to_string())).collect()
    }

    #[test]
    fn a_commands_fork_takes_its_echo_alone_when_nothing_follows_it() {
        let body = [
            line("user", A, None, said("hi")),
            line("user", B, Some(A), said(ECHO)),
            line("user", C, Some(B), said("next")),
        ]
        .join("\n");
        assert_eq!(uuids_of(&clone_to_lines(&body, B, "echo")), [A, B]);
    }

    #[test]
    fn a_commands_fork_takes_what_it_printed_and_stops_before_the_next_prompt() {
        let printed = said("<local-command-stdout>Set model to opus</local-command-stdout>");
        let body = [
            line("user", A, None, said("hi")),
            line("user", B, Some(A), said(ECHO)),
            line("user", C, Some(B), printed),
            r#"{"type":"file-history-snapshot","messageId":"x"}"#.to_owned(),
            line("user", D, Some(C), said("next")),
        ]
        .join("\n");
        for cut in [B, C] {
            let out = clone_to_lines(&body, cut, &format!("printed-{cut}"));
            assert_eq!(uuids_of(&out), [A, B, C], "cut at {cut}");
            let ff = out.iter().rev().find_map(|l| l.value.get("forkedFrom")).unwrap();
            assert_eq!(ff.get("messageUuid").and_then(Value::as_str), Some(cut), "the branch point is the cut asked for");
        }
    }

    #[test]
    fn a_commands_fork_takes_its_skill_body_but_not_the_reply_after_it() {
        let skill = json!({ "isMeta": true, "message": { "role": "user", "content": [{ "type": "text", "text": "Base directory for this skill: /s" }] } });
        let reply = json!({ "message": { "id": "m1", "role": "assistant", "content": [{ "type": "text", "text": "on it" }] } });
        let body = [
            line("user", A, None, said(ECHO)),
            line("user", B, Some(A), skill),
            line("attachment", C, Some(B), json!({})),
            line("assistant", D, Some(C), reply),
        ]
        .join("\n");
        let out = clone_to_lines(&body, A, "skill");
        assert_eq!(uuids_of(&out), [A, B]);
        let trailer = out.last().unwrap();
        assert_eq!(trailer.value.get("lastPrompt").and_then(Value::as_str), Some("/model opus"), "not the skill body");
    }

    #[test]
    fn a_local_command_lines_fork_stops_before_the_caveat_heading_the_next_command() {
        let caveat = json!({ "isMeta": true, "message": { "role": "user", "content": "<local-command-caveat>Caveat</local-command-caveat>" } });
        let body = [
            line("user", A, None, said("hi")),
            line("system", B, Some(A), local(FOCUS)),
            line("system", C, Some(B), local("<local-command-stdout>Focus view needs the fullscreen renderer.</local-command-stdout>")),
            line("user", D, Some(C), caveat),
            line("user", E, Some(D), said(ECHO)),
        ]
        .join("\n");
        let out = clone_to_lines(&body, B, "local");
        assert_eq!(uuids_of(&out), [A, B, C]);
        let tagged: Vec<&RawLine> = out.iter().filter(|l| l.value.get("forkedFrom").is_some()).collect();
        assert_eq!(tagged.len(), 1);
        assert_eq!(tagged[0].uuid, Some(C.parse().unwrap()), "the command's last drawn line carries the stamp");
        assert_eq!(tagged[0].value.pointer("/forkedFrom/messageUuid").and_then(Value::as_str), Some(B), "naming the command's line");
    }

    /// The parent, branch point and boundary the summary reads off a fork of `body` cut at `cut`.
    fn fork_summary(body: &str, cut: &str, tag: &str) -> (Option<String>, Option<String>, Option<String>) {
        use crate::session::{parse::parse_file, summary::summarize};
        let src = write_tmp(tag, body);
        let root = tmp_root(tag);
        let res = clone_prefix(&root, &read_raw(&src).unwrap(), cut.parse().unwrap(), &opts()).unwrap();
        let path = std::path::PathBuf::from(&res.new_path);
        let events = parse_file(&path).unwrap().events;
        let s = summarize(&events, res.new_session_id.parse().unwrap(), path, "p".into(), std::time::UNIX_EPOCH);
        std::fs::remove_file(&src).ok();
        std::fs::remove_dir_all(&root).ok();
        (s.forked_from, s.forked_from_message, s.fork_boundary)
    }

    fn local(content: &str) -> Value {
        json!({ "subtype": "local_command", "content": content })
    }

    const FOCUS: &str = "<command-name>/focus</command-name>\n<command-message>focus</command-message>\n<command-args></command-args>";

    #[test]
    fn a_skill_fork_bounds_at_its_echo_not_the_meta_body_no_row_draws() {
        let skill = json!({ "isMeta": true, "message": { "role": "user", "content": "Base directory for this skill: /s" } });
        let body = [line("user", A, None, said("hi")), line("user", B, Some(A), said(ECHO)), line("user", C, Some(B), skill)].join("\n");
        let parent = Some("OLD".to_owned());
        assert_eq!(fork_summary(&body, B, "sum-skill"), (parent, Some(B.to_owned()), Some(B.to_owned())));
    }

    #[test]
    fn a_tui_commands_fork_bounds_at_its_printed_line_past_the_reply_before_it() {
        let reply = json!({ "message": { "id": "m1", "role": "assistant", "content": [{ "type": "text", "text": "ready" }] } });
        let shown = json!({ "isMeta": true, "message": { "role": "user", "content": "## Context Usage" } });
        let body = [
            line("user", A, None, said("hi")),
            line("assistant", B, Some(A), reply),
            line("system", C, Some(B), local(FOCUS)),
            line("system", D, Some(C), local("<local-command-stdout>Focus</local-command-stdout>")),
            line("user", E, Some(D), shown),
        ]
        .join("\n");
        let parent = Some("OLD".to_owned());
        assert_eq!(fork_summary(&body, C, "sum-tui"), (parent, Some(C.to_owned()), Some(D.to_owned())));
    }

    #[test]
    fn a_forked_skill_launchs_fork_takes_its_status_line() {
        let launch = local("<local-command-stdout>Running in the background as @code-review</local-command-stdout>\n<forked-skill-launch>{\"agentId\":\"a1\"}</forked-skill-launch>");
        let body = [
            line("user", A, None, said("hi")),
            line("user", B, Some(A), said("/code-review high x")),
            line("system", C, Some(B), launch),
            line("user", D, Some(C), said("next")),
        ]
        .join("\n");
        assert_eq!(uuids_of(&clone_to_lines(&body, B, "launch")), [A, B, C]);
        let parent = Some("OLD".to_owned());
        assert_eq!(fork_summary(&body, B, "sum-launch"), (parent, Some(B.to_owned()), Some(C.to_owned())));
    }

    #[test]
    fn a_fork_of_only_local_command_lines_is_still_stamped() {
        let body = [
            line("system", A, None, local(FOCUS)),
            line("system", B, Some(A), local("<local-command-stdout>Focus</local-command-stdout>")),
        ]
        .join("\n");
        let parent = Some("OLD".to_owned());
        assert_eq!(fork_summary(&body, A, "sum-system"), (parent, Some(A.to_owned()), Some(B.to_owned())));
    }

    #[test]
    fn a_prompts_fork_does_not_take_the_meta_line_under_it() {
        let meta = json!({ "isMeta": true, "message": { "role": "user", "content": "[Image: source: /tmp/a.png]" } });
        let body = [line("user", A, None, said("look")), line("user", B, Some(A), meta)].join("\n");
        assert_eq!(uuids_of(&clone_to_lines(&body, A, "prompt-meta")), [A]);
    }

    #[test]
    fn the_last_prompt_skips_lines_that_are_not_prompts() {
        let not_prompts = [
            json!({ "type": "user", "message": { "role": "user", "content": "<bash-stdout>ok</bash-stdout><bash-stderr></bash-stderr>" } }),
            json!({ "type": "user", "isSidechain": true, "message": { "role": "user", "content": "subagent prompt" } }),
            json!({ "type": "user", "isCompactSummary": true, "message": { "role": "user", "content": "This session is being continued" } }),
            json!({ "type": "user", "message": { "role": "user", "content": "<local-command-stdout>Set model</local-command-stdout>" } }),
            json!({ "type": "user", "isMeta": true, "message": { "role": "user", "content": "Base directory for this skill" } }),
        ];
        for line in not_prompts {
            let values = [json!({ "type": "user", "message": { "role": "user", "content": "first question" } }), line.clone()];
            assert_eq!(last_prompt(&values), "first question", "for {line}");
        }
    }

    #[test]
    fn the_last_prompt_keeps_a_prompt_that_quotes_bash_tags() {
        let quoted = "Explain <bash-stderr>permission denied</bash-stderr>";
        let values = [json!({ "type": "user", "message": { "role": "user", "content": quoted } })];
        assert_eq!(last_prompt(&values), quoted);
    }

    #[test]
    fn the_last_prompt_names_a_command_as_its_slash_form() {
        let values = [json!({ "type": "user", "message": { "role": "user", "content": ECHO } })];
        assert_eq!(last_prompt(&values), "/model opus");
    }

    #[test]
    fn clone_rejects_an_unknown_cut() {
        let body = format!(
            r#"{{"type":"user","uuid":"{a}","parentUuid":null,"sessionId":"OLD","message":{{"role":"user","content":"hi"}}}}"#,
            a = A
        );
        let src = write_tmp("unknown", &format!("{body}\n"));
        let root = tmp_root("unknown");
        let lines = read_raw(&src).unwrap();
        assert!(clone_prefix(&root, &lines, D.parse().unwrap(), &opts()).is_err());
        std::fs::remove_file(&src).ok();
        std::fs::remove_dir_all(&root).ok();
    }
}
