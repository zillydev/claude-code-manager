//! Opening another window and requesting focus for it through `rune::open_window` in process: no event loop
//! runs, so the handle is never bound and has no native window, and nothing panics. Whether Rune focuses the
//! window or reports its number is a real-window check, not one these tests make.

use crate::support::{click, elements, runtime};

#[test]
fn new_window_opens_a_handle_keyed_by_the_next_nonce() {
    let mut rt = runtime("idle");
    click(&mut rt, "new-window");
    let opened: Vec<(String, String, Option<u32>)> =
        rt.state.opened().iter().map(|w| (w.key.to_string(), w.handle.key().to_owned(), w.handle.window_number())).collect();
    assert_eq!(opened, [("window#2".to_owned(), "window#2".to_owned(), None)]);
    let tree = elements(&rt);
    assert!(tree.has("window-2"), "the opened window is listed");
    assert_eq!(tree.text("window-keys"), Some("Open: main#1, window#2"));
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["main#1", "window#2"]);
}

#[test]
fn each_new_window_gets_a_fresh_nonce() {
    let mut rt = runtime("idle");
    let mut keys = Vec::new();
    rt.update(|s, _| keys = (0..3).map(|_| s.open_window().to_string()).collect());
    assert_eq!(keys, ["window#2", "window#3", "window#4"]);
}

#[test]
fn a_focus_request_is_recorded_for_the_pressed_window() {
    let mut rt = runtime("idle");
    click(&mut rt, "new-window");
    click(&mut rt, "new-window");
    click(&mut rt, "focus-3");
    assert_eq!(rt.state.focused().map(ToString::to_string).as_deref(), Some("window#3"));
    assert_eq!(elements(&rt).text_in("window-3", "label"), Some("window#3 (focus requested)"));
}
