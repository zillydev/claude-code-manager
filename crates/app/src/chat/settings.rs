//! The saved default: `model` and a model's `modelSettings.<id>.effortLevel` in the user's Claude
//! `settings.json`, written as the TUI's picker writes them.

use serde::Serialize;
use serde_json::{Map, Value};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SaveError {
    /// The file, its `modelSettings` or the model's entry is not a JSON object.
    Invalid,
    /// The user cannot write the file.
    Readonly,
    Io,
}

const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const TRIES: u32 = 3;

/// A model id fit for a command line or a settings key: letters, digits, `.`, `-`, `_`, `[`, `]`, not led by `-`.
pub fn safe_model(model: &str) -> bool {
    !model.is_empty()
        && !model.starts_with('-')
        && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']'))
}

pub fn safe_effort(effort: &str) -> bool {
    EFFORTS.contains(&effort)
}

/// `file` with the default saved: `model` set (removed for `default`) and, unless `max`, `resolved`'s
/// saved effort; every other key kept where it was.
pub fn with_default(file: Value, model: Option<&str>, resolved: &str, effort: Option<&str>) -> Result<Value, SaveError> {
    if model.is_some_and(|m| !safe_model(m)) || !safe_model(resolved) || effort.is_some_and(|e| !safe_effort(e)) {
        return Err(SaveError::Io);
    }
    let Value::Object(mut root) = file else { return Err(SaveError::Invalid) };
    let entry_ok = |per_model: &Map<String, Value>| per_model.get(resolved).is_none_or(Value::is_object);
    if !root.get("modelSettings").is_none_or(|v| v.as_object().is_some_and(entry_ok)) {
        return Err(SaveError::Invalid);
    }
    match model {
        Some("default") => {
            root.shift_remove("model");
        }
        Some(m) => {
            root.insert("model".into(), Value::String(m.into()));
        }
        None => {}
    }
    if let Some(level) = effort.filter(|e| *e != "max") {
        let per_model = root.entry("modelSettings").or_insert_with(|| Value::Object(Map::new()));
        let entry = per_model.as_object_mut().ok_or(SaveError::Invalid)?.entry(resolved).or_insert_with(|| Value::Object(Map::new()));
        entry.as_object_mut().ok_or(SaveError::Invalid)?.insert("effortLevel".into(), Value::String(level.into()));
    }
    Ok(Value::Object(root))
}

/// The file a link names, followed to its end, so the link stays and its target changes.
fn link_target(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::read_link(&at) {
            Ok(next) => at = if next.is_absolute() { next } else { at.parent().unwrap_or(Path::new("/")).join(next) },
            Err(_) => break,
        }
    }
    at
}

fn writable(path: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return false };
    // SAFETY: `c` is a NUL-terminated path that outlives the call.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

/// The file's bytes with its device and inode, or `None` when it does not exist.
type Snapshot = Option<(Vec<u8>, u64, u64)>;

fn snapshot(path: &Path) -> Result<Snapshot, SaveError> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(SaveError::Io),
    };
    let bytes = std::fs::read(path).map_err(|_| SaveError::Io)?;
    Ok(Some((bytes, meta.dev(), meta.ino())))
}

static SAVING: Mutex<()> = Mutex::new(());
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Saves the default into the settings file at `path`, merged over a fresh read and replaced
/// through a temporary file, starting again when the file changed before the rename.
pub fn save_default_at(path: &Path, model: Option<&str>, resolved: &str, effort: Option<&str>) -> Result<(), SaveError> {
    save_at(path, model, resolved, effort, &mut || {})
}

fn save_at(path: &Path, model: Option<&str>, resolved: &str, effort: Option<&str>, before_rename: &mut dyn FnMut()) -> Result<(), SaveError> {
    let _one_at_a_time = SAVING.lock().unwrap_or_else(|p| p.into_inner());
    let target = link_target(path);
    let dir = target.parent().ok_or(SaveError::Io)?;
    let name = target.file_name().ok_or(SaveError::Io)?.to_string_lossy().into_owned();
    for _ in 0..TRIES {
        let first = snapshot(&target)?;
        if first.is_some() && !writable(&target) {
            return Err(SaveError::Readonly);
        }
        let file = match &first {
            Some((bytes, ..)) => serde_json::from_slice(bytes).map_err(|_| SaveError::Invalid)?,
            None => Value::Object(Map::new()),
        };
        let mut text = serde_json::to_string_pretty(&with_default(file, model, resolved, effort)?).map_err(|_| SaveError::Io)?;
        text.push('\n');
        let tmp = dir.join(format!(".{name}.{}.{}.tmp", std::process::id(), TMP_SEQ.fetch_add(1, Ordering::Relaxed)));
        let written = std::fs::write(&tmp, &text).and_then(|()| match std::fs::metadata(&target) {
            Ok(meta) => std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(meta.permissions().mode())),
            Err(_) => Ok(()),
        });
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err(SaveError::Io);
        }
        before_rename();
        if snapshot(&target)? != first {
            let _ = std::fs::remove_file(&tmp);
            continue;
        }
        return std::fs::rename(&tmp, &target).map_err(|_| {
            let _ = std::fs::remove_file(&tmp);
            SaveError::Io
        });
    }
    Err(SaveError::Io)
}

