//! `ConfigDir` resolution and `config.json`: defaults written only for a missing file, a malformed or unreadable file
//! left alone, legacy `ui.compact` migrated, numbers clamped, unknown keys dropped, last writer wins.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ccm_core::persist::{ConfigDir, ConfigStore};
use ccm_domain::backend::settings::Config;
use serde_json::json;

use super::{make_unreadable, names_in, read, restore, temp, write};

fn resolve(vars: &[(&str, &str)]) -> PathBuf {
    let env: BTreeMap<String, String> = vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    ConfigDir::resolve(|key| env.get(key).cloned()).path().to_path_buf()
}

#[test]
fn the_config_dir_resolves_from_the_first_non_empty_variable() {
    let all = [("CLAUDE_CODE_MANAGER_CONFIG_DIR", "/cm"), ("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/me")];
    assert_eq!(resolve(&all), PathBuf::from("/cm"));
    assert_eq!(resolve(&all[1..]), PathBuf::from("/xdg/claude-code-manager"));
    assert_eq!(resolve(&[("CLAUDE_CODE_MANAGER_CONFIG_DIR", ""), ("XDG_CONFIG_HOME", ""), ("HOME", "/home/me")]), {
        PathBuf::from("/home/me/.config/claude-code-manager")
    });
    assert_eq!(resolve(&[]), PathBuf::from("./.config/claude-code-manager"));
    let dir = ConfigDir::new("/c");
    assert_eq!(dir.status_json(true), PathBuf::from("/c/session-status.rune.dev.json"));
    assert_eq!(dir.status_json(false), PathBuf::from("/c/session-status.rune.json"), "never the Tauri app's session-status.json");
    assert_eq!(dir.meta_json(), PathBuf::from("/c/session-meta.json"));
}

/// The Tauri app's files in the same directory: only those both apps read and write in one shape may share a name.
const TAURI_FILES: [&str; 6] =
    ["config.json", "session-meta.json", "returned.json", "chat-info.json", "session-status.json", "session-status.dev.json"];
const SHARED_ON_PURPOSE: [&str; 3] = ["config.json", "session-meta.json", "returned.json"];

#[test]
fn no_file_takes_a_name_the_tauri_app_keeps_in_another_shape() {
    let dir = ConfigDir::new("/c");
    let ours = [
        dir.config_json(),
        dir.meta_json(),
        dir.returned_json(),
        dir.composer_json(),
        dir.pending_json(),
        dir.chat_info_json(),
        dir.status_json(false),
        dir.status_json(true),
    ];
    for path in ours {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
        let clash = TAURI_FILES.contains(&name.as_str()) && !SHARED_ON_PURPOSE.contains(&name.as_str());
        assert!(!clash, "{name} is the Tauri app's own file: give this store a name of its own (e.g. `<name>.rune.json`)");
    }
}

#[test]
fn a_missing_file_is_created_with_defaults_and_a_save_round_trips() {
    let dir = temp();
    let store = ConfigStore::new(ConfigDir::new(dir.path()).config_json());
    assert_eq!(store.load(), Config::default());
    assert_eq!(names_in(dir.path()), ["config.json"]);
    let mut config = Config { theme: "light".to_owned(), ..Config::default() };
    config.sessions.agy.binary_path = "~/bin/agy".to_owned();
    (config.sessions.codex.binary_path, config.sessions.codex.sandbox) = ("/opt/homebrew/bin/codex".to_owned(), true);
    config.integrations.publish_status = true;
    assert_eq!(store.save(config.clone()).unwrap_or_else(|e| panic!("save: {e}")), config);
    assert_eq!(ConfigStore::new(store.path()).load(), config);
    assert_eq!(names_in(dir.path()), ["config.json"], "the temp file was renamed away");
}

