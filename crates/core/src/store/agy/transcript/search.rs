use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Deserialize;
use uuid::Uuid;

use super::super::payload::read_missing;
use super::super::{agy_step_uuid, open_db_ro, stat, tool_name, user_text, SessionFiles, Stat, StepKind, StepLine};
use super::{load, render};
use crate::session::display::tool_input_summary;
use crate::store::turn_find::{self, hit, Said};
use crate::store::watcher::DbStamp;
use crate::store::{BranchSnippet, Hits, MessageFilters, MessagePreview, SearchFile, ToolPreview};

/// Global find over one session's export, a line at a time, and over the steps it lacks, rebuilt from the database
/// (all of them for `agy -p` and ACP runs); `false` once the page is full.
pub(crate) fn search_lines(sf: &SearchFile, f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    let Some(files) = SessionFiles::from_db(&sf.path) else { return true };
    let mut in_export = BTreeSet::new();
    if let Ok(file) = std::fs::File::open(files.transcript()) {
        // JSON escapes these, so a query holding one never appears verbatim in a raw line.
        let prefilter = !query_lower.is_empty() && !query_lower.chars().any(|c| c == '"' || c == '\\' || c.is_control());
        for line in BufReader::new(file).lines() {
            let Ok(line) = line else { continue };
            in_export.extend(step_index_of(&line));
            if prefilter && !line.to_lowercase().contains(query_lower) {
                continue;
            }
            let Ok(step) = serde_json::from_str::<StepLine>(&line) else { continue };
            if !push_hit(sf, &files, &step, f, query_lower, hits) {
                return false;
            }
        }
    }
    missing_steps(&files, &in_export).iter().all(|step| push_hit(sf, &files, step, f, query_lower, hits))
}

/// The steps a session's export lacks, rebuilt from its database. Global find asks for every session on each query,
/// so they are read again only when the database, its WAL or the export changed.
fn missing_steps(files: &SessionFiles, in_export: &BTreeSet<u64>) -> Arc<Vec<StepLine>> {
    type Cache = HashMap<PathBuf, ((DbStamp, Stat), Arc<Vec<StepLine>>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let sig = (DbStamp::of(&files.db), stat(&files.transcript()));
    let cached = cache.lock().ok().and_then(|c| c.get(&files.db).filter(|(s, _)| *s == sig).map(|(_, l)| l.clone()));
    if let Some(lines) = cached {
        return lines;
    }
    let mut lines = open_db_ro(&files.db).and_then(|conn| read_missing(&conn, in_export)).unwrap_or_default();
    // Search reads text only: an image's bytes would sit in memory for nothing.
    lines.iter_mut().for_each(|l| l.media.clear());
    let lines = Arc::new(lines);
    if let Ok(mut c) = cache.lock() {
        c.insert(files.db.clone(), (sig, lines.clone()));
    }
    lines
}

/// The step a raw export line is, read from the key `agy` writes first, else from the whole line.
fn step_index_of(line: &str) -> Option<u64> {
    #[derive(Deserialize)]
    struct Index {
        step_index: u64,
    }
    let fast = line.strip_prefix("{\"step_index\":").and_then(|rest| {
        let digits = rest.find(|c: char| !c.is_ascii_digit()).map_or(rest, |end| &rest[..end]);
        digits.parse().ok()
    });
    fast.or_else(|| serde_json::from_str::<Index>(line).ok().map(|i| i.step_index))
}

/// Adds `step`'s hit, if it has one; `false` once the page is full.
fn push_hit(sf: &SearchFile, files: &SessionFiles, step: &StepLine, f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    let said = match step.step_kind() {
        StepKind::UserInput => {
            let text = user_text(&step.content);
            if text.is_empty() {
                return true;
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
        _ => return true,
    };
    let ts = step.created_at.map(|t| t.timestamp());
    match hit(sf.session_id, agy_step_uuid(files.id, step.step_index), ts, &said, query_lower, f, false) {
        Some(found) => hits.push(found),
        None => true,
    }
}

/// Global find restricted to `only` (the session's bookmarks), over rendered turns: a bookmark
/// names any step of a merged reply, and the reply as a whole is what it shows.
pub(crate) fn search_turns(sf: &SearchFile, only: &[Uuid], f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    let Ok(loaded) = load(&sf.path) else { return true };
    let rendered = render(&loaded, String::new(), false);
    turn_find::search(sf.session_id, &rendered.turns, Some(only), f, query_lower, hits)
}

/// Previews of the turns holding `wanted`, each keyed by the uuid that was asked for.
pub(crate) fn previews(db_path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, (MessagePreview, bool)> {
    let Ok(loaded) = load(db_path) else { return HashMap::new() };
    turn_find::previews(&render(&loaded, String::new(), false).turns, wanted)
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
    use crate::store::MessageHit;
    use super::*;
    use serde_json::json;

    fn files_of(s: &mut Fixture) -> SearchFile {
        SearchFile { path: s.write().db, session_id: s.cid, only_uuids: None }
    }

    fn search(sf: &SearchFile, f: MessageFilters) -> Vec<MessageHit> {
        crate::store::search_messages(std::slice::from_ref(sf), &MessageFilters { limit: 10, ..f }).0
    }

    #[test]
    fn search_reads_the_steps_the_export_lacks_from_the_database() {
        let root = temp_root("search-no-export");
        let mut s = Fixture::new(&root, uuid::Uuid::new_v4(), "/work/app");
        s.user("find the needle").planner("", &[("run_command", json!({ "CommandLine": "ls" }))]).result("needle.txt").planner("Found the needle.", &[]);
        let sf = files_of(&mut s);
        let files = s.files();
        let found = || {
            let hits = search(&sf, MessageFilters { text: "needle".into(), ..Default::default() });
            hits.into_iter().map(|h| (h.uuid, h.role, h.ts, h.snippet)).collect::<Vec<_>>()
        };
        let whole = found();
        assert_eq!(whole.iter().map(|h| h.1.as_str()).collect::<Vec<_>>(), ["user", "assistant"], "{whole:?}");
        let export = std::fs::read_to_string(files.transcript()).unwrap();
        std::fs::write(files.transcript(), format!("{}\n", export.lines().next().unwrap())).unwrap();
        assert_eq!(found(), whole, "an export that stops short");
        std::fs::remove_file(files.transcript()).unwrap();
        assert_eq!(found(), whole, "no export");
        std::fs::remove_dir_all(&root).ok();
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
