//! The App hooks every window registers: the close and quit guards, the window's close, the quit
//! teardown, and links the system opens the app with. Each is a plain `fn`, as Rune's hooks are.

use ccm_domain::{CloseDecision, DeepLink, close_decision};
use rune::{CloseResponse, QuitResponse, Tx};

use super::{LinkOutcome, State};

/// `App::on_close_request` and `WindowSpec::on_close_request`: the window stays open while a session
/// it hosts is running or waits for an answer, and says why.
pub fn close_request(s: &mut State, _tx: &mut Tx) -> CloseResponse {
    match close_decision(s.hosted()) {
        CloseDecision::Allow => {
            s.close_notice = None;
            CloseResponse::Close
        }
        CloseDecision::Block(reason) => {
            s.close_notice = Some(format!("Close blocked: {}", reason.summary()));
            CloseResponse::Defer
        }
    }
}

/// `App::on_quit_request`: quitting ends every session's host, so it waits on every listed session.
pub fn quit_request(s: &mut State, _tx: &mut Tx) -> QuitResponse {
    let catalog = s.shared.catalog();
    let decision = close_decision(catalog.rows.iter().map(|r| (&r.id, r.state)));
    drop(catalog);
    match decision {
        CloseDecision::Allow => QuitResponse::Quit,
        CloseDecision::Block(reason) => {
            s.close_notice = Some(format!("Quit blocked: {}", reason.summary()));
            QuitResponse::Defer
        }
    }
}

/// `App::on_close`: the window is going, so its key leaves the open set.
pub fn on_close(s: &mut State, _tx: &mut Tx) {
    let key = s.key.clone();
    s.shared.keys().close(&key);
}

/// `App::on_quit`, once in every open window: it runs on the UI thread before any window closes and before
/// either exit path (rune app.rs:950-962, quit.rs:120-131), so the backend stops while the state is alive.
pub fn on_quit(s: &mut State, _tx: &mut Tx) {
    s.shutdown();
    // A headless `quit_request` keeps the script running, so only a real quit gets a deadline.
    if !rune::is_headless() {
        rune::exit_deadline(ccm_core::timing::EXIT_AFTER_FLUSH);
    }
}

/// `App::on_open_url`: a `claude-code-manager://session/<id>` link selects that session; anything else is refused and shown.
pub fn open_url(s: &mut State, url: &str, _tx: &mut Tx) {
    s.link = Some(match DeepLink::parse(url) {
        Ok(DeepLink::Session(id)) => {
            s.select(&id);
            LinkOutcome::Opened(id)
        }
        Err(err) => LinkOutcome::Refused(format!("{url}: {err}")),
    });
}
