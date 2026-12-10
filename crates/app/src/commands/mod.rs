//! The app's Tauri commands, by domain; `lib.rs` registers each by its submodule path, which carries the
//! command's generated handler.

pub(crate) mod files;
pub(crate) mod find;
pub(crate) mod open;
pub(crate) mod sessions;
pub(crate) mod settings;
mod tail_gate;
pub(crate) mod terminal;

use claude_code_manager_core::store::paths::Roots;
use tauri::{AppHandle, Manager};

pub use open::WatcherState;
pub use sessions::SessionActivity;
pub(crate) use terminal::{busy_with, plan_claude, valid_id, Plan};

/// Claude Code's and Antigravity CLI's session roots; an error only when neither can be located. Codex sessions are
/// the Rune client's alone.
pub fn session_roots() -> Result<Roots, String> {
    let roots = Roots { codex: None, ..Roots::from_env() };
    if roots.is_empty() {
        return Err("could not locate ~/.claude or ~/.gemini/antigravity-cli".into());
    }
    Ok(roots)
}

/// Focus a window by label — used by the "switch to it" button when a session
/// is already open in another window. On macOS this jumps to that window's Space.
#[tauri::command]
pub fn focus_window(label: String, app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(&label) {
        w.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}
