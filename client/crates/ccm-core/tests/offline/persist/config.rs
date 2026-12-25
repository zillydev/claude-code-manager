//! `ConfigDir` resolution and `config.json`: defaults written only for a missing file, a malformed or unreadable file
//! left alone, legacy `ui.compact` migrated, numbers clamped, unknown and retired keys dropped, an unknown provider
//! costing only its own field, last writer wins.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ccm_core::persist::{ConfigDir, ConfigStore};
use ccm_domain::Provider;
use ccm_domain::backend::settings::Config;
use claude_code_manager_core::store::paths;
use serde_json::json;

use super::{make_unreadable, names_in, read, restore, temp, write};

fn resolve(vars: &[(&str, &str)]) -> PathBuf {
    let env: BTreeMap<String, String> = vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    let var = |key: &str| env.get(key).cloned();
    let dir = ConfigDir::resolve(var);
    assert_eq!(dir.path(), paths::config_dir_from(var));
    assert_eq!(dir.registry_json(), paths::registry_json(&paths::config_dir_from(var)));
    assert_eq!(dir.registry_json(), dir.path().join("registry.json"));
    dir.path().to_path_buf()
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
    assert_eq!(resolve(&[("HOME", "")]), PathBuf::from("./.config/claude-code-manager"));
    let dir = ConfigDir::new("/c");
    assert_eq!(dir.status_json(true), PathBuf::from("/c/session-status.dev.json"));
    assert_eq!(dir.status_json(false), PathBuf::from("/c/session-status.json"));
    assert_eq!(
        (dir.chat_info_json(), dir.rune_chat_info_json()),
        (PathBuf::from("/c/chat-info.json"), PathBuf::from("/c/chat-info.rune.json"))
    );
    assert_eq!(dir.meta_json(), PathBuf::from("/c/session-meta.json"));
}

#[test]
fn a_save_leaves_its_folder_and_file_to_this_account_alone() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap_or_else(|e| panic!("{e}")).permissions().mode() & 0o777;
    let tmp = temp();
    let open = tmp.path().join("open");
    std::fs::create_dir(&open).unwrap_or_else(|e| panic!("{e}"));
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|e| panic!("{e}"));
    for dir in [tmp.path().join("new"), open] {
        let file = dir.join("config.json");
        ConfigStore::new(&file).save(Config::default()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((mode(&dir), mode(&file)), (0o700, 0o600), "{}", dir.display());
    }
    ccm_core::persist::private_dir(std::path::Path::new("/")).unwrap_or_else(|e| panic!("another account's folder is left as it is: {e}"));
}

#[test]
fn a_missing_file_is_created_with_defaults_and_a_save_round_trips() {
    let dir = temp();
    let store = ConfigStore::new(ConfigDir::new(dir.path()).config_json());
    assert_eq!(store.load(), Config::default());
    assert_eq!(names_in(dir.path()), ["config.json"]);
    let mut config = Config {
        device: ccm_domain::backend::settings::DevicePreferences { theme: "light".into(), ..Default::default() },
        ..Default::default()
    };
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
    let legacy = json!({
        "integrations": {"preciseStatus": true},
        "ui": {"defaultTab": "terminal", "sidebarWidth": 400},
        "sessions": {"captureChats": true, "chatPaneEnabled": false, "agy": {"sandbox": true}},
    });
    write(store.path(), &legacy.to_string());
    let config = store.load();
    assert_eq!(config.ui.sidebar_width, 400, "a file with retired keys still loads");
    assert!(config.sessions.agy.sandbox);
    assert!(config.sessions.agy.auto_approve, "a partial agy object keeps autoApprove's default");
    store.save(config).unwrap_or_else(|e| panic!("save: {e}"));
    let saved: serde_json::Value = serde_json::from_str(&read(store.path())).unwrap_or_else(|e| panic!("parse: {e}"));
    assert_eq!(saved["integrations"], json!({"publishStatus": false}), "a retired key is dropped");
    for (object, key) in [("ui", "defaultTab"), ("sessions", "captureChats"), ("sessions", "chatPaneEnabled")] {
        assert!(saved[object].get(key).is_none(), "{object}.{key} is retired and dropped on save: {saved}");
    }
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

#[test]
fn an_unknown_provider_defaults_only_its_own_field() {
    let dir = temp();
    let store = ConfigStore::new(dir.path().join("config.json"));
    for unknown in [json!("gemini"), json!(7), json!(null)] {
        let doc = json!({
            "theme": "light",
            "ui": {"sidebarWidth": 400, "defaultProvider": unknown, "defaultNewProvider": unknown},
            "sessions": {"codex": {"sandbox": true}},
        });
        write(store.path(), &doc.to_string());
        let config = store.load();
        assert_eq!(config.ui.default_provider, None, "{unknown} reads as All providers");
        assert_eq!(config.ui.default_new_provider, Provider::Claude, "{unknown} reads as the default provider");
        let kept = (config.theme.as_str(), config.ui.sidebar_width, config.sessions.codex.sandbox);
        assert_eq!(kept, ("light", 400, true), "{unknown} keeps every other setting");
    }
    write(store.path(), r#"{"ui":{"defaultProvider":"agy","defaultNewProvider":"codex"}}"#);
    let config = store.load();
    assert_eq!(config.ui.default_provider, Some(Provider::Agy), "a known defaultProvider reads as itself");
    assert_eq!(config.ui.default_new_provider, Provider::Codex, "a known provider still reads as itself");
}
