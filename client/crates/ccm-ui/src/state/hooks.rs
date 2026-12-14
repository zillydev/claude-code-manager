//! The App hooks every window registers: the close and quit guards, the window's close and focus, the quit teardown,
//! links the system opens the app with, and the File menu's New Window. Each is a plain `fn`, as Rune's hooks are.

use ccm_core::Command;
use rune::{CloseResponse, QuitResponse, Tx};

use super::State;

/// `App::on_close_request`: ⌘W, the close button and Window › Close. Another open window takes over this one's hosts;
/// the last window stays open while any host is running or waits for an answer, and its dialog asks.
pub fn close_request(s: &mut State, _tx: &mut Tx) -> CloseResponse {
    if s.may_close() { CloseResponse::Close } else { CloseResponse::Defer }
}

/// `App::on_quit_request`: quitting ends every host, so any busy one in the app holds it.
pub fn quit_request(s: &mut State, _tx: &mut Tx) -> QuitResponse {
    if s.may_quit() { QuitResponse::Quit } else { QuitResponse::Defer }
}

/// `App::on_close`: the router moves the window's hosts home to a window that stays (or, for the last, ends them), and
/// its key and slot leave the shared registry.
pub fn on_close(s: &mut State, _tx: &mut Tx) {
    s.chat_closing();
    s.close_transcript();
    s.shared.send(Command::WindowClosed { key: s.key.to_string() });
    s.shared.close_window(&s.key);
}

/// `App::on_focus`: a link with no better window goes to the window focused last, and so does a blocked quit's dialog.
/// Only a focused window reads what it shows, so taking focus marks its session read. A window losing focus closes its
/// menus, as native menus do.
pub fn on_focus(s: &mut State, focused: bool, tx: &mut Tx) {
    s.window_focused = focused;
    if focused {
        s.shared.focused(&s.key);
        s.shared.send(Command::WindowFocused { key: s.key.to_string() });
        s.chat_refocused();
        s.hold_active();
        s.seen_active();
    } else {
        s.shared.send(Command::WindowBlurred { key: s.key.to_string() });
        s.close_menu();
    }
    tx.live_only();
}

/// `App::on_quit`, once in every open window: it runs on the UI thread before any window closes and before
/// either exit path (rune app.rs:950-962, quit.rs:120-131), so the backend stops while the state is alive.
pub fn on_quit(s: &mut State, _tx: &mut Tx) {
    s.chat_closing();
    s.shutdown();
    // A headless `quit_request` keeps the script running, so only a real quit gets a deadline.
    if !rune::is_headless() {
        rune::exit_deadline(ccm_core::timing::EXIT_AFTER_FLUSH);
    }
}

/// File › New Window (⌘N), the native menu item: it takes ⌘N when no window is key, as after a Dock click on a Space
/// that shows none of the app's windows, where no window's `on_key` hears it.
pub fn new_window(s: &mut State, _tx: &mut Tx) {
    s.open_window();
}

/// `App::on_open_url`: the backend's router parses the link and answers with the window to show it in, or a refusal.
pub fn open_url(s: &mut State, url: &str, _tx: &mut Tx) {
    s.shared.send(Command::OpenUrl { url: url.to_owned() });
}