#[test]
fn a_malformed_or_unreadable_file_answers_defaults_and_is_left_alone() {
    let dir = temp();
    let store = ConfigStore::new(dir.path().join("config.json"));
    for text in ["{ nope", r#"{"typography":{"fontSize":"big"}}"#] {
        write(store.path(), text);
        assert_eq!(store.load(), Config::default(), "{text}");
        assert_eq!(read(store.path()), text, "load overwrote the user's file");
    }
    write(store.path(), r#"{"theme":"light"}"#);
    make_unreadable(store.path());
    assert_eq!(store.load(), Config::default());
    restore(store.path());
    assert_eq!(read(store.path()), r#"{"theme":"light"}"#);
}

#[test]
fn numbers_out_of_range_are_clamped_on_load() {
    let dir = temp();
    let store = ConfigStore::new(dir.path().join("config.json"));
    write(store.path(), r#"{"typography":{"fontSize":40},"ui":{"sidebarWidth":10}}"#);
    let config = store.load();
    assert_eq!((config.typography.font_size, config.ui.sidebar_width), (18, 200));
    write(store.path(), r#"{"typography":{"fontSize":2},"ui":{"sidebarWidth":9000}}"#);
    let config = store.load();
    assert_eq!((config.typography.font_size, config.ui.sidebar_width), (12, 600));
}

#[test]
fn legacy_compact_moves_a_default_mode_to_conversation_and_is_never_written_back() {
    let dir = temp();
    let store = ConfigStore::new(dir.path().join("config.json"));
    write(store.path(), r#"{"ui":{"compact":true}}"#);
    let config = store.load();
    assert_eq!(config.appearance.default_mode, "conversation");
    store.save(config).unwrap_or_else(|e| panic!("save: {e}"));
    assert!(!read(store.path()).contains("compact"), "{}", read(store.path()));

    write(store.path(), r#"{"ui":{"compact":true},"appearance":{"defaultMode":"inputs"}}"#);
    assert_eq!(store.load().appearance.default_mode, "inputs", "a chosen mode wins over the legacy flag");
    write(store.path(), r#"{"ui":{"compact":false}}"#);
    assert_eq!(store.load().appearance.default_mode, "default");
}

#[test]
fn retired_keys_are_dropped_on_save_and_partial_objects_default_field_by_field() {
    let dir = temp();
    let store = ConfigStore::new(dir.path().join("config.json"));
    write(store.path(), r#"{"integrations":{"preciseStatus":true},"ui":{"defaultTab":"terminal"},"sessions":{"agy":{"sandbox":true}}}"#);
    let config = store.load();
    assert!(config.sessions.agy.sandbox);
    assert!(config.sessions.agy.auto_approve, "a partial agy object keeps autoApprove's default");
    store.save(config).unwrap_or_else(|e| panic!("save: {e}"));
    let saved: serde_json::Value = serde_json::from_str(&read(store.path())).unwrap_or_else(|e| panic!("parse: {e}"));
    assert_eq!(saved["integrations"], json!({"publishStatus": false}), "a retired key is dropped");
    assert_eq!(saved["ui"]["defaultTab"], json!("terminal"), "the Tauri app's launch tab survives a save from this one");
    assert_eq!(saved["sessions"]["agy"]["autoApprove"], json!(true));
    let codex = json!({"autoApprove": true, "sandbox": false, "binaryPath": ""});
    assert_eq!(saved["sessions"]["codex"], codex, "a file from before Codex's block takes its defaults");
}

#[test]
fn the_last_writer_wins_and_a_save_is_clamped() {
    let dir = temp();
    let (a, b) = (ConfigStore::new(dir.path().join("config.json")), ConfigStore::new(dir.path().join("config.json")));
    let mut first = a.load();
    first.theme = "light".to_owned();
    let mut second = b.load();
    second.typography.font_size = 99;
    a.save(first).unwrap_or_else(|e| panic!("save: {e}"));
    let stored = b.save(second).unwrap_or_else(|e| panic!("save: {e}"));
    assert_eq!(stored.typography.font_size, 18);
    assert_eq!(a.load(), stored, "the second whole document replaced the first");
    assert_eq!(stored.theme, "github-dark");
}
