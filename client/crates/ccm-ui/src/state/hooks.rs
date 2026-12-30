//! Native lifecycle and application services shared by every independent window.
use super::{Leaving, State, WindowEvent};
use crate::WindowShell;
use ccm_domain::{Command, window::WindowKind};
use rune::{CloseResponse, QuitResponse, Tx};

pub fn setup(s: &mut WindowShell, waker: rune::Waker) {
    s.shared.set_waker(&s.key, waker.clone());
    if s.kind().capabilities().hosts_sessions {
        s.shared.send(Command::WindowOpened { key: s.key.to_string(), window_number: None });
    }
    s.body.controller_mut().setup(waker);
    s.shared.load_once();
}

pub fn poll(s: &mut WindowShell, now: f64, tx: &mut Tx) -> bool {
    s.shared.absorb();
    let number = s.shared.window_number(&s.key);
    let mut changed = s.number != number;
    if changed {
        s.number = number;
        if s.kind().capabilities().hosts_sessions
            && let Some(n) = number
        {
            s.shared.send(Command::WindowOpened { key: s.key.to_string(), window_number: Some(i64::from(n)) });
        }
    }
    let scheme = crate::tokens::color_scheme(&s.shared.config().theme);
    if s.scheme != Some(scheme) {
        s.scheme = Some(scheme);
        tx.set_color_scheme(scheme);
    }
    if s.shared.updates().follow(false, tx) {
        s.shared.update_moved(&s.key);
    }
    changed |= s.body.controller_mut().refresh(tx);
    for event in s.shared.take_inbox(&s.key) {
        match event {
            WindowEvent::RestartForUpdate => s.restart_for_update(tx),
            event => s.dispatch(event),
        }
        changed = true;
    }
    changed |= s.body.controller_mut().poll(now, tx);
    if let Some(leaving) = s.body.controller_mut().take_leaving() {
        s.leave(leaving, tx);
        changed = true;
    }
    s.shared.set_drafts(&s.key, s.body.controller().has_drafts());
    let controller = s.body.controller();
    if let Some(title) = controller.title()
        && s.title.as_ref() != Some(&title)
    {
        tx.set_title(title.clone());
        s.title = Some(title);
    }
    if let Some(state) = controller.relaunch_state() {
        s.shared.set_relaunch_state(&s.key, state);
    }
    changed
}

pub fn close_request(s: &mut WindowShell, tx: &mut Tx) -> CloseResponse {
    s.body.controller_mut().close_request(tx)
}

pub fn quit_request(s: &mut WindowShell, _tx: &mut Tx) -> QuitResponse {
    let ready = s.shared.updates().restarting() || !s.held_by_drafts(Leaving::Quit) && s.may_quit(&s.shared.remote_labels());
    if ready { QuitResponse::Quit } else { QuitResponse::Defer }
}

pub fn on_close(s: &mut WindowShell, _tx: &mut Tx) {
    s.cancel_guard();
    s.body.controller_mut().on_close();
    if s.kind().capabilities().hosts_sessions {
        s.shared.send(Command::WindowClosed { key: s.key.to_string() });
    }
    s.shared.close_window(&s.key);
}

pub fn on_focus(s: &mut WindowShell, focused: bool, tx: &mut Tx) {
    if !s.shared.accept_focus(&s.key, focused) {
        tx.live_only();
        return;
    }
    if focused {
        s.shared.focused(&s.key);
        if s.shared.updates().follow(true, tx) {
            s.shared.update_moved(&s.key);
        }
    }
    if s.kind().capabilities().hosts_sessions {
        let key = s.key.to_string();
        s.shared.send(if focused { Command::WindowFocused { key } } else { Command::WindowBlurred { key } });
    }
    s.body.controller_mut().on_focus(focused, tx);
}

pub fn on_quit(s: &mut WindowShell, _tx: &mut Tx) {
    s.shared.stop_first_sends();
    s.body.controller_mut().on_quit();
    if !s.shared.last_flush(&s.key) {
        return;
    }
    s.shutdown();
    if rune::quitting() && !rune::is_headless() {
        rune::exit_deadline(ccm_core::timing::EXIT_AFTER_FLUSH);
    }
}

pub fn on_reopen(s: &mut WindowShell, visible: bool, _tx: &mut Tx) -> bool {
    if visible || !s.shared.is_oldest(&s.key) {
        return false;
    }
    s.open_kind(WindowKind::dock_reopen_kind());
    true
}

pub fn open_url(s: &mut WindowShell, url: &str, _tx: &mut Tx) {
    s.shared.send(Command::OpenUrl { url: url.to_owned() });
}

impl State {
    pub(crate) fn session_focus(&mut self, focused: bool, tx: &mut Tx) {
        let read = !focused && self.stop_reading();
        self.window_focused = focused;
        if focused {
            self.chat_refocused();
            self.sync_update();
        } else {
            self.close_menu();
        }
        if !(read | self.follow_reading()) {
            tx.live_only();
        }
    }
    pub(crate) fn session_close(&mut self) {
        self.session_quit();
        self.close_transcript();
        self.end_log();
    }
    pub(crate) fn session_quit(&mut self) {
        self.chat_closing();
        self.stop_reading();
    }
}
