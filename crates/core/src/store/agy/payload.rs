//! Export lines rebuilt from the database, for the steps an `agy` export lacks: a session can have none, and an export
//! trails its database while agy works and can stop short of it (one restored beside an older export, an interactive
//! session resumed over ACP). `steps.step_payload` holds the whole step; the fields read here are the ones its
//! exported line copies, checked against the lines and payloads of exported sessions.

use std::collections::BTreeSet;

use rusqlite::{params, Connection};
use serde_json::Value as Json;

use super::proto::Message;
use super::{
    api_error_of, Media, Progress, StepLine, ToolCallLine, BROWSER_SUBAGENT, CHECKPOINT, ERROR_MESSAGE, GENERIC,
    INVOKE_SUBAGENT, PLANNER_RESPONSE, SYSTEM_MESSAGE, USER_INPUT,
};

/// The lines of the steps `exported` has none for, in index order, from rows stored in the encoding read here
/// (`step_format` 0). Two things an export carries are not in the database as text: the model's id (only its enum)
/// and a prompt's `<ADDITIONAL_METADATA>` envelope, which rendering strips anyway.
pub fn read_missing(conn: &Connection, exported: &BTreeSet<u64>) -> rusqlite::Result<Vec<StepLine>> {
    let mut stmt = conn.prepare("SELECT idx FROM steps WHERE step_format = 0 ORDER BY idx")?;
    let rows: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let missing = rows.into_iter().filter(|&idx| u64::try_from(idx).is_ok_and(|idx| !exported.contains(&idx)));
    let mut stmt =
        conn.prepare("SELECT step_type, status, metadata, error_details, step_payload FROM steps WHERE idx = ?1")?;
    let mut out = Vec::new();
    for idx in missing {
        let line = stmt.query_row(params![idx], |r| {
            let blobs: [Option<Vec<u8>>; 3] = [r.get(2)?, r.get(3)?, r.get(4)?];
            let [metadata, error, payload] = &blobs;
            let row = Row {
                step_type: r.get(0)?,
                status: r.get(1)?,
                metadata: metadata.as_deref(),
                error: error.as_deref(),
                payload: payload.as_deref(),
            };
            Ok(line_of(idx.unsigned_abs(), &row))
        })?;
        out.push(line);
    }
    Ok(out)
}

/// A `steps` row's columns the line is rebuilt from.
struct Row<'a> {
    step_type: i64,
    status: i64,
    metadata: Option<&'a [u8]>,
    error: Option<&'a [u8]>,
    payload: Option<&'a [u8]>,
}

/// The message of a step's `error_details`.
pub(super) fn error_of(blob: &[u8]) -> Option<String> {
    let m = Message::parse(blob)?;
    m.str(2).or_else(|| m.str(3)).filter(|e| !e.is_empty()).map(str::to_string)
}

/// Images at field `number` of `m`: inline bytes (`1` media type, `2` bytes), or the saved file path (`5`) when `agy`
/// stores attachments as artifacts instead of inline bytes.
fn images(m: Option<Message<'_>>, number: u32) -> Vec<Media> {
    let Some(m) = m else { return Vec::new() };
    let image = |i: Message<'_>| {
        if let Some(bytes) = i.bytes(2).filter(|b| !b.is_empty()) {
            return Some(Media::Inline { media_type: i.str(1)?.to_string(), bytes: bytes.to_vec() });
        }
        i.str(5).filter(|p| !p.is_empty()).map(|p| Media::File(p.to_string()))
    };
    m.messages(number).filter_map(image).collect()
}

/// The string at `path` under `m`, or empty.
fn text(m: Option<&Message<'_>>, path: &[u32]) -> String {
    let found = path.split_last().and_then(|(last, outer)| {
        let at = outer.iter().try_fold(m?.clone(), |at, &number| at.message(number))?;
        at.str(*last).map(str::to_string)
    });
    found.unwrap_or_default()
}

fn kind(step_type: i64) -> &'static str {
    match step_type {
        USER_INPUT => "USER_INPUT",
        PLANNER_RESPONSE => "PLANNER_RESPONSE",
        ERROR_MESSAGE => "ERROR_MESSAGE",
        CHECKPOINT => "CHECKPOINT",
        BROWSER_SUBAGENT => "BROWSER_SUBAGENT",
        SYSTEM_MESSAGE => "SYSTEM_MESSAGE",
        INVOKE_SUBAGENT => "INVOKE_SUBAGENT",
        GENERIC => "GENERIC",
        _ => "UNKNOWN",
    }
}

/// `metadata.3`, who wrote the step.
fn source(code: Option<u64>) -> &'static str {
    match code {
        Some(2) => "MODEL",
        Some(4) => "USER_EXPLICIT",
        Some(5) => "SYSTEM",
        Some(6) => "SYSTEM_SDK",
        _ => "",
    }
}

