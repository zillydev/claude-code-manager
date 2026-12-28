//! The App hooks every window registers: the close and quit guards, the window's close and focus, the quit teardown,
//! links the system opens the app with, and the File menu's New Window. Each is a plain `fn`, as Rune's hooks are.

use ccm_core::Command;
use rune::{CloseResponse, QuitResponse, Tx};

use super::State;

pub fn close_request(_s: &mut State, _tx: &mut Tx) -> CloseResponse {
    CloseResponse::Close
}

/// A restart into an installed update quits at once: shutdown detaches from the daemon, whose sessions keep running.
pub fn quit_request(s: &mut State, _tx: &mut Tx) -> QuitResponse {
    if s.is_restarting_for_update() {
        return QuitResponse::Quit;
    }
    let remotes: Vec<String> = s.shared.remote_labels();
    if s.may_quit(&remotes) { QuitResponse::Quit } else { QuitResponse::Defer }
}

pub fn on_close(s: &mut State, _tx: &mut Tx) {
    s.chat_closing();
    s.stop_reading();
    s.close_transcript();
    s.end_log();
    s.shared.send(Command::WindowClosed { key: s.key.to_string() });
    s.shared.close_window(&s.key);
}

/// `App::on_focus`: a link with no better window goes to the window focused last, and so does a blocked quit's dialog.
/// Only a focused window reads what it shows, so taking focus at a session's bottom marks it read. A window losing focus
/// closes its menus, as native menus do.
pub fn on_focus(s: &mut State, focused: bool, tx: &mut Tx) {
    if !s.shared.accept_focus(&s.key, focused) {
        tx.live_only();
        return;
    }
    let read = if focused { false } else { s.stop_reading() };
    s.window_focused = focused;
    if focused {
        s.shared.focused(&s.key);
        s.shared.send(Command::WindowFocused { key: s.key.to_string() });
        s.chat_refocused();
        s.follow_update(true, tx);
    } else {
        s.shared.send(Command::WindowBlurred { key: s.key.to_string() });
        s.close_menu();
    }
    if !(read | s.follow_reading()) {
        tx.live_only();
    }
}

/// Rune visits every main window. The final draft must enter the queue before the single shutdown.
pub fn on_quit(s: &mut State, _tx: &mut Tx) {
    s.shared.stop_first_sends();
    s.chat_closing();
    s.stop_reading();
    if !s.shared.last_flush(&s.key) {
        return;
    }
    s.shutdown();
    // A headless `quit_request` keeps the script running, so only a real quit gets a deadline.
    if rune::quitting() && !rune::is_headless() {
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
