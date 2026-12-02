//! rune-kit's Markdown and DiffView draw inside the detail pane.

use ccm_core::fake::SESSION_IDS;

use crate::support::{click, elements, runtime};

#[test]
fn the_markdown_summary_follows_the_selection() {
    let mut rt = runtime("idle");
    assert!(elements(&rt).texts_under("detail-md").iter().any(|t| t.contains("Select a session")));
    click(&mut rt, &format!("session:{}", SESSION_IDS[0]));
    let tree = elements(&rt);
    let texts = tree.texts_under("detail-md");
    assert!(texts.iter().any(|t| t.contains("Fix the flaky login test")), "{texts:?}");
}

#[test]
fn the_diff_lists_the_loaded_titles_as_added_lines() {
    let rt = runtime("idle");
    let tree = elements(&rt);
    assert!(tree.has("kit-diff"), "DiffView mounts under its key");
    let texts = tree.texts_under("changes");
    for title in ["Fix the flaky login test", "Add dark mode to settings", "Profile the discovery cache"] {
        assert!(texts.iter().any(|t| t.contains(title)), "{title} missing from {texts:?}");
    }
}
