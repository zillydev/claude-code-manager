//! Settings → Integrations (the session status file) and About (the app, its version and build, an installed update to
//! restart into, the Rune it is built on and where it keeps its files).

use rune::{El, text};

use super::super::update::{describe, restart_button};
use super::controls::{checkbox, hint, labelled};
use super::titled;
use crate::list::paths::abbreviate;
use crate::state::{Holdup, State};
use crate::tokens::{Theme, Tone, size};

pub(super) fn integrations(s: &State, t: &Theme) -> El {
    let status = &s.shared().backend().paths().status_file;
    let file = status.file_name().unwrap_or(status.as_os_str()).to_string_lossy();
    let says = format!(
        "Writes each session's state (waiting, unread, running, background, idle) to {file} in the config folder for other \
         tools to read, and removes it when switched off."
    );
    let publish = s.config().integrations.publish_status;
    titled("settings-integrations", "Integrations", t)
        .child(checkbox("setting-publish-status", "Publish session status", publish, |c| c.integrations.publish_status ^= true, t))
        .child(hint("publish-status-hint", &says, Tone::Muted, t))
}

pub(super) fn about(s: &State, t: &Theme) -> El {
    let home = s.shared().home();
    let folder = abbreviate(&s.shared().backend().paths().config_dir.display().to_string(), home);
    // A value cut in its middle (a folder keeps its leaf) gives way before its label does.
    let value = |key: &str, v: String| {
        let says = text(v).key(key).shrink().min_w(size::ZERO).truncate_middle().font(t.font.mono_small).color(t.p.muted);
        says.selectable(true).selection_color(t.p.text_selection)
    };
    let build = s.running_build().map(|id| labelled("Build", value("about-build", format!("{} ({})", id.build, id.commit)), t));
    let offered = s.update().offered().map(|(target, holdup)| {
        let blocked = matches!(holdup, Some(Holdup::Blocked(_)));
        let row = labelled("Update", value("about-update", describe(target)), t).child(restart_button(blocked, t));
        let why = holdup.map(|holdup| match holdup {
            Holdup::Blocked(why) => hint("about-update-blocked", why, Tone::Muted, t),
            Holdup::Failed(why) => hint("about-update-failed", why, Tone::Warning, t),
        });
        rune::col().key("about-update-row").w_full().gap(t.space.xs).child(row).children(why)
    });
    titled("settings-about", "About", t)
        .child(text(crate::TITLE).key("about-name").font(t.font.control_strong).color(t.p.text))
        .child(labelled("Version", value("about-version", env!("CARGO_PKG_VERSION").to_owned()), t))
        .children(build)
        .children(offered)
        .child(labelled("Rune", value("about-rune", crate::RUNE_REV.to_owned()), t))
        .child(labelled("Config folder", value("about-config-dir", folder), t))
}
