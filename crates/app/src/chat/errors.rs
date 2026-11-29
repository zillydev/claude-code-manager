//! What a chat host reported failing, kept for the window's notice: the parse of Claude's synthetic error message,
//! the live host's fold of it, the exits kept per session, and why a send started nothing. Pure.
use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::{ChatEvent, QueueState, RunState};

/// A turn that failed, as Claude's synthetic message said: `ChatEvent::ApiError`'s fields and the snapshot's
/// `failure`. A failed `result` with no such message is one with only `text`.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct TurnFailure {
    pub error: Option<String>,
    pub status: Option<u16>,
    pub stop_reason: Option<String>,
    /// `api_error_params.rate_limit_info.resetsAt`, epoch seconds.
    pub resets_at: Option<i64>,
    /// `api_error_params.rate_limit_info.rateLimitType`.
    pub limit: Option<String>,
    pub text: String,
    /// The texts of `user_message_uuids` that were replayed this turn, in that order.
    pub prompts: Vec<String>,
}

/// The failure an `assistant` line stands for, when it is Claude's synthetic error message (`is_api_error_message`).
/// `replayed` maps this turn's replayed prompt uuids to their texts.
pub fn api_error(v: &Value, replayed: &HashMap<String, String>) -> Option<TurnFailure> {
    if v.get("is_api_error_message").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let message = v.get("message");
    let text = message
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .map(|blocks| blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    let info = v.get("api_error_params").and_then(|p| p.get("rate_limit_info"));
    let prompts = v
        .get("user_message_uuids")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).filter_map(|id| replayed.get(id).cloned()).collect())
        .unwrap_or_default();
    Some(TurnFailure {
        error: string_at(v, "error"),
        status: v.get("api_error_status").and_then(Value::as_u64).and_then(|s| u16::try_from(s).ok()),
        stop_reason: message.and_then(|m| string_at(m, "stop_reason")),
        resets_at: info.and_then(|i| i.get("resetsAt")).and_then(Value::as_i64),
        limit: info.and_then(|i| string_at(i, "rateLimitType")),
        text,
        prompts,
    })
}

fn string_at(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

/// `Live`'s member for `errors`: the current turn's failure, and whether the host has said anything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErrorFold {
    pub failure: Option<TurnFailure>,
    /// A host that exits before saying anything never started.
    pub heard: bool,
}

impl ErrorFold {
    pub fn observe(&mut self, event: &ChatEvent) {
        self.heard = true;
        match event {
            ChatEvent::ApiError(f) => self.failure = Some(f.clone()),
            // A turn's synthetic message comes before its `result`, which then adds nothing.
            ChatEvent::Result { ok: false, interrupted: false, local: false, text, .. } if self.failure.is_none() => {
                self.failure = Some(TurnFailure { text: text.clone().unwrap_or_default(), ..TurnFailure::default() });
            }
            // A prompt queued behind a failed turn starts with no `running` between (`queue-failed`).
            ChatEvent::State { state: RunState::Running } | ChatEvent::Queue { state: QueueState::Started, .. } => self.failure = None,
            ChatEvent::Exit { .. } => *self = ErrorFold::default(),
            _ => {}
        }
    }
}

/// How a session's chat host last ended by itself, kept for the app's run so a reloaded window can say so.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LastExit {
    /// The window that owned the host.
    pub owner: String,
    pub code: Option<i32>,
    pub stderr: String,
    /// Its run state was not idle.
    pub during: bool,
    /// Its fold heard a line.
    pub heard: bool,
    /// Epoch seconds.
    pub at: i64,
}

/// The last exit per session.
#[derive(Debug, Default)]
pub struct LastExits(HashMap<String, LastExit>);

impl LastExits {
    pub fn record(&mut self, session_id: &str, exit: LastExit) {
        self.0.insert(session_id.to_string(), exit);
    }

