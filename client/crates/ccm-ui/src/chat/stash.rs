//! Pure logic for the composer's Prompt Stash panel: row selection, preview extraction, relative timestamps,
//! footer key hints and missing-attachment summaries.

use ccm_domain::backend::composer::{StashAttachment, StashEntry};

use crate::chat::attach::size_label;

/// The open stash popover's highlight state (by entry id so selection survives sync or drops).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StashPanel {
    active: Option<String>,
}

impl StashPanel {
    /// Opens on the newest entry (`entries[0]`).
    pub fn open(entries: &[StashEntry]) -> StashPanel {
        StashPanel { active: entries.first().map(|e| e.id.clone()) }
    }

    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn hover(&mut self, id: &str) {
        self.active = Some(id.to_owned());
    }

    /// Moves the highlight `down` or up, clamping at the ends.
    pub fn step(&mut self, entries: &[StashEntry], down: bool) {
        if entries.is_empty() {
            self.active = None;
            return;
        }
        let at = self.active.as_ref().and_then(|a| entries.iter().position(|e| e.id == *a));
        let next = match (at, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1).min(entries.len().saturating_sub(1)),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.active = entries.get(next).map(|e| e.id.clone());
    }

    /// Ensures the active id still points to a row in `entries`, preferring the same index if the prior active dropped.
    pub fn clamp(&mut self, entries: &[StashEntry], fallback_index: Option<usize>) {
        if entries.is_empty() {
            self.active = None;
            return;
        }
        if self.active.as_ref().is_some_and(|a| entries.iter().any(|e| e.id == *a)) {
            return;
        }
        let at = fallback_index.unwrap_or(0).min(entries.len().saturating_sub(1));
        self.active = entries.get(at).map(|e| e.id.clone());
    }

    /// The currently highlighted entry, falling back to the first entry.
    pub fn active_entry<'a>(&self, entries: &'a [StashEntry]) -> Option<&'a StashEntry> {
        self.active.as_ref().and_then(|a| entries.iter().find(|e| e.id == *a)).or_else(|| entries.first())
    }
}

/// Primary and optional secondary preview lines for a stashed entry; `is_image_only` is true when text is blank.
pub fn preview_lines(entry: &StashEntry) -> (String, Option<String>, bool) {
    let lines: Vec<&str> = entry.text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    match lines.as_slice() {
        [] => {
            let n = entry.attachments.len();
            let label = if n == 1 { "Image-only draft (1 attachment)".to_owned() } else { format!("Image-only draft ({n} attachments)") };
            (label, None, true)
        }
        [one] => ((*one).to_owned(), None, false),
        [first, rest @ ..] => ((*first).to_owned(), Some(rest.join(" ")), false),
    }
}

/// Label for an attachment chip inside a stashed row.
pub fn attachment_label(a: &StashAttachment, index: usize) -> (String, String) {
    let name = a.name.clone().unwrap_or_else(|| format!("Image {}", index + 1));
    (name, size_label(a.bytes))
}