/// Saves the default for new sessions in the Claude root's `settings.json`; `model` none saves the effort alone.
#[tauri::command]
pub async fn chat_save_default(model: Option<String>, resolved: String, effort: Option<String>) -> Result<(), SaveError> {
    let root = super::info::claude_root().ok_or(SaveError::Io)?;
    tauri::async_runtime::spawn_blocking(move || {
        save_default_at(&root.join("settings.json"), model.as_deref(), &resolved, effort.as_deref())
    })
    .await
    .unwrap_or(Err(SaveError::Io))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn keys(v: &Value) -> Vec<&str> {
        v.as_object().unwrap().keys().map(String::as_str).collect()
    }

    #[test]
    fn a_save_keeps_every_other_key_in_its_place() {
        let file = json!({"theme": "dark", "model": "opus", "effortLevel": "xhigh", "permissions": {"allow": []},
            "modelSettings": {"claude-opus-5-5": {"effortLevel": "high", "other": 1}}});
        let out = with_default(file, Some("sonnet"), "claude-sonnet-5-5", Some("high")).unwrap();
        assert_eq!(keys(&out), ["theme", "model", "effortLevel", "permissions", "modelSettings"]);
        assert_eq!(out["model"], "sonnet");
        assert_eq!(out["effortLevel"], "xhigh");
        assert_eq!(out["modelSettings"], json!({"claude-opus-5-5": {"effortLevel": "high", "other": 1}, "claude-sonnet-5-5": {"effortLevel": "high"}}));
    }

    #[test]
    fn the_default_row_removes_model_in_place() {
        let out = with_default(json!({"a": 1, "model": "opus", "b": 2}), Some("default"), "claude-opus-5-5", None).unwrap();
        assert_eq!(out, json!({"a": 1, "b": 2}));
        assert_eq!(keys(&out), ["a", "b"]);
    }

    #[test]
    fn no_model_leaves_model_as_it_is() {
        let out = with_default(json!({"model": "default"}), None, "claude-haiku-5-5", Some("low")).unwrap();
        assert_eq!(out, json!({"model": "default", "modelSettings": {"claude-haiku-5-5": {"effortLevel": "low"}}}));
    }

    #[test]
    fn the_effort_replaces_that_models_saved_one_and_keeps_its_other_keys() {
        let file = json!({"modelSettings": {"claude-sonnet-5-5": {"x": true, "effortLevel": "xhigh"}}});
        let out = with_default(file, Some("sonnet"), "claude-sonnet-5-5", Some("high")).unwrap();
        assert_eq!(out["modelSettings"]["claude-sonnet-5-5"], json!({"x": true, "effortLevel": "high"}));
    }

    #[test]
    fn no_effort_or_max_leaves_a_saved_effort_as_it_is_and_never_writes_max() {
        let file = json!({"modelSettings": {"claude-opus-5-5": {"effortLevel": "high"}}});
        for effort in [None, Some("max")] {
            let out = with_default(file.clone(), Some("opus"), "claude-opus-5-5", effort).unwrap();
            assert_eq!(out, json!({"modelSettings": {"claude-opus-5-5": {"effortLevel": "high"}}, "model": "opus"}));
        }
        let out = with_default(json!({}), Some("opus"), "claude-opus-5-5", Some("max")).unwrap();
        assert_eq!(out, json!({"model": "opus"}));
        assert!(!out.to_string().contains("max"));
    }

    #[test]
    fn a_top_level_effort_is_untouched() {
        let out = with_default(json!({"effortLevel": "low"}), None, "claude-opus-5-5", Some("high")).unwrap();
        assert_eq!(out["effortLevel"], "low");
    }

    #[test]
    fn a_value_written_back_is_unchanged() {
        let file = json!({"model": "opusplan", "theme": "dark"});
        let out = with_default(file, Some("opusplan"), "claude-sonnet-5-5", Some("xhigh")).unwrap();
        assert_eq!(out, json!({"model": "opusplan", "theme": "dark", "modelSettings": {"claude-sonnet-5-5": {"effortLevel": "xhigh"}}}));
    }

    #[test]
    fn what_is_not_settings_is_refused() {
        for file in [json!([]), json!("x"), json!(null), json!({"modelSettings": null}), json!({"modelSettings": "x"}),
            json!({"modelSettings": {"claude-opus-5-5": 3}})]
        {
            assert_eq!(with_default(file, Some("opus"), "claude-opus-5-5", Some("high")), Err(SaveError::Invalid));
        }
    }

    #[test]
    fn an_unsafe_model_or_effort_is_refused() {
        assert!(safe_model("claude-sonnet-5-5[1m]") && safe_model("opus") && safe_model("claude-3.5_x"));
        assert!(!safe_model("") && !safe_model("--x") && !safe_model("a b") && !safe_model("a/b") && !safe_model("a\"b"));
        assert!(safe_effort("xhigh") && !safe_effort("auto") && !safe_effort(""));
        assert_eq!(with_default(json!({}), Some("-x"), "claude-opus-5-5", None), Err(SaveError::Io));
        assert_eq!(with_default(json!({}), None, "a/b", Some("high")), Err(SaveError::Io));
        assert_eq!(with_default(json!({}), None, "claude-opus-5-5", Some("auto")), Err(SaveError::Io));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cm-save-default-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tmp")).collect()
    }

    #[test]
    fn a_missing_file_is_written_as_two_space_json() {
        let dir = scratch("missing");
        let path = dir.join("settings.json");
        save_default_at(&path, Some("sonnet"), "claude-sonnet-5-5", Some("high")).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{\n  \"model\": \"sonnet\",\n  \"modelSettings\": {\n    \"claude-sonnet-5-5\": {\n      \"effortLevel\": \"high\"\n    }\n  }\n}\n"
        );
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn a_linked_file_stays_linked_and_its_target_changes() {
        let dir = scratch("link");
        let target = dir.join("real.json");
        std::fs::write(&target, "{\"theme\": \"dark\"}").unwrap();
        let link = dir.join("settings.json");
        std::os::unix::fs::symlink("real.json", &link).unwrap();
        save_default_at(&link, Some("opus"), "claude-opus-5-5", None).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(saved, json!({"theme": "dark", "model": "opus"}));
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn the_files_mode_is_kept() {
        let dir = scratch("mode");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        save_default_at(&path, Some("opus"), "claude-opus-5-5", None).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_read_only_file_is_left_as_it_is() {
        let dir = scratch("readonly");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{\"model\": \"opus\"}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        assert_eq!(save_default_at(&path, Some("sonnet"), "claude-sonnet-5-5", Some("high")), Err(SaveError::Readonly));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"model\": \"opus\"}");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o444);
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn a_file_that_is_not_settings_is_left_byte_for_byte() {
        let dir = scratch("invalid");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{").unwrap();
        assert_eq!(save_default_at(&path, Some("sonnet"), "claude-sonnet-5-5", None), Err(SaveError::Invalid));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn a_change_under_the_save_is_kept() {
        let dir = scratch("retry-bytes");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{\"theme\": \"dark\"}").unwrap();
        let mut n = 0;
        save_at(&path, Some("sonnet"), "claude-sonnet-5-5", Some("high"), &mut || {
            n += 1;
            if n == 1 {
                std::fs::write(&path, "{\"theme\": \"light\", \"hooks\": {}}").unwrap();
            }
        })
        .unwrap();
        assert_eq!(n, 2);
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved, json!({"theme": "light", "hooks": {}, "model": "sonnet", "modelSettings": {"claude-sonnet-5-5": {"effortLevel": "high"}}}));
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn a_same_size_write_that_kept_its_mtime_is_caught() {
        let dir = scratch("retry-mtime");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{\"theme\": \"aaaa\"}").unwrap();
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        let mut n = 0;
        save_at(&path, Some("opus"), "claude-opus-5-5", None, &mut || {
            n += 1;
            if n == 1 {
                std::fs::write(&path, "{\"theme\": \"bbbb\"}").unwrap();
                std::fs::File::options().write(true).open(&path).unwrap().set_modified(mtime).unwrap();
            }
        })
        .unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved, json!({"theme": "bbbb", "model": "opus"}));
    }

    #[test]
    fn a_file_renamed_over_it_is_caught_by_its_inode() {
        let dir = scratch("retry-inode");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{\"theme\": \"dark\"}").unwrap();
        let mut n = 0;
        save_at(&path, Some("opus"), "claude-opus-5-5", None, &mut || {
            n += 1;
            if n == 1 {
                let other = dir.join("other.json");
                std::fs::write(&other, "{\"theme\": \"dark\"}").unwrap();
                std::fs::rename(&other, &path).unwrap();
            }
        })
        .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn a_file_that_keeps_changing_fails_as_io_after_three() {
        let dir = scratch("retry-fail");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let mut n = 0;
        let res = save_at(&path, Some("opus"), "claude-opus-5-5", None, &mut || {
            n += 1;
            std::fs::write(&path, format!("{{\"n\": {n}}}")).unwrap();
        });
        assert_eq!(res, Err(SaveError::Io));
        assert_eq!(n, 3);
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn two_saves_at_once_both_land() {
        let dir = scratch("both");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let a = { let p = path.clone(); std::thread::spawn(move || save_default_at(&p, None, "claude-opus-5-5", Some("high"))) };
        let b = { let p = path.clone(); std::thread::spawn(move || save_default_at(&p, None, "claude-sonnet-5-5", Some("low"))) };
        a.join().unwrap().unwrap();
        b.join().unwrap().unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["modelSettings"]["claude-opus-5-5"]["effortLevel"], "high");
        assert_eq!(saved["modelSettings"]["claude-sonnet-5-5"]["effortLevel"], "low");
        assert!(leftovers(&dir).is_empty());
    }
}
