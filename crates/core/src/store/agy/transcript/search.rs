use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;

use uuid::Uuid;

use super::super::{agy_step_uuid, tool_name, user_text, SessionFiles, StepKind, StepLine};
use super::{load, render};
use crate::session::display::tool_input_summary;
use crate::session::render::{RenderedBlock, RenderedTurn};
use crate::store::{
    one_line_truncated, pick_tool, snippet_excerpts, tool_line, BranchSnippet, Hits, MessageFilters, MessageHit,
    MessagePreview, SearchFile, ToolPreview,
};

/// What a turn says, for search and previews: who said it, its texts, its calls, its reasoning.
struct Said<'a> {
    role: &'static str,
    texts: Vec<&'a str>,
    tools: Vec<ToolPreview>,
    thinking: Option<&'a str>,
}

fn said(turn: &RenderedTurn) -> Option<Said<'_>> {
    Some(match turn {
        RenderedTurn::User { text, .. } => Said { role: "user", texts: vec![text.as_str()], tools: Vec::new(), thinking: None },
        RenderedTurn::Command { command, .. } => Said { role: "user", texts: vec![command.as_str()], tools: Vec::new(), thinking: None },
        RenderedTurn::Assistant { blocks, .. } => {
            let mut s = Said { role: "assistant", texts: Vec::new(), tools: Vec::new(), thinking: None };
            for block in blocks {
                match block {
                    RenderedBlock::Text { text } if !text.trim().is_empty() => s.texts.push(text),
                    RenderedBlock::ThinkingSummary { text } | RenderedBlock::Narration { text } if s.thinking.is_none() => {
                        s.thinking = Some(text)
                    }
                    RenderedBlock::ToolCall { name, input_summary, .. } => {
                        s.tools.push(ToolPreview { name: name.clone(), summary: input_summary.clone() })
                    }
                    _ => {}
                }
            }
            s
        }
        _ => return None,
    })
}

/// Apply the message filters to one message. `whole_turn` is the bookmarked path, where a message
/// with nothing to quote is still a result: the bookmark has to show up.
fn hit(
    session_id: Uuid,
    uuid: Uuid,
    ts: Option<i64>,
    said: &Said<'_>,
    query_lower: &str,
    f: &MessageFilters,
    whole_turn: bool,
) -> Option<MessageHit> {
    if f.role.as_deref().is_some_and(|want| want != said.role) {
        return None;
    }
    if f.after.is_some_and(|after| ts.is_none_or(|x| x < after)) || f.before.is_some_and(|before| ts.is_none_or(|x| x >= before)) {
        return None;
    }
    if let Some(tool) = &f.tool {
        if !said.tools.iter().any(|t| t.name.eq_ignore_ascii_case(tool)) {
            return None;
        }
    }
    if f.has_link && !said.texts.iter().any(|t| t.contains("http://") || t.contains("https://")) {
        return None;
    }
    let ((snippet, match_count), tool) = if query_lower.is_empty() {
        match said.texts.first().copied().or(said.thinking.filter(|_| whole_turn)) {
            Some(text) => (snippet_excerpts(text, ""), None),
            None => match pick_tool(&said.tools, f.tool.as_deref()) {
                Some(call) => ((tool_line(call), 0), Some(call.clone())),
                None if whole_turn => (("(no text)".to_string(), 0), None),
                None => return None,
            },
        }
    } else if said.texts.iter().any(|t| t.to_lowercase().contains(query_lower)) {
        (snippet_excerpts(&said.texts.join("\n"), query_lower), None)
    } else {
        return None;
    };
    Some(MessageHit { session_id, uuid: Some(uuid), role: said.role.to_string(), ts, snippet, match_count, tool })
}

