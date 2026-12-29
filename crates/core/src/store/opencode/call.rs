//! One tool call as the views show it, from the `state` OpenCode stores with its part and sends with its events.

use std::path::PathBuf;

use serde_json::Value;

use super::Home;
use crate::image_file::{image_from_base64, image_from_bytes, image_from_data_url, MAX_IMAGE_BYTES};
use crate::session::file_changes::{hunks, FileChange, FileChanges};
use crate::session::render::RenderedImage;

/// What a finished call returned.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub text: String,
    pub is_error: bool,
    pub images: Vec<RenderedImage>,
    pub file_changes: Option<Box<FileChanges>>,
    pub exit_code: Option<i64>,
    /// The user turned the call down or stopped it, so it is no failure of the agent's. False for one [`is_cut`].
    pub declined: bool,
}

/// The result `state` holds; `None` while the call runs.
pub fn shown(state: &Value, media: &Media) -> Option<Shown> {
    let status = state["status"].as_str()?;
    if !is_done(state) {
        return None;
    }
    let metadata = &state["metadata"];
    let mut out = Shown { exit_code: metadata["exit"].as_i64(), declined: declined(state), ..Shown::default() };
    // A command that failed or was ended, and a script that threw, are still calls that completed.
    out.is_error = status == "error"
        || out.exit_code.is_some_and(|code| code != 0)
        || metadata["signal"].is_string()
        || ["error", "timeout", "killed"].iter().any(|k| metadata[*k] == true);
    for item in state["content"].as_array().into_iter().flatten() {
        if let Some(text) = item["text"].as_str() {
            add_line(&mut out.text, text);
        } else if is_image(item) {
            match media.load(item) {
                Some(image) => out.images.push(image),
                None => add_line(&mut out.text, "Image unavailable"),
            }
        }
    }
    if let Some(error) = state["error"]["message"].as_str().filter(|e| !out.text.contains(e)) {
        add_line(&mut out.text, error);
    }
    out.file_changes = file_changes(state).map(Box::new);
    Some(out)
}

/// Whether the call `state` describes returned.
pub(super) fn is_done(state: &Value) -> bool {
    matches!(state["status"].as_str(), Some("completed" | "error"))
}

/// Whether the call ended with its request, which the user's Stop and the service's own end store alike. A subagent's says
/// which one after it, and a tool's name there means that the service died.
pub(super) fn is_cut(state: &Value) -> bool {
    let said = state["error"]["message"].as_str().and_then(|said| said.strip_prefix("Tool execution interrupted"));
    state["error"]["type"] == "aborted" && said.is_some_and(|more| more.is_empty() || more.starts_with(" (sessionID: "))
}

/// Whether the error in `state` is the user's doing. OpenCode stores a refusal by rule and one in the user's words alike,
/// but a rule's is one of its own sentences. What the service cut as it ended says so in others.
fn declined(state: &Value) -> bool {
    let said = state["error"]["message"].as_str().unwrap_or_default();
    match state["error"]["type"].as_str() {
        Some("aborted") => said.starts_with("The user "),
        Some("permission.rejected") => !["Permission ", "Blocked by "].iter().any(|rule| said.starts_with(rule)),
        _ => state["metadata"]["interrupted"] == true
            || said == "Command interrupted by the user before it started."
            || said.starts_with("The user dismissed "),
    }
}

fn add_line(text: &mut String, line: &str) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line);
}

/// What an `edit` or a `patch` did to each file. Version 1 used other names, and named an `edit`'s file in its input alone.
fn file_changes(state: &Value) -> Option<FileChanges> {
    let metadata = &state["metadata"];
    let one = |path: &Value, patch: &Value, created: bool| {
        Some(FileChange { path: path.as_str()?.to_owned(), created, hunks: hunks(patch.as_str()?) })
    };
    let files: Vec<FileChange> = match metadata["files"].as_array() {
        Some(files) => files.iter().filter_map(|f| {
            let path = ["file", "relativePath", "filePath"].iter().map(|k| &f[*k]).find(|path| path.is_string())?;
            one(path, &f["patch"], f["status"] == "added" || f["type"] == "add")
        }).collect(),
        None => one(&state["input"]["filePath"], &metadata["diff"], false).into_iter().collect(),
    };
    (!files.is_empty()).then_some(FileChanges { files, more: 0 })
}