/// Compact relative timestamp for a stashed entry (`Just now`, `2m ago`, `1h ago`, `3d ago`).
pub fn relative_time(at_ms: i64, now_ms: i64) -> String {
    let secs = (now_ms - at_ms).max(0) / 1000;
    match secs {
        0..45 => "Just now".to_owned(),
        45..3600 => format!("{}m ago", (secs / 60).max(1)),
        3600..86_400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// The toolbar chip's tooltip.
pub fn chip_tooltip(count: usize) -> String {
    if count == 1 { "1 stashed prompt (⌘S)".to_owned() } else { format!("{count} stashed prompts (⌘S)") }
}

/// The popover's footer shortcut hints, adapting to whether the composer already holds a draft.
pub fn foot(has_draft: bool) -> &'static str {
    if has_draft {
        "↑↓ navigate · ↵ swap with draft · ⌘⌫ drop · Esc close"
    } else {
        "↑↓ navigate · ↵ pop to composer · ⌫ drop · Esc close"
    }
}

/// User-facing warning when one or more stashed attachment blobs could not be read from disk on restore.
pub fn missing_warning(has_text: bool, restored_images: usize, missing: &[String]) -> String {
    if !has_text && restored_images == 0 {
        return "Could not restore stashed images — files missing from stash cache.".to_owned();
    }
    match missing {
        [one] => format!("Restored draft — 1 attachment could not be found ({one})."),
        many => format!("Restored draft — {} attachments could not be found ({}).", many.len(), many.join(", ")),
    }
}

/// The line when a draft's images were gone from disk as its box opened.
pub fn draft_missing_warning(missing: &[String]) -> String {
    match missing {
        [one] => format!("1 image of this draft could not be found ({one})."),
        many => format!("{} images of this draft could not be found ({}).", many.len(), many.join(", ")),
    }
}

/// The line when a draft's image failed to read with `why`, and a later read may pass.
pub fn draft_unread_warning(name: &str, why: &str) -> String {
    format!("Couldn't read {name} ({why}). It stays in this draft; open the session again to retry.")
}

/// The line when a send would leave behind the draft's images that are not read yet.
pub const IMAGES_UNREAD: &str = "This draft's images are not loaded yet. Send again in a moment, or send without them.";

/// Why a restore was called off: `name` failed to read with `why`, and a later read may pass.
pub fn unread_warning(name: &str, why: &str) -> String {
    format!("Stash kept: couldn't read {name} ({why}). Restore it again to retry, or to get the rest without it.")
}

/// What a second restore gave without the images it still could not read.
pub fn kept_warning(unread: &[String]) -> String {
    format!("Restored without {}. The stash is kept.", unread.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, text: &str, attachments: usize) -> StashEntry {
        let attachments = (0..attachments)
            .map(|i| StashAttachment {
                blob: format!("{i}.png"),
                name: Some(format!("img-{i}.png")),
                media_type: "image/png".into(),
                bytes: 1024,
            })
            .collect();
        StashEntry { id: id.into(), text: text.into(), attachments, at_ms: 0 }
    }

    #[test]
    fn panel_steps_hovers_and_clamps_highlight() {
        let entries = vec![entry("a", "first", 0), entry("b", "second", 0), entry("c", "third", 0)];
        let mut p = StashPanel::open(&entries);
        assert_eq!(p.active(), Some("a"));
        p.step(&entries, false);
        assert_eq!(p.active(), Some("a"), "clamps at top");
        p.step(&entries, true);
        assert_eq!(p.active(), Some("b"));
        p.step(&entries, true);
        p.step(&entries, true);
        assert_eq!(p.active(), Some("c"), "clamps at bottom");
        p.hover("b");
        assert_eq!(p.active(), Some("b"));

        let shorter = vec![entry("a", "first", 0), entry("c", "third", 0)];
        p.clamp(&shorter, Some(1));
        assert_eq!(p.active(), Some("c"), "keeps neighbor at same index after drop");
        p.clamp(&[], None);
        assert_eq!(p.active(), None);
    }

    #[test]
    fn preview_handles_single_multi_and_image_only() {
        assert_eq!(preview_lines(&entry("1", "hello world", 0)), ("hello world".into(), None, false));
        assert_eq!(
            preview_lines(&entry("2", "first line\n\nsecond line\nthird", 0)),
            ("first line".into(), Some("second line third".into()), false)
        );
        assert_eq!(preview_lines(&entry("3", "   ", 1)), ("Image-only draft (1 attachment)".into(), None, true));
        assert_eq!(preview_lines(&entry("4", "", 2)), ("Image-only draft (2 attachments)".into(), None, true));
    }

    #[test]
    fn relative_time_and_missing_warning_format_cleanly() {
        assert_eq!(relative_time(100_000, 110_000), "Just now");
        assert_eq!(relative_time(0, 120_000), "2m ago");
        assert_eq!(relative_time(0, 7_200_000), "2h ago");
        assert_eq!(relative_time(0, 3 * 86_400_000), "3d ago");
        assert_eq!(missing_warning(true, 1, &["broken.png".into()]), "Restored draft — 1 attachment could not be found (broken.png).");
        assert_eq!(missing_warning(false, 0, &["broken.png".into()]), "Could not restore stashed images — files missing from stash cache.");
    }
}