/// Global find over one session's export, a line at a time; `false` once the page is full.
/// The database is never opened: a step's text is all the search reads.
pub(crate) fn search_lines(sf: &SearchFile, f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    let Some(files) = SessionFiles::from_db(&sf.path) else { return true };
    let Ok(file) = std::fs::File::open(files.transcript()) else { return true };
    // JSON escapes these, so a query holding one never appears verbatim in a raw line.
    let prefilter = !query_lower.is_empty() && !query_lower.chars().any(|c| c == '"' || c == '\\' || c.is_control());
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { continue };
        if prefilter && !line.to_lowercase().contains(query_lower) {
            continue;
        }
        let Ok(step) = serde_json::from_str::<StepLine>(&line) else { continue };
        let said = match step.step_kind() {
            StepKind::UserInput => {
                let text = user_text(&step.content);
                if text.is_empty() {
                    continue;
                }
                Said { role: "user", texts: vec![text], tools: Vec::new(), thinking: None }
            }
            StepKind::Planner => Said {
                role: "assistant",
                texts: Some(step.content.as_str()).filter(|c| !c.trim().is_empty()).into_iter().collect(),
                tools: step
                    .tool_calls
                    .iter()
                    .map(|c| {
                        let name = tool_name(&c.name);
                        ToolPreview { name: name.to_string(), summary: tool_input_summary(name, &c.args) }
                    })
                    .collect(),
                thinking: None,
            },
            _ => continue,
        };
        let ts = step.created_at.map(|t| t.timestamp());
        let Some(found) = hit(sf.session_id, agy_step_uuid(files.id, step.step_index), ts, &said, query_lower, f, false) else {
            continue;
        };
        if !hits.push(found) {
            return false;
        }
    }
    true
}

/// Global find restricted to `only` (the session's bookmarks), over rendered turns: a bookmark
/// names any step of a merged reply, and the reply as a whole is what it shows.
pub(crate) fn search_turns(sf: &SearchFile, only: &[Uuid], f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    let Ok(loaded) = load(&sf.path) else { return true };
    let rendered = render(&loaded, String::new(), false);
    for turn in &rendered.turns {
        let Some(uuid) = turn.uuids().iter().filter_map(|u| Uuid::parse_str(u).ok()).find(|u| only.contains(u)) else {
            continue;
        };
        let Some(said) = said(turn) else { continue };
        let ts = turn.timestamp().map(|t| t.timestamp());
        let Some(found) = hit(sf.session_id, uuid, ts, &said, query_lower, f, true) else { continue };
        if !hits.push(found) {
            return false;
        }
    }
    true
}

/// A turn's one-line label: its text, else its reasoning, else the first call it made.
fn label(turn: &RenderedTurn) -> Option<(String, Option<ToolPreview>)> {
    if let RenderedTurn::TaskNotification { summary, .. } = turn {
        return Some((summary.clone(), None));
    }
    let said = said(turn)?;
    if let Some(text) = said.texts.first().copied().or(said.thinking) {
        return Some((text.to_string(), None));
    }
    let call = said.tools.first()?;
    Some((tool_line(call), Some(call.clone())))
}