/// A tool's name now and in version 1, whose sessions keep it.
const RENAMED: [(&str, &str); 3] = [("shell", "bash"), ("subagent", "task"), ("patch", "apply_patch")];
/// An argument's name now and in version 1, by the tool's name now.
const ARGUMENTS: [(&str, &str, &str); 5] = [
    ("read", "path", "filePath"),
    ("edit", "path", "filePath"),
    ("write", "path", "filePath"),
    ("subagent", "agent", "subagent_type"),
    ("skill", "id", "name"),
];

/// The name OpenCode gives the tool `name` now.
pub(super) fn tool_name(name: &str) -> &str {
    RENAMED.iter().find(|(_, old)| *old == name).map_or(name, |(now, _)| now)
}

/// The input of a call to `tool` (by its name now) under the argument names it has now. One still arriving is a string of
/// unfinished JSON.
pub(super) fn input(tool: &str, stored: &Value) -> Value {
    let mut input = match stored {
        Value::String(partial) => serde_json::from_str(partial).unwrap_or_else(|_| Value::Object(Default::default())),
        stored => stored.clone(),
    };
    if let Value::Object(map) = &mut input {
        for (_, now, old) in ARGUMENTS.iter().filter(|(of, now, _)| *of == tool && !map.contains_key(*now)).collect::<Vec<_>>() {
            if let Some(value) = map.remove(*old) {
                map.insert((*now).to_owned(), value);
            }
        }
    }
    input
}

/// The subagent that a call to `tool` (by its name now) started or wrote to. Version 1 spelled the field `sessionId`.
pub(super) fn subagent<'a>(tool: &str, state: &'a Value) -> Option<&'a str> {
    let metadata = (tool == "subagent").then_some(&state["metadata"])?;
    metadata["sessionID"].as_str().or_else(|| metadata["sessionId"].as_str())
}

/// Whether a prompt's file or a call's content item is a picture.
pub(super) fn is_image(item: &Value) -> bool {
    item["mime"].as_str().is_some_and(|mime| mime.starts_with("image/"))
}

/// Where a session's pictures are: inside its rows, or as `media:<sha256>` in a file of that name in this folder.
pub struct Media(Option<PathBuf>);

impl Media {
    /// The pictures of the sessions in `home`, whose database may be elsewhere than they are.
    pub fn of(home: &Home) -> Media {
        Media(Some(home.data.join("blobs")))
    }

    /// Each picture is there without its bytes, for a reader that shows none.
    pub(super) fn unloaded() -> Media {
        Media(None)
    }

    /// The picture in a prompt's file or a call's content item.
    pub(super) fn load(&self, item: &Value) -> Option<RenderedImage> {
        let mime = item["mime"].as_str()?;
        let Some(folder) = &self.0 else { return Some(RenderedImage { media_type: mime.to_owned(), data: String::new() }) };
        if let Some(data) = item["data"].as_str() {
            return image_from_base64(mime, data);
        }
        let uri = item["uri"].as_str()?;
        let Some(hash) = uri.strip_prefix("media:") else { return image_from_data_url(uri) };
        // It becomes a file name, so nothing but a hash may pass.
        if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let file = folder.join(hash);
        if std::fs::metadata(&file).ok()?.len() > MAX_IMAGE_BYTES {
            return None;
        }
        image_from_bytes(mime, &std::fs::read(&file).ok()?, MAX_IMAGE_BYTES).ok()
    }
}
