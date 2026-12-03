//! Settings → Integrations (the session status file) and About (the app, its version, the Rune it is built on and
//! where it keeps its files).

use rune::{El, text};

use super::controls::{checkbox, hint, labelled};
use super::titled;
use crate::list::paths::abbreviate;
use crate::state::State;
use crate::tokens::{Theme, Tone};

/// The status file this app writes when its backend does not say: its own, apart from the Tauri app's.
const STATUS_FILE: &str = "session-status.rune.json";

pub(super) fn integrations(s: &State, t: &Theme) -> El {
    let paths = s.shared().backend().paths();
    let file =
        paths.as_ref().and_then(|p| p.status_file.file_name()).map_or_else(|| STATUS_FILE.to_owned(), |f| f.to_string_lossy().into_owned());
    let says = format!(
        "Writes each session's state (running, unread, idle) to {file} in the config folder for other tools to read, and \
         removes it when switched off. The Tauri app writes session-status.json, so the two never share a file."
    );
    let publish = s.config().integrations.publish_status;
    titled("settings-integrations", "Integrations", t)
        .child(checkbox("setting-publish-status", "Publish session status", publish, |c| c.integrations.publish_status ^= true, t))
        .child(hint("publish-status-hint", &says, Tone::Muted, t))
}

pub(super) fn about(s: &State, t: &Theme) -> El {
    let home = s.shared().home();
    let folder = s.shared().backend().paths().map_or_else(
        || "None: this backend keeps everything in memory".to_owned(),
        |p| abbreviate(&p.config_dir.display().to_string(), home),
    );
    let value = |key: &str, v: String| {
        text(v).key(key).shrink().truncate().selectable(true).selection_color(t.p.text_selection).font(t.font.mono_small).color(t.p.muted)
    };
    titled("settings-about", "About", t)
        .child(text(crate::TITLE).key("about-name").font(t.font.control_strong).color(t.p.text))
        .child(labelled("Version", value("about-version", env!("CARGO_PKG_VERSION").to_owned()), t))
        .child(labelled("Rune", value("about-rune", crate::RUNE_REV.to_owned()), t))
        .child(labelled("Config folder", value("about-config-dir", folder), t))
}
