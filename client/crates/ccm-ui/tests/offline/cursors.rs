//! The pointer over the window's controls: the hand over every enabled button (tabs, sidebar tools, filter triggers,
//! session rows), the arrow over a disabled one, and the splitter's own resize cursor.

use rune::Cursor;

use crate::support::{TestApp, cmd, cursor_over};

#[test]
fn enabled_controls_show_the_hand_and_disabled_ones_keep_the_arrow() {
    let mut app = TestApp::read_only();
    let row = format!("session:{}", app.id("inbox/dark"));
    let rt = &mut app.rt;
    for key in ["tab-sessions", "tab-bookmarks", "open-settings", "sidebar-collapse", "filter-project", "filter-tags", &row] {
        assert_eq!(cursor_over(rt, key), Cursor::Pointer, "{key}: an enabled control shows the hand (`Cx::press_cursor` at the root view)");
    }
    assert_eq!(cursor_over(rt, "sidebar-handle"), Cursor::ResizeColumn, "the splitter's own cursor wins over the hand");
    cmd(rt, '4');
    assert_eq!(cursor_over(rt, "close-idle"), Cursor::Default, "Close idle with no idle host is disabled and keeps the arrow");
}