/// Previews of the turns holding `wanted`, each keyed by the uuid that was asked for.
pub(crate) fn previews(db_path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, (MessagePreview, bool)> {
    let mut out = HashMap::new();
    let Ok(loaded) = load(db_path) else { return out };
    let rendered = render(&loaded, String::new(), false);
    for turn in &rendered.turns {
        let asked: Vec<Uuid> =
            turn.uuids().iter().filter_map(|u| Uuid::parse_str(u).ok()).filter(|u| wanted.contains(u)).collect();
        if asked.is_empty() {
            continue;
        }
        let Some((text, tool)) = label(turn) else { continue };
        let snippet = one_line_truncated(&text, 60);
        if snippet.is_empty() {
            continue;
        }
        let shown = matches!(turn, RenderedTurn::User { .. } | RenderedTurn::Assistant { .. } | RenderedTurn::Command { .. });
        for uuid in asked {
            let preview = MessagePreview { snippet: snippet.clone(), ts: turn.timestamp(), tool: tool.clone() };
            out.entry(uuid).or_insert((preview, shown));
        }
    }
    out
}

/// Labels for fork points in this session, and whether its transcript shows each.
pub(crate) fn branch_snippets(db_path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, BranchSnippet> {
    previews(db_path, wanted)
        .into_iter()
        .map(|(uuid, (p, on_path))| (uuid, BranchSnippet { snippet: p.snippet, on_path }))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::store::agy::testkit::*;
    use super::*;
    use serde_json::json;

    fn files_of(s: &mut Fixture) -> SearchFile {
        SearchFile { path: s.write().db, session_id: s.cid, only_uuids: None }
    }

    fn search(sf: &SearchFile, f: MessageFilters) -> Vec<MessageHit> {
        crate::store::search_messages(std::slice::from_ref(sf), &MessageFilters { limit: 10, ..f }).0
    }

    #[test]
    fn search_reads_prompts_and_replies_but_not_tool_output() {
        let root = temp_root("search");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("find the needle please")
            .planner("", &[("default_api:run_command", json!({ "CommandLine": "grep needle" }))])
            .result("needle in the output")
            .planner("The needle is in a.rs, see https://example.com/a", &[])
            .user_raw("<USER_SETTINGS_CHANGE>\nneedle setting\n</USER_SETTINGS_CHANGE>");
        let sf = files_of(&mut s);

        let hits = search(&sf, MessageFilters { text: "NEEDLE".into(), ..Default::default() });
        assert_eq!(hits.iter().map(|h| (h.role.as_str(), h.uuid.unwrap())).collect::<Vec<_>>(), vec![
            ("user", agy_step_uuid(s.cid, 0)),
            ("assistant", agy_step_uuid(s.cid, 3)),
        ]);
        assert_eq!(hits[0].snippet, "find the needle please", "the prompt without its envelope");
        assert_eq!(hits[0].ts, Some(s.created_at(0).timestamp()));

        let by_tool = search(&sf, MessageFilters { tool: Some("RUN_COMMAND".into()), ..Default::default() });
        assert_eq!(by_tool.len(), 1);
        assert_eq!(by_tool[0].uuid, Some(agy_step_uuid(s.cid, 1)));
        assert_eq!(by_tool[0].tool.as_ref().map(|t| t.name.as_str()), Some("run_command"), "matched and shown without the api prefix");

        let linked = search(&sf, MessageFilters { has_link: true, ..Default::default() });
        assert_eq!(linked.iter().map(|h| h.uuid.unwrap()).collect::<Vec<_>>(), vec![agy_step_uuid(s.cid, 3)]);
        assert_eq!(search(&sf, MessageFilters { text: "needle".into(), role: Some("user".into()), ..Default::default() }).len(), 1);
        let before = s.created_at(1).timestamp();
        assert_eq!(search(&sf, MessageFilters { text: "needle".into(), before: Some(before), ..Default::default() }).len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_query_json_would_escape_still_matches() {
        let root = temp_root("search-escape");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("say \"hello\" to C:\\temp\nplease");
        let sf = files_of(&mut s);
        for query in ["\"hello\"", "c:\\temp", "temp\nplease"] {
            assert_eq!(search(&sf, MessageFilters { text: query.into(), ..Default::default() }).len(), 1, "{query:?}");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_bookmark_on_any_step_of_a_reply_finds_the_reply() {
        let root = temp_root("search-bookmark");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("", &[("read_file", json!({ "Path": "/work/app/a.rs" }))]).result("contents").planner("All done here.", &[]);
        let mut sf = files_of(&mut s);
        // Step 2 is the result step: no text of its own, merged into the reply.
        let result_step = agy_step_uuid(s.cid, 2);
        sf.only_uuids = Some(vec![result_step]);
        let hits = search(&sf, MessageFilters::default());
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].uuid, hits[0].snippet.as_str()), (Some(result_step), "All done here."));
        assert_eq!(search(&sf, MessageFilters { text: "done".into(), ..Default::default() }).len(), 1);
        assert_eq!(search(&sf, MessageFilters { text: "absent".into(), ..Default::default() }).len(), 0);

        let wanted: HashSet<Uuid> = [result_step, agy_step_uuid(s.cid, 0)].into();
        let previews = crate::store::message_previews(&sf.path, &wanted);
        assert_eq!(previews[&result_step].snippet, "All done here.");
        assert_eq!(previews[&agy_step_uuid(s.cid, 0)].snippet, "go");
        assert_eq!(previews[&result_step].ts, Some(s.exported_at(1)));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_reply_of_calls_alone_previews_its_first_call() {
        let root = temp_root("preview-tool");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("", &[("read_file", json!({ "Path": "/work/app/a.rs" }))]).result("contents");
        let db = s.write().db;
        let wanted: HashSet<Uuid> = [agy_step_uuid(s.cid, 2)].into();
        let branch = crate::store::branch_snippets(&db, &wanted);
        let snippet = &branch[&agy_step_uuid(s.cid, 2)];
        assert!(snippet.snippet.starts_with("read_file"), "{:?}", snippet.snippet);
        assert!(snippet.on_path);
        let preview = &crate::store::message_previews(&db, &wanted)[&agy_step_uuid(s.cid, 2)];
        assert_eq!(preview.tool.as_ref().map(|t| t.name.as_str()), Some("read_file"));
        std::fs::remove_dir_all(&root).ok();
    }
}
