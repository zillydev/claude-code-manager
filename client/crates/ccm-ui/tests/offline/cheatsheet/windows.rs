//! Multi-window shell: one WindowSpec per window, unique keys, shared services, close/quit/url gates.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rune::{AnyWindowSpec, App, AppSpec, CloseResponse, Cx, El, QuitResponse, Tx, WindowHandle, WindowSpec, col, open_window, text};

use super::tokens::{self, size, space, type_};

/// What every window shares (discovery, activity, the window registry). Each window's own
/// state holds a clone; Rune gives every window its own `S`, tree, focus and clocks.
#[derive(Clone, Default)]
pub struct Shared {
    pub registry: Arc<Mutex<Vec<Entry>>>,
}

/// One open window: its key and macOS window number (`None` until it exists, and headless).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub number: Option<u32>,
}

#[derive(Default)]
pub struct Win {
    pub shared: Shared,
    pub key: String,
    pub session: Option<String>,
    pub running: bool,
    pub confirm_close: bool,
    pub confirm_quit: bool,
    pub opened: Vec<WindowHandle>,
    pub links: Vec<String>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A key never reused in this process: Rune refuses to open a second window whose key is open.
pub fn window_key() -> String {
    format!("win-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

pub fn view(s: &Win, cx: &mut Cx<Win>) -> El {
    let p = tokens::palette(cx.system_dark());
    let title = s.session.as_deref().unwrap_or("No session");
    col()
        .key("window-root")
        .w_full()
        .h_full()
        .fill(p.bg)
        .padding(space::MD)
        .child(text(title).key("title").font(type_::TITLE).color(p.text))
}

pub fn on_close_request(s: &mut Win, _tx: &mut Tx) -> CloseResponse {
    if s.running {
        s.confirm_close = true;
        return CloseResponse::Defer;
    }
    CloseResponse::Close
}
pub fn on_quit_request(s: &mut Win, _tx: &mut Tx) -> QuitResponse {
    if s.running {
        s.confirm_quit = true;
        return QuitResponse::Defer;
    }
    QuitResponse::Quit
}
/// The confirm sheet's "Close anyway": a programmatic close skips `on_close_request`.
pub fn close_anyway(s: &mut Win, tx: &mut Tx) {
    s.confirm_close = false;
    tx.close_window();
}
pub fn on_close(s: &mut Win, _tx: &mut Tx) {
    if let Ok(mut r) = s.shared.registry.lock() {
        r.retain(|e| e.key != s.key);
    }
}
/// `ccm://session/<id>`: validate, then route; the string comes from outside the app.
pub fn on_open_url(s: &mut Win, url: &str, _tx: &mut Tx) {
    s.links.push(url.to_owned());
    if let Some(id) =
        url.strip_prefix("ccm://session/").filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        let handle = open_session_window(&s.shared, id.to_owned());
        s.opened.push(handle);
    }
}

pub fn window_spec(shared: &Shared, session: Option<String>) -> WindowSpec<Win> {
    let key = window_key();
    let state = Win { shared: shared.clone(), key: key.clone(), session, ..Win::default() };
    if let Ok(mut r) = shared.registry.lock() {
        r.push(Entry { key: key.clone(), number: None });
    }
    let registry = shared.clone();
    WindowSpec::new(key, AppSpec::new("Claude Code Manager", size::WINDOW, Win::default, view))
        .state(state)
        .on_close_request(on_close_request)
        .on_quit_request(on_quit_request)
        .on_close(on_close)
        .on_open_url(on_open_url)
        .on_window(move |w: &WindowHandle| publish_number(&registry, w))
}

/// The window number exists only once the native window does: `on_window` runs on the UI
/// thread at each native creation (never headless), so publish it from there.
fn publish_number(shared: &Shared, w: &WindowHandle) {
    if let Ok(mut r) = shared.registry.lock()
        && let Some(e) = r.iter_mut().find(|e| e.key == w.key())
    {
        e.number = w.window_number();
    }
}

/// ⌘N or a deep link: the window starts at the end of this turn; a headless binary run hosts it, an in-process one queues it.
pub fn open_session_window(shared: &Shared, session: String) -> WindowHandle {
    open_window(window_spec(shared, Some(session)))
}

#[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
/// The binary's entry: the factory's windows plus any `open_window` keep the app running.
pub fn main_multi() {
    let shared = Shared::default();
    rune::run_windows(move |_displays| -> Vec<AnyWindowSpec> { vec![window_spec(&shared, None).boxed()] });
}

#[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
/// A single-App alternative: the gates on `App` itself.
pub fn main_single() {
    App::new(AppSpec::new("Claude Code Manager", size::WINDOW, Win::default, view))
        .on_close_request(on_close_request)
        .on_quit_request(on_quit_request)
        .on_open_url(on_open_url)
        .run();
}

mod tests {
    use rune::{CloseResponse, Env, QuitResponse, Runtime, Shell};

    use super::{Shared, Win};

    fn rt(running: bool) -> Runtime<Win> {
        let state = Win { running, key: "win-test".into(), ..Win::default() };
        let mut rt = Runtime::new(state, super::view, (640.0, 400.0), Env::new(true, 2.0));
        rt.frame(0.0);
        rt
    }

    #[test]
    fn cargo_test_is_not_headless_and_open_window_returns_an_unbound_handle() {
        assert!(!rune::is_headless());
        let shared = Shared::default();
        let handle = super::open_session_window(&shared, "abc".into());
        assert!(handle.key().starts_with("win-"));
        assert_eq!(handle.window_number(), None);
        assert!(!handle.is_ready());
        assert!(handle.placement().is_none());
        assert!(handle.scale().is_none());
        // Requests queue until a host binds; with no event loop nothing binds and nothing opens.
        handle.focus();
        handle.close();
        let reg = shared.registry.lock().map(|r| r.clone()).unwrap_or_default();
        assert_eq!(reg.len(), 1);
        assert_eq!(reg[0].number, None);
    }

    #[test]
    fn window_keys_are_unique_per_call() {
        let (a, b) = (super::window_key(), super::window_key());
        assert_ne!(a, b);
    }

    #[test]
    fn close_request_hook_defers_while_running_and_close_anyway_requests_shell_close() {
        let mut rt = rt(true);
        let mut resp = CloseResponse::Close;
        rt.update(|s, tx| resp = super::on_close_request(s, tx));
        assert_eq!(resp, CloseResponse::Defer);
        assert!(rt.state.confirm_close);
        assert_eq!(rt.shell_request, None);
        rt.update(super::close_anyway);
        assert_eq!(rt.shell_request, Some(Shell::Close));
    }

    #[test]
    fn close_request_hook_closes_when_idle() {
        let mut rt = rt(false);
        let mut resp = CloseResponse::Defer;
        rt.update(|s, tx| resp = super::on_close_request(s, tx));
        assert_eq!(resp, CloseResponse::Close);
    }

    #[test]
    fn quit_request_hook_defers_while_running_and_tx_quit_outranks_close() {
        let mut rt = rt(true);
        let mut resp = QuitResponse::Quit;
        rt.update(|s, tx| resp = super::on_quit_request(s, tx));
        assert_eq!(resp, QuitResponse::Defer);
        assert!(rt.state.confirm_quit);
        rt.update(|_, tx| {
            tx.close_window();
            tx.quit();
        });
        assert_eq!(rt.shell_request, Some(Shell::Quit));
    }

    #[test]
    fn open_url_hook_validates_and_opens_a_session_window() {
        let mut rt = rt(false);
        rt.update(|s, tx| super::on_open_url(s, "ccm://session/abc-123", tx));
        rt.update(|s, tx| super::on_open_url(s, "ccm://session/../etc", tx));
        assert_eq!(rt.state.links.len(), 2);
        assert_eq!(rt.state.opened.len(), 1);
        assert_eq!(rt.state.opened[0].window_number(), None);
    }

    #[test]
    fn tx_open_url_records_https_and_refuses_app_schemes() {
        let mut rt = rt(false);
        let mut custom = Ok(());
        rt.update(|_, tx| {
            let _ = tx.open_url("https://example.com/docs");
            custom = tx.open_url("ccm://session/abc");
        });
        assert!(custom.is_err());
        assert_eq!(rt.take_url_requests(), ["https://example.com/docs"]);
    }
}