    /// A host spawned, or a terminal opened, on the session: what ended before is no longer the news.
    pub fn clear(&mut self, session_id: &str) {
        self.0.remove(session_id);
    }

    /// The session's kept exit, only for the window that owned the host.
    pub fn for_window(&self, session_id: &str, owner: &str) -> Option<LastExit> {
        self.0.get(session_id).filter(|e| e.owner == owner).cloned()
    }
}

/// Why `chat_send` started nothing, as `ChatSendResult`'s `reason` and `detail`.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "reason", content = "detail", rename_all = "snake_case")]
pub enum NotStarted {
    /// The session's folder is not a directory any more; the folder.
    FolderGone(String),
    /// The spawn or `initialize` failed; the error's own text.
    Spawn(String),
}

/// The folder a host would start in still exists.
pub fn check_cwd(cwd: &str) -> Result<(), NotStarted> {
    if Path::new(cwd).is_dir() {
        Ok(())
    } else {
        Err(NotStarted::FolderGone(cwd.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn testdata(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/chat/testdata").join(format!("{name}.jsonl"));
        std::fs::read_to_string(path).unwrap()
    }

    /// The recording's stdout lines, parsed.
    fn stdout(name: &str) -> Vec<Value> {
        testdata(name)
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|r| r.get("stdout").and_then(Value::as_str).map(|l| serde_json::from_str(l).unwrap()))
            .collect()
    }

    /// Each synthetic error message in the recording, read with the prompts replayed before it in its turn.
    fn failures(name: &str) -> Vec<TurnFailure> {
        let mut replayed = HashMap::new();
        let mut out = Vec::new();
        for v in stdout(name) {
            match v["type"].as_str() {
                Some("user") if v["isReplay"] == true => {
                    replayed.insert(v["uuid"].as_str().unwrap().to_string(), v["message"]["content"].as_str().unwrap().to_string());
                }
                Some("assistant") => out.extend(api_error(&v, &replayed)),
                Some("result") => replayed.clear(),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn a_server_error_carries_its_status_and_the_prompt_it_answered() {
        let [f] = failures("errors-server").try_into().unwrap();
        assert_eq!(f.error.as_deref(), Some("server_error"));
        assert_eq!(f.status, Some(500));
        assert_eq!(f.stop_reason.as_deref(), Some("stop_sequence"));
        assert_eq!((f.resets_at, f.limit), (None, None));
        assert!(f.text.starts_with("API Error: 500 Internal server error."), "{}", f.text);
        assert_eq!(f.prompts, ["Reply with exactly: server"]);
    }

    #[test]
    fn an_overload_is_a_server_error_with_529() {
        let [f] = failures("errors-overloaded").try_into().unwrap();
        assert_eq!((f.error.as_deref(), f.status), (Some("server_error"), Some(529)));
        assert_eq!(f.prompts, ["Reply with exactly: never"]);
    }

    #[test]
    fn a_usage_limit_carries_its_reset_and_kind() {
        let [f] = failures("errors-rate-limit").try_into().unwrap();
        assert_eq!((f.error.as_deref(), f.status), (Some("rate_limit"), Some(429)));
        assert_eq!(f.resets_at, Some(1795672800));
        assert_eq!(f.limit.as_deref(), Some("five_hour"));
        assert_eq!(f.text, "You've hit your 5-hour limit · resets 11:30am (UTC)");
        assert_eq!(f.prompts, ["Reply with exactly: limited"]);
    }

    #[test]
    fn a_prompt_too_long_is_an_invalid_request_with_claudes_text() {
        let [f] = failures("errors-too-long").try_into().unwrap();
        assert_eq!((f.error.as_deref(), f.status), (Some("invalid_request"), Some(400)));
        assert!(f.text.starts_with("Prompt is too long ·"), "{}", f.text);
        assert_eq!(f.prompts, ["Reply with exactly: too long"]);
    }

    /// The scratch probes' shapes (notes, "Ran, not signed in", "Ran, two refusals in a row").
    fn synthetic(error: &str, status: Value, stop_reason: &str, text: &str) -> Value {
        json!({
            "type": "assistant", "is_api_error_message": true, "error": error, "api_error_status": status,
            "user_message_uuids": ["p1"], "parent_tool_use_id": null, "uuid": "a1",
            "message": { "id": "m1", "model": "<synthetic>", "stop_reason": stop_reason, "content": [{ "type": "text", "text": text }] },
        })
    }

    #[test]
    fn not_signed_in_has_no_status() {
        let replayed = HashMap::from([("p1".to_string(), "hi".to_string())]);
        let v = synthetic("authentication_failed", Value::Null, "stop_sequence", "Not logged in · Please run /login");
        let f = api_error(&v, &replayed).unwrap();
        assert_eq!(f.error.as_deref(), Some("authentication_failed"));
        assert_eq!(f.status, None);
        assert_eq!(f.text, "Not logged in · Please run /login");
        assert_eq!(f.prompts, ["hi"]);
    }

    #[test]
    fn a_refusal_carries_its_stop_reason() {
        let v = synthetic("invalid_request", json!(400), "refusal", "API Error: Haiku 5.5's safeguards flagged this message.");
        let f = api_error(&v, &HashMap::new()).unwrap();
        assert_eq!(f.stop_reason.as_deref(), Some("refusal"));
        assert!(f.prompts.is_empty(), "a prompt not replayed this turn is left out");
    }

    #[test]
    fn text_blocks_are_joined_and_other_blocks_skipped() {
        let mut v = synthetic("unknown", Value::Null, "stop_sequence", "one");
        v["message"]["content"] = json!([{ "type": "text", "text": "one" }, { "type": "image" }, { "type": "text", "text": "two" }]);
        assert_eq!(api_error(&v, &HashMap::new()).unwrap().text, "one\ntwo");
    }

    #[test]
    fn only_synthetic_error_messages_are_failures() {
        let mut v = synthetic("server_error", json!(500), "stop_sequence", "x");
        v["is_api_error_message"] = json!(false);
        assert_eq!(api_error(&v, &HashMap::new()), None);
        let answered = stdout("errors-server").into_iter().filter(|v| v["type"] == "assistant").filter(|v| v["is_api_error_message"] != true);
        assert!(answered.into_iter().all(|v| api_error(&v, &HashMap::new()).is_none()));
    }

    fn result(ok: bool, interrupted: bool, local: bool, text: Option<&str>) -> ChatEvent {
        ChatEvent::Result { ok, subtype: "success".into(), text: text.map(str::to_string), local, interrupted }
    }

    fn failed(text: Option<&str>) -> ChatEvent {
        result(false, false, false, text)
    }

    const RUNNING: ChatEvent = ChatEvent::State { state: RunState::Running };

    fn exited() -> ChatEvent {
        ChatEvent::Exit { code: Some(1), stderr: String::new(), closed: false }
    }

    #[test]
    fn the_fold_keeps_the_turns_failure_until_the_next_turn() {
        let server = failures("errors-server").remove(0);
        let mut f = ErrorFold::default();
        f.observe(&RUNNING);
        assert_eq!(f, ErrorFold { failure: None, heard: true });
        f.observe(&ChatEvent::ApiError(server.clone()));
        f.observe(&failed(Some(&server.text)));
        assert_eq!(f.failure.as_ref(), Some(&server), "the result after the synthetic message adds nothing");
        f.observe(&ChatEvent::State { state: RunState::Idle });
        assert_eq!(f.failure.as_ref(), Some(&server));
        f.observe(&RUNNING);
        assert_eq!(f.failure, None);
    }

    #[test]
    fn a_queued_prompts_start_ends_the_failed_turn_before_it() {
        let mut f = ErrorFold::default();
        f.observe(&RUNNING);
        f.observe(&ChatEvent::ApiError(failures("errors-server").remove(0)));
        f.observe(&ChatEvent::Queue { uuid: "b".into(), state: QueueState::Started });
        assert_eq!(f.failure, None, "the next prompt starts with no running before it");
        f.observe(&failed(Some("boom")));
        assert_eq!(f.failure, Some(TurnFailure { text: "boom".into(), ..TurnFailure::default() }), "its own failure, not the last turn's");
    }

    #[test]
    fn a_failed_result_alone_is_a_failure_with_its_text_or_none() {
        let mut f = ErrorFold::default();
        f.observe(&failed(Some("boom")));
        assert_eq!(f.failure, Some(TurnFailure { text: "boom".into(), ..TurnFailure::default() }));
        let mut f = ErrorFold::default();
        f.observe(&failed(None));
        assert_eq!(f.failure, Some(TurnFailure::default()));
    }

    #[test]
    fn an_interrupt_a_success_and_a_local_result_are_no_failure() {
        for event in [result(false, true, false, None), result(true, false, false, None), result(false, false, true, Some("x"))] {
            let mut f = ErrorFold::default();
            f.observe(&event);
            assert_eq!(f, ErrorFold { failure: None, heard: true });
        }
    }

    #[test]
    fn an_exit_resets_the_fold() {
        let mut f = ErrorFold::default();
        f.observe(&failed(Some("boom")));
        f.observe(&exited());
        assert_eq!(f, ErrorFold::default());
    }

    fn exit(owner: &str) -> LastExit {
        LastExit { owner: owner.into(), code: Some(1), stderr: "Error: boom".into(), during: true, heard: true, at: 1000 }
    }

    #[test]
    fn a_kept_exit_is_its_windows_until_cleared() {
        let mut kept = LastExits::default();
        kept.record("s1", exit("main"));
        assert_eq!(kept.for_window("s1", "main"), Some(exit("main")));
        assert_eq!(kept.for_window("s1", "other"), None);
        assert_eq!(kept.for_window("s2", "main"), None);
        kept.record("s1", exit("other"));
        assert_eq!(kept.for_window("s1", "main"), None, "the newer exit replaces it");
        kept.clear("s1");
        assert_eq!(kept.for_window("s1", "other"), None);
    }

    #[test]
    fn a_last_exit_serializes_as_the_page_reads_it() {
        let v = serde_json::to_value(exit("main")).unwrap();
        assert_eq!(v, json!({ "owner": "main", "code": 1, "stderr": "Error: boom", "during": true, "heard": true, "at": 1000 }));
    }

    #[test]
    fn a_folder_that_is_gone_or_a_file_starts_nothing() {
        let dir = std::env::temp_dir().join(format!("cm-errors-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file");
        std::fs::write(&file, "").unwrap();
        let (d, f, gone) = (dir.to_string_lossy(), file.to_string_lossy(), dir.join("gone"));
        assert_eq!(check_cwd(&d), Ok(()));
        assert_eq!(check_cwd(&f), Err(NotStarted::FolderGone(f.to_string())));
        assert_eq!(check_cwd(&gone.to_string_lossy()), Err(NotStarted::FolderGone(gone.to_string_lossy().into_owned())));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn not_started_serializes_as_reason_and_detail() {
        assert_eq!(
            serde_json::to_value(NotStarted::FolderGone("/x".into())).unwrap(),
            json!({ "reason": "folder_gone", "detail": "/x" })
        );
        assert_eq!(serde_json::to_value(NotStarted::Spawn("boom".into())).unwrap(), json!({ "reason": "spawn", "detail": "boom" }));
    }

    #[test]
    fn a_turn_failure_serializes_as_the_page_reads_it() {
        let f = failures("errors-rate-limit").remove(0);
        let v = serde_json::to_value(&f).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys.len(), 7);
        for k in ["error", "status", "stop_reason", "resets_at", "limit", "text", "prompts"] {
            assert!(keys.contains(&k), "{k} in {keys:?}");
        }
    }
}
