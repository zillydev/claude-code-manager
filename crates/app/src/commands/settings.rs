//! The user's persisted settings, session metadata and last-viewed times; each change reaches every window.

use crate::terminal;
use tauri::{AppHandle, Emitter};

/// Load the user config (creating it with defaults on first run).
#[tauri::command]
pub fn get_config() -> crate::config::Config {
    crate::config::load()
}

/// Persist the user config and broadcast it to every window so they re-apply
/// the new theme/typography/behavior live.
#[tauri::command]
pub fn set_config(config: crate::config::Config, app: AppHandle) -> Result<(), String> {
    crate::config::save(&config).map_err(|e| e.to_string())?;
    let _ = app.emit("config-changed", &config);
    Ok(())
}

/// Load the session-organization metadata (creating the file on first run).
#[tauri::command]
pub fn get_session_meta() -> crate::session_meta::Stored {
    crate::session_meta::load()
}

/// Persist what a window changed in its copy of the session metadata (`meta`, edited from `base`) and broadcast the
/// stored result, which also carries other windows' edits, to every window.
#[tauri::command]
pub fn set_session_meta(
    meta: crate::session_meta::SessionMeta,
    base: crate::session_meta::SessionMeta,
    app: AppHandle,
) -> Result<crate::session_meta::Stored, String> {
    let saved = crate::session_meta::save_change(&base, meta).map_err(|e| e.to_string())?;
    let _ = app.emit("session-meta-changed", &saved);
    Ok(saved)
}

/// The frontend's per-session last-viewed map (localStorage `cm:lastViewed`), merged per
/// session by maximum across windows. Every verdict is recomputed and broadcast at once.
#[tauri::command]
pub fn set_last_viewed(
    app: AppHandle,
    map: std::collections::BTreeMap<String, i64>,
    shared: tauri::State<'_, crate::shared::Shared>,
) {
    shared.merge_last_viewed(map);
    // Otherwise a session just read shows unread again until the next poll.
    if let Some(rows) = shared.rederive(terminal::now_secs()) {
        let _ = app.emit("activity-updated", &rows);
    }
}