fn status(row: i64) -> &'static str {
    match Progress::of_db(row) {
        Progress::Done => "DONE",
        Progress::Canceled => "CANCELED",
        Progress::Error => "ERROR",
        Progress::Pending => "RUNNING",
    }
}

/// A tool result's text: its output, else the failure or the background task the export shows in its place.
fn result_text(step: Option<&Message<'_>>, error: Option<&str>) -> String {
    let output = text(step, &[140, 2, 1]);
    if !output.is_empty() {
        return output;
    }
    if let Some(error) = error {
        return format!("Encountered error in step execution: {error}");
    }
    let Some(task) = step.and_then(|s| s.message(148)) else { return String::new() };
    let field = |number| task.str(number).unwrap_or_default();
    let mut notice = format!(
        "Tool is running as a background task with task id: {}\nTask Description: {}\nTask logs are available at: {}",
        field(1),
        field(4),
        field(2)
    );
    if !field(3).is_empty() {
        notice.push_str(&format!("\nLog output:\n{}", field(3)));
    }
    notice
}

fn line_of(step_index: u64, row: &Row<'_>) -> StepLine {
    let meta = row.metadata.and_then(Message::parse);
    let usage = meta.as_ref().and_then(|m| m.message(9));
    let tokens = |number| usage.as_ref().and_then(|u| u.varint(number)).unwrap_or(0);
    let step = row.payload.and_then(Message::parse);
    let step = step.as_ref();
    let error = row.error.and_then(error_of).or_else(|| step.and_then(api_error_of));
    let content = match row.step_type {
        USER_INPUT => text(step, &[19, 2]),
        PLANNER_RESPONSE => text(step, &[20, 1]),
        GENERIC => result_text(step, error.as_deref()),
        SYSTEM_MESSAGE => text(step, &[114, 1]),
        CHECKPOINT => text(step, &[30, 5]),
        _ => String::new(),
    };
    let media = match row.step_type {
        USER_INPUT => images(step.and_then(|s| s.message(19)), 9),
        GENERIC => images(step.and_then(|s| s.message(140)).and_then(|r| r.message(2)), 4),
        _ => Vec::new(),
    };
    let planner = step.filter(|_| row.step_type == PLANNER_RESPONSE).and_then(|s| s.message(20));
    let tool_calls = planner.as_ref().map_or_else(Vec::new, |p| {
        p.messages(7)
            .map(|c| ToolCallLine {
                name: c.str(2).unwrap_or_default().to_string(),
                // The export leaves out a call's arguments when it has none.
                args: c.str(3).and_then(|a| serde_json::from_str(a).ok()).filter(|a: &Json| a != &Json::Object(Default::default())).unwrap_or(Json::Null),
            })
            .collect()
    });
    StepLine {
        step_index,
        source: source(meta.as_ref().and_then(|m| m.varint(3))).to_string(),
        kind: kind(row.step_type).to_string(),
        status: status(row.status).to_string(),
        created_at: meta.as_ref().and_then(|m| m.timestamp(1)),
        content,
        thinking: text(planner.as_ref(), &[3]),
        model: String::new(),
        input_tokens: tokens(2),
        cache_read_tokens: tokens(5),
        output_tokens: tokens(3),
        tool_calls,
        error,
        media,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value as Json};
    use uuid::Uuid;

    use super::super::proto::{encode, Field, Message, Value};
    use super::super::testkit::*;
    use super::super::transcript::{load, render};
    use super::super::SessionFiles;
    use super::result_text;

    /// Every key named `drop`, anywhere in `v`.
    fn without(mut v: Json, drop: &[&str]) -> Json {
        fn strip(v: &mut Json, drop: &[&str]) {
            match v {
                Json::Object(map) => {
                    map.retain(|k, _| !drop.contains(&k.as_str()));
                    map.values_mut().for_each(|v| strip(v, drop));
                }
                Json::Array(items) => items.iter_mut().for_each(|v| strip(v, drop)),
                _ => {}
            }
        }
        strip(&mut v, drop);
        v
    }

    /// The render with its images, less what only the export has: whole-second timestamps where the database keeps
    /// nanoseconds, and the model's id.
    fn rendered(files: &SessionFiles) -> Json {
        let r = render(&load(&files.db).unwrap(), String::new(), true);
        let all = json!({ "title": r.title, "prompt": r.latest_prompt, "turns": r.turns, "tokens": r.stats.tokens, "events": r.event_count });
        without(all, &["timestamp", "block_times", "model", "effort"])
    }

    #[test]
    fn a_session_renders_the_same_from_its_export_from_part_of_it_and_from_its_database_alone() {
        let root = temp_root("no-export");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        let (pasted, returned) = (s.files().brain().join(".user_uploaded/shot.png"), s.files().brain().join("media/out.png"));
        for (p, b) in [(&pasted, b"\x89PNG pasted"), (&returned, b"\x89PNG return")] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }
        let media = |p: &std::path::Path| json!([p.to_string_lossy()]);
        s.user("look at this").line(|l| l["media"] = media(&pasted));
        // A prompt that is only an image.
        s.user_raw("").line(|l| l["media"] = media(&pasted));
        s.planner("", &[("read_file", json!({ "Path": "/work/app/out.png" }))]).result("image").line(|l| l["media"] = media(&returned));
        s.user("fix the test")
            .planner("", &[("read_file", json!({ "Path": "/work/app/a.rs" })), ("default_api:run_command", json!({ "CommandLine": "cargo test" }))])
            .line(|l| l["thinking"] = json!("Reading first."))
            .result("fn add() {}")
            .failed_result("exit status 101")
            .planner("The operator is wrong.", &[("edit_file", json!({ "Path": "/work/app/a.rs" }))])
            .result("edited")
            .planner("Fixed.", &[])
            .checkpoint("Fixed the operator in a.rs.")
            .user("now run it")
            .planner("", &[("run_command", json!({ "CommandLine": "cargo run" }))])
            .canceled_result()
            .system("Keep replies short.")
            .hook_injection("SessionStart", "## Workspace rules")
            .user("/compact");
        let files = s.write();
        let whole = rendered(&files);
        assert_eq!(whole["turns"].as_array().map(Vec::len), Some(11), "{whole:#}");
        assert_eq!(whole.to_string().matches("\"media_type\":\"image/png\"").count(), 3, "{whole:#}");

        // An export that stopped short of its database: a newer database restored beside it, or resumed over ACP.
        let export = std::fs::read_to_string(files.transcript()).unwrap();
        std::fs::write(files.transcript(), format!("{}\n", export.lines().next().unwrap())).unwrap();
        assert_eq!(rendered(&files), whole, "from the export's first line and the database");
        std::fs::remove_file(files.transcript()).unwrap();
        assert_eq!(rendered(&files), whole, "from the database alone");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_result_still_running_reads_as_the_background_task_the_export_shows() {
        let field = |number, text: &'static str| Field { number, value: Value::Bytes(text.as_bytes()) };
        let task = encode(&[field(1, "c1/task-7"), field(2, "file:///logs/task-7.log"), field(3, "step 1 of 3"), field(4, "make test")]);
        let payload = encode(&[Field { number: 148, value: Value::Bytes(&task) }]);
        let step = Message::parse(&payload);
        assert_eq!(
            result_text(step.as_ref(), None),
            "Tool is running as a background task with task id: c1/task-7\nTask Description: make test\nTask logs are available at: file:///logs/task-7.log\nLog output:\nstep 1 of 3"
        );
        assert_eq!(result_text(step.as_ref(), Some("denied")), "Encountered error in step execution: denied");
    }

    #[test]
    fn user_media_stored_as_an_artifact_path_without_inline_bytes_renders_from_the_database() {
        let root = temp_root("artifact-media");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        let shot = s.files().brain().join(".user_uploaded/shot.png");
        std::fs::create_dir_all(shot.parent().unwrap()).unwrap();
        std::fs::write(&shot, b"\x89PNG\r\n\x1a\nartifact-copy").unwrap();
        s.user("look at this");
        let files = s.write();

        // Replace step 0's payload with agy 1.5.32+'s artifact-backed media layout: field 1 mime_type, field 5 path, no field 2.
        let path = shot.to_string_lossy();
        let media = encode(&[
            Field { number: 1, value: Value::Bytes(b"image/png") },
            Field { number: 5, value: Value::Bytes(path.as_bytes()) },
        ]);
        let user_input = encode(&[
            Field { number: 2, value: Value::Bytes(b"look at this") },
            Field { number: 9, value: Value::Bytes(&media) },
        ]);
        let payload = encode(&[Field { number: 19, value: Value::Bytes(&user_input) }]);
        let conn = rusqlite::Connection::open(&files.db).unwrap();
        conn.execute("UPDATE steps SET step_payload = ?1 WHERE idx = 0", rusqlite::params![payload]).unwrap();
        drop(conn);
        std::fs::remove_file(files.transcript()).unwrap();

        let rendered = rendered(&files);
        assert_eq!(rendered.to_string().matches("\"media_type\":\"image/png\"").count(), 1, "{rendered:#}");
        std::fs::remove_dir_all(&root).ok();
    }
}
