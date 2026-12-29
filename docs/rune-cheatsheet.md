# Rune cheatsheet (rev `d863b17d`)

Pinned rev: `d863b17daada7febeef70c403af82218b6abe9e6`, toolchain `1.99.1`, for the `client/` workspace (`ccm-domain`, `ccm-core`, `ccm-ui`, `ccm-app`). Citations are `path:line` under `crates/rune/src/` unless they name another crate (`rune-kit-core/src/…`, `rune-core/src/…`, `rune-edit/src/…`) or a README; §1's and §7's are at this rev, the rest at `9adfeafe` and not yet re-checked (their `rune-kit-core` paths are current, their line numbers are not). Snippets outside the repo-compiled sections compiled clean under `cargo clippy --all-targets -- -D warnings` (with `unwrap_used`/`expect_used` denied, tests included) at `86df731b` on 2026-12-03, in a scratch crate using `client/`'s pins and `[patch.crates-io]` block, and have not been recompiled at this rev. The multi-window (§3), Markdown (§7), DiffView (§8) and tokens (§13) snippets, with the tests behind their **Verified** lines, are compiled in the repo as `client/crates/ccm-ui/tests/offline/cheatsheet.rs` and its `cheatsheet/` modules (clean at this rev on 2026-12-10), so `cargo clippy --workspace --all-targets` and `cargo test -p ccm-ui` keep them honest; edit the two together. Signature listings (blocks whose lines end in a `// path:line` comment) quote Rune's own declarations and are not compiled. **Verified** marks a behaviour that passed as an in-process `cargo test` (the repo's tests at this rev on 2026-12-10, the rest at `86df731b` on 2026-12-03); **verified in Switchboard** marks one the beeper-clone client verified at `86df731b` (2026-11-28 to 2026-12-02); everything else is read from source. Bumping the rev invalidates this file: re-check every signature.

Rune is pre-release: about four app-visible breaking changes a week, no semver, PRs refused. Never guess an API; grep `crates/rune/README.md` and the source (`~/.cargo/git/checkouts/rune-*/d863b17`). The plan this serves is `docs/specs/2026-12-03-rust-rune-plan.md`.

## 1. Dependency pinning

```toml
# client/Cargo.toml [workspace.dependencies]
rune = { git = "https://github.com/anomalyco/rune", rev = "d863b17daada7febeef70c403af82218b6abe9e6", features = ["native-file-dialog"] }
rune-kit = { git = "https://github.com/anomalyco/rune", rev = "d863b17daada7febeef70c403af82218b6abe9e6" }
rune-notify = { git = "https://github.com/anomalyco/rune", rev = "d863b17daada7febeef70c403af82218b6abe9e6" }

# Cargo never inherits a dependency's [patch]: all 5, same URL + rev as `rune`.
[patch.crates-io]
wgpu-hal = { git = "https://github.com/anomalyco/rune", rev = "d863b17daada7febeef70c403af82218b6abe9e6" }
naga = { git = "https://github.com/anomalyco/rune", rev = "d863b17daada7febeef70c403af82218b6abe9e6" }
winit = { git = "https://github.com/anomalyco/rune", rev = "d863b17daada7febeef70c403af82218b6abe9e6" }
sctk-adwaita = { git = "https://github.com/anomalyco/rune", rev = "d863b17daada7febeef70c403af82218b6abe9e6" }
parley_engine = { git = "https://github.com/anomalyco/rune", rev = "d863b17daada7febeef70c403af82218b6abe9e6" }

# client/crates/ccm-ui/Cargo.toml: Markdown sits behind rune-kit's `markdown` feature.
[dependencies]
rune = { workspace = true }
rune-kit = { workspace = true, features = ["markdown", "mermaid"] }
```

- Only `ccm-ui` and `ccm-app` name `rune*`; `ccm-domain` and `ccm-core` have no `rune*` edge of any kind. `ccm-core`'s backend waker is its own `Arc<dyn Fn() + Send + Sync>`, the same type as `rune::Waker` (`rune-core/src/lib.rs:85`), so Rune's waker passes straight through without a dependency.
- `rune-kit` is a facade over `rune-kit-core` (`rune-kit/src/lib.rs:11`, `pub use rune_kit_core::*`), where all its source lives; each `rune-kit` feature forwards to `rune-kit-core`'s.
- **Gotcha:** rune-kit's default feature is `syntax` only (`rune-kit/Cargo.toml:15`); `Markdown`, `MarkdownStyle` and `rune_kit::markdown` exist only with `markdown` (`rune-kit/Cargo.toml:24`, `rune-kit-core/src/lib.rs:31-32,195-200`), which pulls `pulldown-cmark` 0.13. `rune_kit::diff` needs no feature (`rune-kit-core/src/lib.rs:27`). Add the feature at the crate (`workspace = true, features = [...]`) so the workspace pin stays identical to `rune`'s.
- Every Rune line (`rune`, `rune-kit`, `rune-notify`, each patch) must name the same URL and rev, or Cargo builds two Rune copies with mismatched types (`crates/rune/README.md:43-45`). The patch list mirrors Rune's root `Cargo.toml:138-177`; on a bump, diff it and look for ``Patch `…` was not used in the crate graph`` (`README.md:59-71`). `winit` and `sctk-adwaita` must be patched together (`README.md:36-37`). Rune's AccessKit forks (`rune-accesskit-*`) and `tiny-skia-path` are path dependencies inside Rune and take no patch entry; a leftover `accesskit_*` entry must be deleted (`README.md:37-39`).
- **Gotcha (verified in Switchboard):** headless tooling (`--snap`/`--tree`/`--script`) exists only when `rune` compiles with `debug_assertions` or `features = ["tooling"]` (`tooling/args.rs:207-209`). `debug-assertions = false` under `[profile.dev.package.rune]` makes `is_headless()` false and every "headless" run open a real window and Dock icon. `rune` also reads `cfg(debug_assertions)` fields of `rune-image` (`runtime/frame.rs:656`), so the Rune crates must agree. `client/scripts/check-structure.sh` and `profiles.sha256` lock the dev profile; `rune::tooling::flags()` is empty when tooling is compiled out, so a unit test can assert it lists `--snap`.

## 2. App skeleton

```rust
pub struct AppSpec<S: 'static> {            // tooling.rs:17-51
    pub title: &'static str, pub size: (f32, f32), pub min_size: Option<(f32, f32)>,
    pub init: fn() -> S, pub view: fn(&S, &mut Cx<S>) -> El,
    pub scenes: &'static [(&'static str, fn(&mut S))],
    pub fonts: &'static [&'static [u8]], pub families: (&'static str, &'static str),
    pub setup: Option<fn(&mut S, Waker)>,                 // once, with a cross-thread waker
    pub poll: Option<fn(&mut S, f64, &mut Tx) -> bool>,   // start of every frame; true = state changed
    pub on_key: Option<fn(&mut S, &KeyEvent, &mut Tx) -> bool>,
}
pub fn run<S: 'static>(spec: AppSpec<S>);                 // tooling.rs:428; = App::new(spec).run()
```

All hooks are plain `fn` pointers: they cannot capture, so what a hook needs lives in `S`. `AppSpec::new(title, size, init, view)` (`tooling.rs:56`) fills the rest; per-window state that `init: fn() -> S` cannot carry goes through `App::init(closure)` (`app/run.rs:8`) or `WindowSpec::state(s)` (`window/spec.rs:675`).

Press handlers take any `IntoPressHandler` (`el/handlers/into_press.rs:73`): `.on_press(|s: &mut S| …)`, `.on_press(|s: &mut S, tx: &mut Tx| …)` (annotate both, or the closure's lifetimes don't infer), a `fn(&mut S, &mut Tx)` such as `State::confirm_guard`, or a `TxHandler`. A state-independent one is `TxHandler::any(|tx| …)`: a bare `|tx: &mut Tx|` binds `S = Tx` and panics on downcast. `on_background_press`, `on_double_press` and `chain_on_press` take the same (`el/handlers.rs:62-111`).

### External events: `setup` waker + `poll` drain

The one mechanism that works the same in a window, the headless CLI and `Runtime` tests. The CLI drivers' reader threads push, then call the waker; `poll` drains on the UI thread before input routes (`tooling.rs:37-45`).

```rust
fn setup(s: &mut State, waker: Waker) {
    s.feed.set_waker(waker);
}
pub fn poll(s: &mut State, _now: f64, _tx: &mut Tx) -> bool {
    let new = s.feed.drain();
    if new.is_empty() {
        return false;
    }
    s.lines.extend(new);
    true
}
pub fn on_quit(s: &mut State, _tx: &mut Tx) {
    s.feed.shutdown();
}

pub fn spec() -> AppSpec<State> {
    AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        scenes: &[("full", |s| s.lines = vec!["a".into(), "b".into()])],
        ..AppSpec::new("Claude Code Manager", size::PANE, State::default, view)
    }
}
```

- **Verified:** a push from another thread followed by `rt.frame(0.0)` lands in state under `headless_runtime`. Return `false` from `poll` when nothing the view reads changed, or the window redraws for nothing.
- `App::headless_runtime` gives `setup` a waker routed through the app's `AppHandle` queue and drains that queue at the start of each `rt.frame` (`playground/testing.rs:8-28`, `runtime/api/frame.rs:12`); tests drive time with `rt.frame(dt)`, which runs `poll`.
- `App::handle() -> AppHandle<S>` (`app.rs:544`) is `Clone + Send + Sync`: `update` (`app/handle.rs:147`), `update_if` (`:159`), `wake` (`:27`), `open` (`:34`), `focus` (`:48`), `close` (`:72`), `quit` (`:90`). Under `headless_runtime` an `AppHandle::update` lands on the next `rt.frame`, as the headless CLI drains the queue before each frame; a plain `Runtime::new` has no handle. Prefer the `poll` drain for backend events.

### Lifecycle hooks (`App`, `app/hooks.rs`)

```rust
pub fn launch() {
    let app = App::new(spec()).on_quit(on_quit);
    let handle = app.handle();
    let app = app.on_ready(move |_w: &rune::WindowHandle| {
        handle.update(|s: &mut State, _tx: &mut Tx| s.feed.push("sessions discovered".into()));
    });
    app.run();
}
```

- `on_ready(FnMut(&WindowHandle))` (`app/hooks.rs:650`) runs after the first frame. Headless runs skip it unless `--realtime` (`tooling/headless/windows.rs:162`; verified in Switchboard). Start watchers, discovery and CLI hosts here, so `--snap`/`--tree` never spawn `claude` or `agy`.
- `on_quit` (`app/hooks.rs:287`), `on_close` (`:270`), `on_close_request` (`:253`), `on_quit_request` (`app/quit_request.rs:112`), `on_open_url` (`app/hooks.rs:452`), `on_reopen` (`:366`): §3.
- `rune::extra_args()` returns the arguments Rune didn't recognise (`tooling.rs:292`): `ccm-app`'s `--live`.

## 3. Multiple windows

Each window is a `WindowSpec<S>`: its own state `S`, retained tree, focus, clocks and redraws, on one event loop and one GPU device (`window/spec.rs:71-79`). Nothing is shared unless the app shares it: give each window's state a clone of the shared services (an `Arc` of discovery, activity and meta). `App::turn_scope(enter, leave)` (`app/hooks.rs:302`) can also move shared state into the window whose turn it is and back; the windows of one loop never run at once.

```rust
pub struct WindowSpec<S: 'static> { pub key: String, pub app: App<S>, pub options: WindowOptions,
    pub on_created: Option<Box<dyn FnOnce(WindowHandle)>> }                  // window/spec.rs:73-79
pub fn new(key: impl Into<String>, app: AppSpec<S>) -> Self                   // :82
pub fn from_app(key: impl Into<String>, app: App<S>) -> Self                  // :92
pub fn state(self, state: S) -> Self                                          // :675
pub fn on_created(self, callback: impl FnOnce(WindowHandle) + 'static) -> Self  // :676, never headless
pub fn boxed(self) -> AnyWindowSpec                                           // :681
// Forwarded App builders (:95-191): on_focus, on_close_request, on_quit_request, on_close,
// on_quit, turn_scope, on_reopen, on_open_url, on_open_files, on_window, on_ready, open_inactive (:113)
pub fn open_window<S: 'static>(spec: WindowSpec<S>) -> WindowHandle          // window/spec/erased.rs:23
pub fn run_windows<I: IntoIterator<Item: Into<AnyWindowSpec>>>(factory: impl FnOnce(&[Display]) -> I + 'static)  // tooling.rs:435
pub fn window<T: 'static>(&mut self, spec: WindowSpec<T>) -> (AppHandle<T>, WindowHandle)  // app.rs:443
```

```rust
// WindowHandle (window/handle.rs): Clone, Send; requests queue until the native window exists.
pub fn key(&self) -> &str                                  // :254
pub fn is_ready(&self) -> bool                             // :227
pub fn window_number(&self) -> Option<u32>                 // :285, macOS CGWindowID; None before creation and after close
pub fn scale(&self) -> Option<f64>                         // :293
pub fn placement(&self) -> Option<WindowPlacement>         // :328, UI thread only
pub fn focus(&self)  /* :644 */  pub fn open(&self)  /* :649 */  pub fn close(&self)  /* :658 */
pub fn show(&self)  /* :627 */   pub fn hide(&self)  /* :628 */  pub fn resize(&self, size: (f32, f32))  /* :607 */
pub enum CloseResponse { Close, Defer }                    // app/hooks.rs:20-28
pub enum QuitResponse { Quit, Defer }                      // app/quit_request.rs:26-34
```

A multi-window shell, as compiled in `cheatsheet/windows.rs` (`ccm-ui` itself keys its windows `label#nonce` through `ccm_domain::WindowKeys`):

```rust
static NEXT: AtomicU64 = AtomicU64::new(1);

/// A key never reused in this process: Rune refuses to open a second window whose key is open.
pub fn window_key() -> String {
    format!("win-{}", NEXT.fetch_add(1, Ordering::Relaxed))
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

/// The binary's entry: the factory's windows plus any `open_window` keep the app running.
pub fn main_multi() {
    let shared = Shared::default();
    rune::run_windows(move |_displays| -> Vec<AnyWindowSpec> { vec![window_spec(&shared, None).boxed()] });
}
```

- **`open_window`** (`window/spec/erased.rs:10-32`): call it on the UI thread (a handler, an update, `on_ready`); the window starts at the end of the turn and keeps the app running like a factory window, so the app ends when the last one closes. A key that is already open is not opened, and a factory with an empty or duplicate key dies (`:507-513`): give every window a process-unique nonce key, never a reused label. A headless binary run (`--snap`/`--tree`/`--script`) hosts the window too, keyed by its spec key, and the newly opened window takes focus as on a desktop (`tooling/headless/windows.rs:626-699`); an in-process `Runtime` only queues it. `run_windows` windows close for good by default; `App::window` windows (`app.rs:430-447`) hide on close and keep their state, never keep the app alive alone, and suit a Settings window.
- **`window_number()`** is `None` until the native window exists (`window/handle.rs:284-289`); read it in `on_window` (each native creation, UI thread, `app/hooks.rs:601`) or `on_created` (once), never right after `open_window`. That is what `session-status.json` publishes.
- **Close gate:** `on_close_request` runs for a user close (close button, unhandled ⌘W, Window › Close, assistive close) before the window hides or `on_close` runs; `Defer` keeps it open and commits the hook's state and `Tx` (`app/hooks.rs:220-256`). `Tx::close_window` (`el/tx/window.rs:82`), `AppHandle::close` and `WindowHandle::close` bypass it, so "Close anyway" closes without re-asking. A ⌘W the app consumes itself (its own `on_key`) never reaches the hook: route both through one gate function.
- **Quit gate:** `on_quit_request` runs on macOS app quits (⌘Q, Dock Quit, logout, restart, shutdown) in every live host in registration order until one returns `Defer` (`app/quit_request.rs:72-111`), so any window hosting a running or waiting session can hold the quit. `Tx::quit` (`el/tx/window.rs:96`), `AppHandle::quit`, and the last main window closing (already gated by its close hook) bypass it.
- **`on_quit` runs once in every open window** when the app starts to quit (`app/hooks.rs:275-286`): a shared teardown called from it must be idempotent.
- **Deep links:** `on_open_url` gets each link the system opens with the app, the launch link included, before the first frame, as an `AppHandle::update` (`app/hooks.rs:428-451`). With several windows whose apps have the hook, the first still running receives links. The bundle must declare the scheme (`CFBundleURLTypes`), so a real link reaches only a bundled `.app`. Bringing a window forward is the app's (`AppHandle::open`, `WindowHandle::focus`).
- **Window frame:** `App::chrome(Chrome)` (`app/options.rs:134`; `WindowSpec::from_app` copies it, so every `open_window` window built by one `App` constructor shares it). `Chrome::DEFAULT` (`tooling.rs:94`) sets `full_size_content: true`: on macOS the content fills the window under a transparent, title-less titlebar and the traffic lights draw over its top-left corner (`window/spec/options.rs:613`). `Chrome { full_size_content: false, ..Chrome::DEFAULT }` is a standard titled window with the content below the titlebar; `ccm-ui` builds every window with it (`tokens::CHROME`). `App::titlebar(Titlebar)` is the custom-drawn alternative: the view draws the band, marked `.window_drag()`, and keeps clear of `Cx::chrome_insets`. **Verified:** `headless_runtime` reports the chrome as the window would (`playground/testing.rs:112`): `rt.chrome_insets().leading` is the traffic lights' 67 pt (`Cx::titlebar_inset`) under `Chrome::DEFAULT` on macOS and 0 under the standard frame (`ccm-ui` `tests/offline/titlebar.rs`).
- **Verified:** under `cargo test`, `rune::is_headless()` is false and `open_window` returns a handle whose `key()` is the spec's, with `window_number()`, `placement()` and `scale()` `None` and `is_ready()` false; `focus()` and `close()` just queue (`window/handle.rs:187-223`). With no event loop nothing drains the queued spec, so a test opens nothing.
- **Verified:** hooks called through `rt.update` behave as in a window: `on_close_request` returns `Defer` while a session runs and `Close` when idle; `close_anyway` leaves `rt.shell_request == Some(Shell::Close)` and `Tx::quit` after `close_window` leaves `Some(Shell::Quit)` (`runtime.rs:612`, `el/tx/window.rs:6-15`); `on_open_url` opens one window for `ccm://session/abc-123` and none for `ccm://session/../etc`.

How each piece behaves without a window:

| API | In-process `Runtime` / `headless_runtime` | Binary `--snap` / `--tree` / `--script` |
|---|---|---|
| `open_window` | Unbound handle; spec queued on a thread-local nothing drains (verified) | Hosted under its spec key and focused on opening (`window/spec/erased.rs:20-22`, `tooling/headless/windows.rs:626-699`): `--window KEY` selects it for `--snap`/`--tree`/`--script`, a script step `{"t": T, "window": "KEY"}` focuses an open window (`tooling/script.rs:39-58`, `tooling/headless/windows/target.rs:9-20`; an `App::run` launch window is keyed `main`, `tooling/headless.rs:117-128`), and `--desktop` draws it |
| `run_windows` factory | Not involved: build each window's `Runtime` yourself | Renders one window: `--window KEY` (default the first), `--list-windows` (`tooling.rs:624-667`) on one virtual 1920×1080 display |
| `WindowHandle` requests, `window_number` | Queue; `None` (verified) | Queue (`window/handle.rs:171-180` takes them); `None` |
| `on_close_request` / `on_close` | Under `headless_runtime`, `rt.request_close()` runs the hook, then `on_close` on `Close` (`runtime/shared_state/headless_lifecycle.rs:199-246`); a plain `Runtime::new` never calls them: call the fn via `rt.update` | `{"close_request": true}` runs the hook, then `on_close` on `Close` (`tooling/script.rs:108-111`, `tooling/headless/app.rs:153-166`) |
| `App::on_focus` | `rt.window_focus(bool)` runs it, once per change (`runtime/api/frame.rs:68`; verified) | `{"focus": bool}` (`tooling/script.rs:61`) |
| `on_quit_request` / `on_quit` | Under `headless_runtime`, `rt.request_quit(reason)` runs the hook, then `on_quit` on `Quit` (`runtime/shared_state/headless_lifecycle.rs:248-280`); a plain `Runtime::new` never calls them | `{"quit_request": true}` runs the hook, then `on_quit` on `Quit` (`tooling/headless/app.rs:188-205`); the run continues (verified in Switchboard for `on_quit`) |
| `on_open_url` | Never called: call the fn via `rt.update` | `{"open_url": "ccm://…"}` runs it as an update (`tooling/script.rs:129-132`, `tooling/headless/app.rs:206-208`) |
| `on_reopen`, `on_open_files` | Never called | `{"reopen": true}`, `{"open_files": ["a.jsonl"]}` |
| `on_window`, `on_created` | Never called | Never called (no native window) |
| `on_ready` | Only under `headless_runtime_with_on_ready`, once after the first frame (`playground/testing.rs:63`) | Only with `--realtime` |
| `Tx::close_window`, `Tx::quit` | Recorded in `rt.shell_request` (verified) | `close_window` closes the window (running `on_close`), `quit` quits the run (`tooling/headless/windows.rs:429-436`) |
| `Tx::open_url` | Recorded, read with `rt.take_url_requests()` (`runtime/api/motion.rs:204`; verified) | Prints `rune: open_url … (headless: not opened)` (`tooling/headless/capture.rs:296-298`) |

**Verified** for `ccm-app` (2026-12-03, `client/scripts/app-tests.sh`, 0 windows): `{"close_request":true}` reaches `on_close_request` (a window owning a busy host defers it and draws the close guard's dialog, which Escape and its "Close anyway" dismiss; an idle window shows none) and, on an allowed close only, `on_close` (the Open tab's `windows-summary` drops to "No window open"), `{"quit_request":true}` runs `on_quit` exactly once on an allowed quit and never on a deferred one, and `{"open_url":"ccm://session/<id>"}` reaches `on_open_url`, whose `Command::OpenUrl` the core's router answers by selecting that session in the listening window (a foreign link shows a refusal). `--window`/`--list-windows` are read from source.

**Not verified headless** (Phase 4's real-window check): no headless run opens a native window, so nothing here shows Rune focusing a window (`WindowHandle::focus`), reporting a real `window_number()`, handing the first window's handle over in `on_ready`, or running the hooks of an `open_window` window (its close guard blocking a busy secondary window included). `ccm-ui` builds every window, the first and each `open_window` one, through one constructor that registers every hook, and `ccm-ui/src/tests.rs` fails on a second `App::new`; the tests named for focus check only that the request was recorded.

## 4. Quit, `Drop` and child CLIs

| Mode | What runs | Source |
|---|---|---|
| Default **fast exit** (window quit) | Every window's `on_quit` runs, the clipboard hands over, trays go, then the `fast_exit(last)` fn, then `_exit(0)`. **No `Drop`, nothing after `run()`.** | `quit.rs:305-319,346-364` |
| `rune::orderly_exit()` before `run` | Windows, GPU and threads drop and `run` returns, so `Drop` and code after `run` execute | `quit.rs:321-334` |
| Headless CLI | `run()` returns normally: `Drop` and code after `run()` run; `on_quit` on an accepted `quit_request` script event (verified in Switchboard) or a handler's `Tx::quit` (`tooling/headless/windows/quit.rs:104`) | `tooling/headless/app.rs:188-205` |
| `Runtime` / `headless_runtime` tests | No quit; `on_quit` never runs | |

`ccm-core` puts every `claude`/`agy` child in its own process group and must reap them on close and quit, and the plan flushes queued prompts back to drafts synchronously in `on_quit`. Do both from `on_quit` with blocking calls; `orderly_exit()` additionally lets a `Drop` reaper and code after `run()` run, and `exit_deadline` (`quit.rs:434`) bounds a stuck orderly quit. `rune::quitting()` (`quit.rs:461`) tells `on_close` the app is ending rather than one window closing. `fast_exit(last: fn())` takes a plain fn and cannot reach state.

```rust
/// Opt out of fast exit so `Drop` (child-process-group teardown) and code after `run()` execute.
pub fn quit_mode() {
    rune::orderly_exit();
    rune::exit_deadline(std::time::Duration::from_secs(5));
}
```

## 5. Transcript on `virtual_rows`

```rust
fn virtual_rows<S>(self, count: usize, estimated_row_height: f32,
    key: impl for<'a> Fn(&'a S, usize) -> Cow<'a, str> + 'static,
    build: impl Fn(&S, usize) -> El + 'static) -> Self          // el/virtual_rows.rs:105
fn virtual_rows_version(self, version: impl Hash) -> Self        // :210
fn virtual_rows_append_only(self) -> Self                        // :229
fn virtual_overscan(self, overscan: f32, edge: f32) -> Self      // :274
fn on_visible_rows<S>(self, f: impl Fn(&mut S, Range<usize>) -> bool + 'static) -> Self  // :439
```

```rust
pub fn view(s: &Transcript) -> El {
    let rows = col()
        .key("rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.items.len(),
            size::ROW_ESTIMATE,
            |s: &Transcript, i| s.items[i].id.as_str().into(),
            |s: &Transcript, i| {
                let it = &s.items[i];
                memo(it.id.as_str(), it.rev, || row(it))
            },
        )
        .virtual_rows_version(s.version)
        .virtual_rows_append_only()
        .on_visible_rows(|s: &mut Transcript, r: Range<usize>| {
            let near_top = r.start < 5;
            s.visible = r;
            if near_top && !s.need_older {
                s.need_older = true;
                return true;
            }
            false
        });
    col().key("transcript").w_full().grow(size::FILL).min_h(size::ZERO).scroll(ScrollSpec::stick_bottom()).selection_group(true).child(rows)
}

pub fn prepend(s: &mut Transcript, older: Vec<Item>) {
    s.items.splice(0..0, older);
    s.version += 1;
    s.need_older = false;
}
```

- **Verified:** a 200-row `stick_bottom` list opens at its end (`visible.end == count`), and a 50-row prepend with a version bump keeps a visible row within 0.5 pt. Rune's own test: `el/virtual_rows_tests.rs:210-236`.
- Build row content inside `build` and wrap it in `memo(id, rev, ..)` (`memo.rs:596`); bump `rev` when a streaming turn grows. `memo` re-keys the element it wraps with its id (verified in Switchboard), so keyed children go one level down (`"m1/body"`).
- Without `virtual_rows_version` or `append_only`, every commit re-reads every key (`runtime/commit/measure/virtuals.rs:352-356`); a broken append-only promise falls back to a full rekey (`el/virtual_rows.rs:221-228`). Any reorder, replace (compaction, rewind), or prepend bumps the version; plain appends don't.
- One scalar height estimate per list. The viewport needs `.grow(1.0).min_h(0.0)` inside a `.grow()` parent or it never overflows (`el/scroll.rs:9-14`). `ScrollSpec::stick_bottom()` (`el/scroll.rs:555`), never the literal.
- `El::scroll_anchor()` on the viewport (`el/scroll.rs:225-240`) anchors the first visible row's first visible descendant instead of the row's top, so a width change (sidebar collapse, window resize) that reflows a tall turn above the view keeps the reader's text within 0.5 pt (verified in Switchboard). Rows whose width the app derives from its own layout state reflow once; rows sized from an `on_layout_tx` report reflow twice.
- **Gotcha (verified in `ccm-ui`'s `transcript_gates/drift.rs`):** the anchor walk (`runtime/scroll/anchor.rs:84-159`) takes, in tree order, the first child the view shows, descending into one that starts above the view's top, down to one that starts inside it or a leaf. A decoration leaf counts: rune-kit's quote rule (`el().w(width).h_full()`, `markdown/render/blocks.rs:421`) is as tall as the quote, so a width change held the rule's top while the text inside a nested quote moved 17.5 pt. A zero-width element is skipped (`w > 0.0`, `runtime/scroll/anchor.rs:56-57`): give `.quote(rule, 0.0, width + pad, text)` and draw the rule as the `quote_frame`'s `border_sides`. A list item's text marker is the same trap with no way round it at this rev: rune-kit stretches it as tall as its item (`list_marker` `markdown/render/blocks.rs:592-610`, first child of the item's row `:447-450`), so inside a tall item the anchor holds the marker's top while the text moves (pinned by `drift.rs`'s `part_way_into_a_tall_list_item_the_marker_holds_in_place_of_the_text`).
- **Observed in `ccm-ui`:** a width change that comes within two idle frames of the last is held by the row, not the block (231 pt moved in the torture session's quoted passage); with three idle frames between, the block holds. The rows' Markdown width follows the viewport's `on_layout_tx` report, which lands a frame after the resize, so each change reflows twice.
- No API reports an unbuilt virtual row's offset, and measured heights are kept by key for good (`el/virtual_list.rs:34-56`): a mark lane or a find ruler keeps its own per-row height cache (measured rows from their `on_layout_tx`, a per-kind estimate otherwise).
- `.no_scroll_anchor()` on divider rows (a compaction marker) makes the row under it the anchor across a prepend (verified in Switchboard).
- Programmatic scroll (`el/tx/scroll.rs`): `scroll_into_view(key)` `:112`, `scroll_center_in(scope, key)` `:130`, `scroll_to_bottom(key)` `:176`, `scroll_key_to(key, at)` `:336` (instant, mounts unbuilt rows), `scroll_page(key, pages)` `:188`. A `scroll_key_to` made in the update whose commit first mounts a `stick_bottom` viewport lands the row on that first frame (verified in Switchboard), which is how a Find hit or a mark (`⌘[`/`⌘]`) opens a session at a row.
- **Gotcha (verified in `ccm-ui`'s `tests/offline/chat/model_search.rs`):** a scroll viewport's own bottom padding is no part of what scrolls (`scroll_overflow` counts its children, `runtime/motion/tracks/scrolling.rs:193`): end the content with an element of that height. And a view's first `Cx::layout` read of a key answers with the layout of the commit it runs in, not the last one: to hold a height across a change, keep what `on_layout` reports in the state.
- **Gotcha (verified in the same tests):** a `sticky_top` header's fill hides the row under it from the eye, not from the pointer: give the header an `on_background_press` of its own.
- **Gotcha (verified in the same tests):** what an input method commits never comes to `on_input_key`: it lands in the focused field and only `on_input_change` hears of it. `TextEdit::amend_text` there takes it back out with its undo step.
- **Gotcha (verified):** a keyed request (`scroll_key_center_at("row/mark", y)`, `scroll_key_to`) moves the nearest scroller holding `mark` only once `row` is mounted; for an unmounted virtual row it moves the list's own scroller to mount it. A `stick_bottom` list mounts tall rows sparingly (`el/virtual_list/mounted.rs` `pinned_window_start`, a pixel ceiling of `max(viewport × (1 + overscan), 1200)`), so to land a mark inside a box that scrolls within a row, centre the box this update and the mark on the next (`ccm-ui/src/state/find_bar.rs` `scroll_to_match`).
- Geometry handlers (`on_visible_rows`, `on_at_bottom_if` `el/scroll.rs:92`, `on_far_from_bottom_if` `:106-132`) have no `Tx`: store what they report, return true only when something drawn changed, and let the next `poll` act. The visible range is reported again in the frame that commits new rows (`el/virtual_rows.rs:430-437`), so a stored range is stale between a batch and that report. `on_at_bottom_if` reports once after the first layout and then only on a change; the state is the element's, so a view run that rebuilds the viewport under the same key reports nothing, and a session switch that keeps the scroll keeps it: never reset an app-side mirror of it (**verified**, `the_bottom_is_reported_once_then_only_on_a_change_across_view_runs`).
- A `Tx::wake_after` deadline is not "pending" to a headless `rt.frame()`, so an `on_layout_tx` that must re-run `poll` in the same frame calls `tx.request_poll()` (verified in `ccm-ui`'s lane tests). Rows built in a frame report their layout on the next one: settle twice before reading what those reports fed.
- Use unique keys: `auto_grow` keys its viewport `"scroll"` (§9) and `DiffView` keys its own `"{key}/scroll"` (§8).
- A plain offset request (`scroll_to_y`, `scroll_to`) finds its viewport by a key path whose keys are a contiguous suffix of the keyed path down to it (`runtime/commit/path.rs:210` `keyed_suffix_matches`, via `flight.rs:118`): `diff-key/scroll-scroll-area/scroll` reaches a `DiffView`'s viewport, `row/diff-key/scroll` does not. Anchored requests (`scroll_key_to`, `scroll_key_center_at`) take `"row/mark"` with `mark` anywhere inside `row` (verified in `ccm-ui`'s `find_diffs.rs`).
- Scroll affordances: `scroll_edge_fade(w)` (`el/scroll.rs:188`) fades an edge only while content hides past it, and it shows in a headless picture; rune-kit's `ScrollBar::scroll_bar_styled(ScrollBarStyle::neutral(dark).thumb(..))` (`rune-kit-core/src/scroll_bar.rs:54-145`) follows the system's "Show scroll bars", so a headless overlay bar draws nothing at rest. The bar wraps the viewport in a column keyed `"{key}-scroll-area"` that takes the viewport's box placement (`el/layout/pointer.rs:303-324`): key the viewport before wrapping, and a `.key()` set on what it returns names the area, not the viewport (verified in `ccm-ui`'s `views::parts::scrolling` and its "scroll bar" picture invariant).
- `hover_fill` replaces the fill while hovered (`el/visuals/interaction.rs:41`), so a selected row needs a selection-tinted hover colour or it reads as unselected under the pointer (verified in `ccm-ui`'s `session_select.rs`).
- **Gotcha (verified):** a margin on a virtual row's root (`mb`) is not part of the row's measured height, so rows draw flush; put the gap in a wrapper's padding (`col().pb(gap).child(card)`, `ccm-ui`'s `views/find/results.rs`).
- **Measured in Switchboard:** under a hard flick Rune commits about every 0.25 viewport on its own (0.65–0.72 commits a frame); count your own view runs and rows built, not `stats.commits`.
- **Gotcha (verified):** a resize keeps the reader's exact line only for what lays out from the new width in that same layout. A size the view computes from last frame's layout report (a padding from `on_layout` widths) lands a frame later, and that reflow keeps only the row's top, so a block inside a tall row jumps; a wrapper row between the scroll and the `virtual_rows` stack loses the anchor outright. Keep the stack the scroll's child and give it constant paddings and `max_w` (`tests/offline/transcript_gates/drift.rs`).

## 6. Selection, rich text, links

- `rich(content, Vec<Span>) -> El` wraps by default (`el.rs:553`). `Span::new(start, end)` with `.bold() .italic() .mono() .size() .color() .bg(color, pad) .underline(c)` (`rune-text/src/layout/span.rs:41-105`); ranges are **UTF-8 byte** offsets on char boundaries. Strikethrough is `El::strike(start, end, color)` (`el/text/spans.rs:245`).
- `selectable(true)` (`el/text/selection.rs:228`): drag, double/triple click, Shift-click, ⌘C, ⌘A. `selection_group(true)` on the scroll container (`:253`) makes every selectable text inside one selection (a text belongs to its nearest group, `runtime/selection/selectable.rs:296-304`, so a nested group is an island: see Markdown below), including unmounted virtual rows (`runtime/virtual_selection_tests.rs:183-243`); click, ⌘A, ⌘C copies all rows joined by `\n` (verified in Switchboard). `selection_copy(|sel| Option<String>)` (`:304`) overrides the copied text and gets no state: capture what it needs in an `Arc`. Copy caps at 10k unbuilt rows or 4 MiB. Two selectable texts side by side copy joined by `\t`, stacked by `\n`; keep labels (role, time, tool name) unselectable.
- **Verified:** a mouse drag that starts on a group's empty space (its padding, margins, the gaps between blocks) selects too: the press clears any selection and arms a drag that, past `CLICK_SLOP` (4 pt), anchors at the nearest selectable text edge (`runtime/selection/toolbar.rs:346-349`), and a bare click there just clears (`tests/offline/transcript/select.rs` drags from 8 pt left of a paragraph in `reading-column`). A descendant with a press, drag or long-press handler, a text input, a button, or text holding a link keeps the press instead (`:207-225`), so whitespace inside a pressable row starts no selection.
- `link(Link::new(range, id))` (`el/text/selection.rs:9`), `Link::href(url)` (`rune-text/src/layout/span/link.rs:58`), `on_link(Fn(&mut S, &str, &mut Tx))` (`el/text/selection.rs:36`), `on_link_secondary` (`:46`), `on_link_hover` (`:85`). `.focusable(false)` (`el/focus.rs:279`) keeps links out of the Tab order. `link`, `on_link`, `pill`, `inline_image`, `wrap_anywhere` and `selectable` act only on a text element: on a `col()` they are silent no-ops.
- `.wrap_anywhere()` (`el/text/wrap.rs:52`) on every message and tool output, or paths and hashes overflow. A one-line text with inline images must use `.truncate_fade()` (`:345`); `.truncate()` (`:185`) and `.max_lines(1)` drop the images.
- **Gotcha (verified in Switchboard):** `grow(g)` is CSS `flex: g 1 0`, a zero basis (`rune-taffy/src/style/setters.rs:154-167`). A wrapping text with `grow(..).min_w(0)` inside a container sized by its content lays out 0 wide; give it `.shrink()`. The same zero basis collapses a `DiffView` in an auto-height parent (§8, verified).
- **Gotcha (verified):** the line breaker widens a line by up to a padded span's pad (rune-kit's inline code, `Span::bg(_, pad)`) to keep its closing pad with its last word (`rune-text/src/layout/line_break.rs:26`), so the pill inks past the text's box. `MarkdownStyle::prose_width(w - pad)` caps paragraphs, lists and quotes inside the column while code blocks and tables keep its full width.
- **Verified:** `items_baseline()` / `self_baseline()` (`el/layout/spacing.rs:240,297`) align a row's children on their first lines' baselines, as CSS flexbox does; a container takes its first in-flow child's, so a label stays level with an id centred on a taller button (`views/details.rs`'s `fact`). A child with no text aligns its bottom edge on the line, so a glyph beside the texts opts out with `self_start()` (the card's option mark in `views/chat/card/question.rs`). `--tree` reports each text's `baseline` in window points, which `ccm-app`'s walks read through `Elements::baseline_in`; `Runtime::elements` does not.
- `selection_color(c)` (`el/text/selection.rs:575`) per surface: the default white at 0.2 (`el.rs:199`) vanishes on a light surface. It is not inherited: set it on every selectable text, and on Markdown through `MarkdownStyle::selection`.
- **Gotcha (verified):** `Markdown::selectable(true)` makes its document a selection group of its own (`rune-kit-core/src/markdown.rs:808-810`), so a drag stops at the end of its reply. Call `.selection_group(false)` on the `El` that `render`/`build` returns (`selection_copy` with `copy_source` goes with it); paragraphs then copy joined by a blank line:

```rust
pub fn reply(src: &str, dark: bool, joined: bool) -> El {
    let md = Markdown::new(src).selectable(true).render(&MarkdownStyle::neutral(dark));
    if joined { md.selection_group(false) } else { md }
}
// tests/offline/cheatsheet/transcript.rs: a drag across two replies copies "Alpha opens." alone, joined
// "Alpha opens.\n\nOmega closes."; tests/offline/transcript_gates/select.rs drags a bubble, Markdown, a card's
// command and output and the next bubble, through ⌘C into a memory clipboard (not `rt.selected_text`).
```
- `Tx::open_url` (`el/tx/window.rs:327`) opens only `http`, `https` and `mailto` and returns `Err` for any other scheme (`open_url.rs:174-188`; verified for `ccm://`): route `ccm:` and in-app links yourself.
- `pill(range, PillStyle)` and `inline_image(range, InlineImage::new(pixels, w, ascent, descent))` (`el/pills.rs:27,159`) draw chips and inline pictures over byte ranges; overlapping or out-of-range pills are silently skipped, and a pill has no press handler (put a `Link` on the same range).

## 7. rune-kit `Markdown`

Assistant turns, tool output and thinking blocks render through `rune_kit::Markdown` (GFM tables, task lists, fenced code with built-in highlighting for 80 languages, ```` ```diff ```` fences, links). It is a builder that ends in `.build(&Kit)` or `.render(&MarkdownStyle)` and returns an `El`.

```rust
// rune-kit-core/src/markdown.rs (the builder setters come from `markdown_setters!`, :283)
pub fn new(src: impl Into<String>) -> Markdown                                       // :308
pub fn style(self, style: MarkdownStyle) -> Self                                     // :387
pub fn reveal(self, word_fade: f32) -> Self                                          // markdown/stream.rs:427, word fade-in seconds
pub fn streaming(self, on: bool) -> Self                                             // :401
pub fn streaming_motion(self, on: bool) -> Self                                      // markdown/stream.rs:417, default true
pub fn selectable(self, on: bool) -> Self                                            // :413
pub fn copy_source(self, on: bool) -> Self                                           // :420
pub fn scroll_wide(self, on: bool) -> Self                                           // :430
pub fn wrap_anywhere(self, on: bool) -> Self                                         // :442
pub fn block_keys<I, K>(self, keys: I) -> Self where I: IntoIterator<Item = (usize, K)>, K: Into<String>  // :350
pub fn highlights(self, highlights: impl IntoIterator<Item = impl HighlightItem>) -> Self  // :335
pub fn code_frame(self, f: impl Fn(El, &CodeFrame<'_>) -> El + 'static) -> Self      // :476
pub fn diff_frame(self, f: impl Fn(El, &DiffFrame<'_>) -> El + 'static) -> Self      // :497
pub fn quote_frame(self, f: impl Fn(El, &QuoteFrame<'_>) -> El + 'static) -> Self    // :520
pub fn wrap_code(self, wrap: bool) -> Self                                           // :503
pub fn highlight(self, f: impl Fn(Option<&str>, &str) -> Vec<syntax::Highlight> + 'static) -> Self  // :541
pub fn build(self, k: &Kit) -> El                                                    // :568
pub fn render(self, style: &MarkdownStyle) -> El                                     // :574
pub fn hard_breaks(self, on: bool) -> Self                                           // rune-kit-core/src/markdown/dialect.rs:100
// rune-kit-core/src/markdown/links.rs
pub fn on_link<S: 'static>(self, f: impl Fn(&mut S, &str) + 'static) -> Self         // :51
pub fn on_link_tx<S: 'static>(self, f: impl Fn(&mut S, &str, &mut Tx) + 'static) -> Self  // :58
pub fn link_menu(self, on: bool) -> Self                                             // :96
pub fn on_link_secondary<S: 'static>(self, f: impl Fn(&mut S, &str, PointerPress, &mut Tx) + 'static) -> Self  // :105
pub fn on_link_hover<S: 'static>(self, f: impl Fn(&mut S, Option<&str>, Option<[f32; 4]>, &mut Tx) + 'static) -> Self  // :154
pub fn find(src: &str, query: &str, case: Case) -> Vec<Vec<Range<usize>>>            // rune-kit-core/src/markdown/find.rs:63
// rune-kit-core/src/markdown/style.rs: MarkdownStyle (Clone, Hash; private fields, builders only)
pub fn from_kit(k: &Kit) -> MarkdownStyle  /* :183 */   pub fn neutral(dark: bool) -> MarkdownStyle  /* :314 */
// rune-kit-core/src/markdown/style/builders.rs (most setters come from `style_setters!`, :5)
pub fn text(self, c: Color)  /* :52 */  pub fn muted(self, c: Color)  /* :54 */  pub fn link(self, c: Color)  /* :266 */
pub fn code_block(self, fill: Color, border: Color)  /* :67 */  pub fn body_font(self, f: TextStyle)  /* :101 */
pub fn heading_font(self, level: u8, f: TextStyle)  /* :280 */  pub fn code_block_font(self, f: TextStyle)  /* :114 */
pub fn text_width(self, points: f32)  /* :143 */  pub fn diff(self, added: Color, removed: Color)  /* :206 */
pub fn syntax_theme(self, theme: SyntaxTheme)  /* :212 */  pub fn selection(self, c: Color)  /* :219 */
```

```rust
/// One assistant reply. `streaming(!done)` keeps half-arrived markup from flashing as text.
pub fn reply(t: &Turn, dark: bool) -> El {
    let kit = Kit::neutral(dark);
    let p = tokens::palette(dark);
    let style = MarkdownStyle::from_kit(&kit).text(p.text).muted(p.muted).link(p.accent).code_block_font(tokens::code_font());
    let body = Markdown::new(t.text.as_str())
        .style(style)
        .streaming(!t.done)
        .selectable(true)
        .wrap_anywhere(true)
        .on_link_tx(|s: &mut Turn, url: &str, _tx: &mut Tx| s.opened.push(url.to_owned()))
        // The frame's root takes the block's key (`b{n}`): key what is inside it.
        .code_frame(|card, c| col().child(card).child(text("Copy").key(format!("copy-{}", c.index))))
        .build(&kit);
    col().key(t.id.as_str()).w_full().child(body)
}
```

- **Streaming has no append API:** rebuild `Markdown::new(full_text_so_far)` each view with `.streaming(true)` while the turn is live. `parse_cached` keeps the parse of every source the last two commits drew, and a growing stream parses only from the start of its last top-level block (`markdown.rs:23-26`, `markdown/cache.rs:220`). Appending only changes the last block or adds blocks after it, so earlier blocks (`b0`, `b1`, …) keep their keys and never remount (`markdown.rs:44-47`).
- **`streaming(true)` brings motion with it** (a diagram's fade and glide, enter and layout transitions, implicit word reveal) unless paired with `streaming_motion(false)`, which keeps the structural half: an open Mermaid fence that may still draw holds an empty place instead of showing its source, open-tail parsing, column settling and chunked block memoisation (`markdown/stream.rs:402-417`). This client streams only a live reply's still-arriving text, always as `.streaming(true).streaming_motion(false)` on one line (rule `rust-ui-motion`).
- **Verified:** with `streaming(true)`, `"Hello **wor"` draws `Hello wor` (styled, no `**`); the same text with `streaming(false)` draws `**wor` as written, so set `streaming(false)` once the turn settles. An open fence is a growing code block; a trailing `| a` line draws nothing until it is a table (`markdown/stream.rs:1-20`).
- **Verified:** appending to a live document mounts `b0`, `b1`, `b2` in order; a link's element key is its destination, so `rt.find("https://example.com/docs")` finds it and a press calls `on_link_tx` with that URL and records nothing in `take_url_requests` (the handler replaces the default open). Without any link handler links are styled text only.
- **Gotcha (verified):** a `code_frame`/`diff_frame`/`quote_frame` closure's root element is re-keyed with the block key: `col().key("code-0").child(card)` shows up as `t1/#0/b2`, the card inside as `t1/#0/b2/card`. Key a child (`copy-0`) and find it by key or by `t1/b2/card`.
- Images (`markdown/image.rs`): `.images(|src| Option<Image>)` hands a picture per source (`None`, or one not ready, draws the broken-image glyph and the alt text), and `.image_frame(|el, frame| …)` replaces each shown one; its root is re-keyed like the frames above. To draw a loading box or a missing file's chip in the image's place, hand every source a ready one-pixel picture and draw the app's own element from `frame.src` (verified in `ccm-ui`'s `views/transcript/shots.rs`). An image alone in its paragraph is lifted to a block spaced by `image_margin` (24 by default).
- `render` memo-caches the built tree only when no handler, frame, custom highlighter, image or emoji hook is set and `streaming` is off (`markdown.rs:583-593`): a turn with `on_link_tx` rebuilds every view, so wrap each transcript row in `memo(id, rev, ..)` (§5).
- Give each `Markdown` root a key when several are on screen (`markdown.rs:47`). `block_keys` pins block keys to source offsets when the text is edited rather than appended (`:342-349`).
- Find (`⌘F`): `Markdown::highlights(markdown::find(src, q, Case::Insensitive))`; each hit is reachable by `Tx::scroll_into_view` under `Markdown::highlight_key(i)` (`md-mark-{i}`, `markdown.rs:317-341`) and adds no layout nodes.
- `selectable(true)` makes the whole reply one selection group of its own (§6: `.selection_group(false)` to join a transcript's) (paragraphs, list items, code, table cells; Cmd+C copies drawn text, `copy_source(true)` copies Markdown source by whole blocks, `markdown.rs:405-420`).
- Tables size columns to content and shrink to `table_min_column`; while `streaming`, the row still arriving doesn't widen columns (`markdown.rs:49-56`). `scroll_wide(true)` keeps code lines whole and scrolls them sideways (`:427-430`); off, code wraps.
- `images(|src| Option<Image>)` (`markdown/image.rs:62`) supplies block images (the app loads them; Markdown never fetches), `emoji(..)` (`markdown/emoji.rs:38`) custom emoji.
- Inline math needs the `math` feature and diagrams `mermaid`; leave both off unless a fixture needs them.
- `markdown::parse(src)` (`markdown/parser.rs:139`) gives `Block`s whose `Inline::spans` are packed `(u32, u32, Style)` byte ranges (`markdown.rs:168-174`), while `rune::Span::new` and `El::strikes` take `usize`: widen with `as usize` at the one place that turns them into spans.
- Highlighting code outside a `Markdown` (a shell card's script): `syntax::Highlighter::builtin().highlight(Some("bash"), code)` (`syntax.rs:341-357`) returns cached `Rc<[Highlight]>` for the first 128 KiB, which `SyntaxTheme::spans(&highlights, offset)` (`syntax/theme.rs:96`) turns into `Span`s. For an unbounded or streaming document use `SyntaxSession`.

## 8. rune-kit `DiffView`

```rust
// rune-kit-core/src/diff/mod.rs:15-19 re-exports; FileDiff in rune-headless/src/diff/{model,parse}.rs, DiffState in rune-kit-core/src/diff/state.rs
pub fn parse(patch: &str) -> Vec<FileDiff>                                             // parse.rs:17
pub fn from_texts(path: impl Into<String>, old: &str, new: &str) -> FileDiff            // model.rs:420, 3 lines of context
pub fn from_texts_with_context(path: impl Into<String>, old: &str, new: &str, context: u32) -> FileDiff  // :426
pub fn from_texts_with(path: impl Into<String>, old: &str, new: &str, options: DiffOptions) -> FileDiff  // :448
pub fn between(old_path: Option<String>, new_path: Option<String>, old: &str, new: &str) -> FileDiff     // :460, add/delete/rename
pub fn patch(&self) -> String  /* parse.rs:117 */  pub fn additions(&self) -> usize  /* model.rs:535 */  pub fn deletions(&self) -> usize  /* :544 */
pub fn path(&self) -> &str                                                              // :527
impl DiffState { pub fn new(files: Vec<FileDiff>) -> DiffState  /* state.rs:234 */  pub fn set_files(&mut self, files: Vec<FileDiff>)  /* :282 */
    pub fn set_mode(&mut self, mode: DiffMode)  /* :332, Unified | Split */  pub fn set_wrap(&mut self, wrap: bool)  /* :364 */
    pub fn set_collapsed(&mut self, file: usize, collapsed: bool)  /* :383 */  pub fn expand(&mut self, file: usize, gap: usize, how: Expand)  /* :399 */
    pub fn selected_text(&self) -> Option<String>  /* :463 */  pub fn key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool  /* state/nav.rs:110 */ }
impl<S: 'static> DiffView<S> {                                                          // diff/view.rs:238-250
    pub fn new(get: impl Fn(&S) -> &DiffState + 'static, get_mut: impl Fn(&mut S) -> &mut DiffState + 'static) -> DiffView<S>  // :251
    pub fn key(self, key: impl Into<String>) -> Self                                    // :280, default "diff"
    pub fn on_select(self, f: impl Fn(&mut S, Option<LineRange>, &mut Tx) + 'static) -> Self  // :364
    pub fn on_comment(self, f: impl Fn(&mut S, LineRange, &mut Tx) + 'static) -> Self   // :368
    pub fn on_visible_file(self, f: impl Fn(&mut S, usize) + 'static) -> Self           // :398
    pub fn file_header(self, f: impl Fn(&S, usize, bool) -> El + 'static) -> Self       // :355
    pub fn header_actions(self, f: impl Fn(&S, usize) -> El + 'static) -> Self          // :361
    pub fn annotation(self, f: impl Fn(&S, &Annotation) -> El + 'static) -> Self        // :324
    pub fn labels(self, f: impl Fn(DiffLabel<'_>) -> Option<String> + 'static) -> Self  // :317
    pub fn scroll_bar(self, on: bool) -> Self                                           // :446
    pub fn build(self, s: &S, k: &Kit) -> El                                            // :472
}
```

`S` is the app state that owns the `DiffState`; `DiffView` reads it through `get` and writes selection, expansion and collapse through `get_mut`. Inputs are `FileDiff`s from two texts (an Edit/MultiEdit tool call's `old_string`/`new_string`, or a file before and after) or from a unified patch (`git diff`, `bashEditDiff`). Both texts stay with a `from_texts` diff, so every unchanged gap can be expanded.

```rust
impl Review {
    /// An Edit/MultiEdit tool call: the two texts, three lines of context.
    pub fn from_edit(path: &str, old: &str, new: &str) -> Review {
        Review { diff: DiffState::new(vec![FileDiff::from_texts(path, old, new)]), ..Review::default() }
    }
    /// A `git diff` / `bashEditDiff` patch.
    pub fn from_patch(patch: &str) -> Review {
        Review { diff: DiffState::new(parse(patch)), ..Review::default() }
    }
}

/// DiffView scrolls itself (a `virtual_rows` list in a `grow(1.0).min_h(0.0)` viewport), so it
/// needs a definite height: give it a fixed-height parent, never a transcript row's auto height.
pub fn card(s: &Review, dark: bool, key: &str, height: f32) -> El {
    let kit = Kit::neutral(dark);
    let view = DiffView::new(|s: &Review| &s.diff, |s: &mut Review| &mut s.diff)
        .key(key)
        .on_select(|s: &mut Review, sel: Option<LineRange>, _tx: &mut Tx| s.selected = sel)
        .on_visible_file(|s: &mut Review, f: usize| s.visible_file = f)
        .build(s, &kit);
    col().w_full().h(height).child(view)
}

/// Cmd-C, j/k and ]/[ reach the diff only when the app routes keys to it.
pub fn route_key(s: &mut Review, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.diff.key(ev, tx)
}

/// Inline in a transcript row (auto height, no inner scroll): the same diff as a Markdown fence.
pub fn inline(file: &FileDiff, dark: bool) -> El {
    rune_kit::Markdown::new(format!("```diff\n{}```\n", file.patch())).render(&rune_kit::MarkdownStyle::neutral(dark))
}
```

- **Mounting:** `build` returns a root keyed `key` that is `grow(1.0).min_h(0.0)` around a `"{key}/scroll"` viewport holding a `virtual_rows` list keyed `rows`, plus a sticky file header (`diff/view.rs:570-621`). It scrolls itself, so it is a pane or a fixed-height card, not a row inside the transcript's own scroll.
- **Verified:** `FileDiff::from_texts("src/lib.rs", "fn a() {}\nfn b() {}\n", "fn a() {}\nfn c() {}\n")` gives 1 addition and 1 deletion and draws both lines in a 300-pt parent (the `edit-diff` root measures 300 pt); `parse` of a one-hunk `git diff` gives one file at `x.txt`, 1/1.
- **Gotcha (verified):** inside an auto-height parent the same `DiffView` measures 0 pt tall (the zero flex basis of `grow`, §6). For a tool card in the transcript, either give it a token height or draw the patch as a Markdown ```` ```diff ```` fence (`inline` above), which sizes to its content (**verified:** a two-line change measures over 40 pt in an auto-height row) and takes `MarkdownStyle::diff(added, removed)` colours and a `diff_frame` wrapper (`markdown.rs:590-606`).
- Give every `DiffView` in a window its own `key` (default `"diff"`).
- `DiffView::marks(|s, file, at| Vec<(Range<usize>, Mark)>)` paints byte ranges in its code lines in the kit's find colours and `text_highlights` takes custom `TextHighlight`s (`diff/view/marks.rs:193,222`); a parent's `highlight_texts` never reaches its rows, which build lazily inside its own list. Its file header is the app's element (`file_header`). Its rows are keyed `df{file}.c{old}` for an unchanged line, `.o{old}` removed, `.n{new}` added (`rune-kit-core/src/diff/state/layout.rs:240-269`), and `DiffState::set_selection(Some(LineRange::line(file, at)))` fills a line in the view's selection colour (verified in `ccm-ui`'s `find_diffs.rs`).
- `DiffMode::Split` (`rune-headless/src/diff/rows.rs:7-16`, `rune-kit-core/src/diff/state.rs:339-342`) shows old and new side by side; an added or deleted file shows its one side.
- Keys: `j`/`k` hunks, `]`/`[` files, Escape clears the line selection, Cmd-C copies it, via `DiffState::key` from the app's router (`state/nav.rs:97-110`), or on the focused view itself with `DiffView::focusable(true)` (`diff/view/actions.rs:10-31`).

## 9. Composer: `text_input` + `auto_grow`

```rust
pub fn text_input(edit: &TextEdit, style: TextStyle) -> El     // el/input.rs:356
pub fn auto_grow(field: El, min_lines: usize, max_lines: usize) -> El  // el/input.rs:445
```

```rust
fn submit(s: &mut Composer, _tx: &mut Tx) {
    let body = s.draft.text.trim().to_owned();
    if body.is_empty() {
        return;
    }
    // Mid-turn sends queue; the driver drains them when the turn settles.
    if s.turn_running {
        s.queued.push(body)
    } else {
        s.sent.push(body)
    }
    s.draft.clear();
}

pub fn view(s: &Composer, dark: bool) -> El {
    let p = tokens::palette(dark);
    let field = text_input(&s.draft, type_::BODY)
        .key("composer")
        .placeholder("Message Claude", p.muted)
        .on_edit(|s: &mut Composer| &mut s.draft)
        .on_submit(submit)
        .on_input_key(|s: &mut Composer, ev: &KeyEvent, _tx: &mut Tx| match ev.key {
            Key::Escape if !s.draft.is_composing() && !s.draft.text.is_empty() => {
                s.draft.clear();
                true
            }
            _ => false,
        })
        .on_input_paste(|s: &mut Composer, content: &ClipboardContent, _tx: &mut Tx| {
            if content.image().is_some() {
                s.pasted_images += 1;
                return true;
            }
            false
        });
    col().w_full().padding(space::MD).child(auto_grow(field, 1, 8))
}
```

- **Verified:** after a click into the field, typing `one`, Shift+Return, `two` gives `"one\ntwo"`; Return calls `on_submit`; with `turn_running` the same Return queues instead of sending and clears the draft. Option+Return also inserts `\n` (`el/input.rs:352-355`).
- **Gotcha:** attach `on_edit`, `on_submit` (`el/text/selection.rs:585,609`), `on_input_key` (`el/input.rs:728`), `on_input_paste` (`:671`) and `on_input_change` (`:621`) to the `text_input` **before** `auto_grow`; `auto_grow` wraps it in a viewport keyed `"scroll"`, and on any non-input element they are silent no-ops.
- `on_input_key` runs before the editor: Up-to-recall on an empty field, `/` slash-menu navigation, Escape-to-stop. Guard with `edit.is_composing()`: during an IME preedit Up, Return and Escape belong to the input method.
- **Double-Enter:** `on_submit` fires once per Return; the plan's single-flight lock and 500 ms accidental-submit guard live in `ccm-domain`'s request machine, fed from `submit`, not in Rune.
- **Replacing content** (draft restore, recall): `edit.replace_text(text)` keeps focus and clears marks and history (`rune-edit/src/lib.rs:652-670`), then `set_selection(len, len)`. Never build a new `TextEdit` (focus is lost, `runtime/input/focus/sync.rs:282-289`). App-side mutations fire neither `on_input_change` nor `on_input_selection` (`el/input.rs:629-638`): update what they feed (the slash menu) by hand.
- **Focusing one of two fields with the same key** (two windows never share a tree, but a session pane and a thread pane might): set `TextEdit::focused` on the one and clear it on the other (`runtime/input/focus/sync.rs:244-265`); `Tx::focus` matches one exact key and takes the first match.
- **Controls beside the field** (Stop, model picker, slash rows): a press on anything not focusable blurs the field on press-down (`runtime/input/pointer/press.rs:53-102`); put `.preserve_focus_on_press(true)` on them.
- **Caret popups** (the `/` menu): `Cx::caret(key)` (`runtime/cx.rs:798`) gives the focused field's caret rect; anchor a non-modal popup there with `anchored_fit`, and read the caret only while it is open (reading it re-runs the view on every caret move). **Verified** under `headless_runtime` (`ccm-ui`'s `tests/offline/find_popup.rs`): the popup lays out under the field from the caret, and `preserve_focus_on_press(true)` on it keeps the field focused through presses on its rows.
- **Closing a non-modal popup on a press outside** (the model panel): `modal_tx` would take focus from the field, and a full-window `anchored_backdrop` dismiss layer swallows the press it closes on. Put `El::on_any_press` on the popup instead (`el/handlers/observers.rs:222-268`): a passive button-down observer that runs before the press's own target, never consumes it and leaves focus alone. Close when `(p.x, p.y)` falls outside `(p.w, p.h)`, and skip presses inside the trigger's `cx.layout` rect (`p.window_x`, `p.window_y`), or the observer closes the popup and the trigger's toggle reopens it. **Verified** in `ccm-ui`'s `tests/offline/chat/model_panel.rs`: a press outside closes the panel and still reaches Stop (the interrupt goes out) and the draft (the caret moves). Focus lands as the same press puts it with no panel open. A press on a label inside or a wheel leaves the panel open, and a second press on the chip closes it.
- **The file panel:** `Tx::open_files` shows the macOS open panel with `native-file-dialog`; headless runtimes and scripts keep it pending until `resolve_file_dialog_files` or `{"type":"file-dialog","paths":[…]}` answers (`runtime/input/file_dialog.rs:90-129`). `FileDialogs::native()` calls rfd directly with no headless check (`file_dialog.rs:187-193`, `file_dialog/macos.rs:676-700`): never use it.
- **Drops:** `on_drop_files`, `accepts_files`, `on_drop_hover` (`el/drop.rs:372-479`). **Verified** in process (`ccm-ui`'s `tests/offline/chat/controls.rs`, `images.rs`): `rt.drag_files(paths, Some(point))` over an element whose `accepts_files` takes the path fires `on_drop_hover(true)`, `rt.drag_files_leave()` fires it `false`, and `rt.drop_files(paths, Some(point))` calls `on_drop_files` with the paths.
- **Pasted images:** `rt.paste_content(ClipboardContent::default().with_image(ClipboardImage::from_rgba(w, h, &rgba)?))` (`runtime/input/api.rs:327`) reaches the focused field's `on_input_paste`, whose `content.image()` hands back the PNG (`.png()`); returning true keeps the field's text unchanged. **Verified** (`tests/offline/chat/images.rs`).
- **Squeezing the box in a short pane:** `auto_grow` is already `.shrink().min_h(min_lines × line)` (`el/input.rs:445-449`), but a column's automatic minimum height is its content's height, so every column between it and the flex parent needs `.shrink()` and an explicit `min_h` (a card a floor so its rows scroll; the box a floor of its lines, else it never shrinks). A floor that depends on laid-out heights (Tauri's `onFloor`: a card's head, first option and keys line) is measured with `on_layout_tx` on each part and set as `min_h` on the next view, saying `tx.live_only()` while it holds (`state/chat/floor.rs`). `shrink()` is `flex-shrink: 1` (`el/layout/place.rs:27`) and `shrink_by(factor)` (`:65`) sets a weight; at equal weights siblings give up room in proportion to their size: to let one go first (Tauri's `shrink-[10]` queue over the box's 1), leave the other's `shrink()` off while the first is there. **Verified** (`tests/offline/chat/short.rs`).

## 10. Keys: routing, `on_key`, `on_key_preview`

```rust
fn on_key<S>(self, f: impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static) -> Self          // el/focus.rs:165
fn on_key_preview<S>(self, f: impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static) -> Self  // el/focus.rs:236
pub struct KeyEvent { pub key: Key, pub mods: Mods }   // rune-edit/src/keys.rs:414
```

Routing order (`crates/rune/README.md:224-255`): IME takes Return and Escape; `App::on_key_capture` (window-wide, skipped while composing); the topmost active `El::key_layer`; `on_key_preview` outermost first (even with a text field focused, stopping at modal and inert boundaries); `on_key`/`on_key_any` innermost first (skipped while a field has focus); the default button takes Return; the field's `on_input_key`, then an unmodified Escape closes the topmost `El::on_escape` surface; with nothing focused, `AppSpec::on_key`; focus navigation (Tab, arrows in a `focus_group`, Space, Escape dismisses a modal); the editor; `AppSpec::on_key` again for keys a focused control passed on; selected text's ⌘A/⌘C; PageUp/PageDown/Home/End scroll the nearest view. Return `true` to consume. ⌘-letters arrive as `Key::Command(c)` with `mods.cmd`.

```rust
pub fn route(s: &mut Ui, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    match (&ev.key, ev.mods.cmd) {
        (Key::Escape, _) if s.layer != Layer::None => {
            s.layer = Layer::None;
            true
        }
        (Key::Command('f'), true) => {
            s.layer = Layer::Find;
            s.find_opened += 1;
            true
        }
        (Key::Command('.'), true) => {
            s.stops += 1;
            true
        }
        _ => false,
    }
}

/// `AppSpec::on_key`: only with nothing focused, so a key the preview passed on isn't routed twice.
pub fn on_window_key(s: &mut Ui, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused().is_some() {
        return false;
    }
    route(s, ev, tx)
}

pub fn root(content: El) -> El {
    col().key("root").w_full().h_full().on_key_preview(route).child(content)
}
```

- **With nothing focused, `El::on_key_preview` never runs**: previews walk only the focused element's ancestors (`runtime/input/focus/keys.rs:40-63`). The per-window Escape stack (modal → menu → find → request card → composer → stop) needs both entry points: the root preview while something is focused, `AppSpec::on_key` (`tx.focused()` None, `el/tx/keys.rs:136`) otherwise. **Verified:** ⌘F with nothing focused reaches `AppSpec::on_key` under `headless_runtime`.
- Each window routes its own keys: there is no app-wide key hook, so ⌘N, ⌘, and ⌘1–⌘4 go through every window's router.
- A key that focuses a field, then keys typed after it in the same frame: Rune re-runs the view between queued keys when a handler ran, so the next key lands in the newly focused field (`runtime/frame/drain.rs:147-206`; verified in Switchboard with ⌘F then typing).
- Buttons that must not steal keys: `.focusable(true).keyboard_focus_only()` (`el/focus.rs:278,306`). A button that should press on Return needs `.press_on_return()` (`:682`).
- Every modal surface needs its own `on_key_preview` routing to the same router: previews inside a modal walk only the focused element's ancestors (`runtime/input/focus/keys.rs:57-63`).
- A field inside a modal that handles Escape itself (Settings' agy binary reverts): the modal's preview returns false for it, and the field's `on_input_key` consumes it before Rune's focus navigation would dismiss the modal; without that handler Escape closes the modal (**verified**, `ccm-ui`'s `tests/offline/settings.rs`).

## 11. Hover

- `on_hover(Fn(&mut S))` fires once on enter (`el/layout/pointer.rs:224`); `on_hover_change(Fn(&mut S, bool, &mut Tx))` (`:236`) covers enter and leave, descendants included; `hover_delays(enter, leave)` (`:257`) delays it on the virtual clock, so it is deterministic in tests.
- `on_link_hover` (`el/text/selection.rs:85`) reports `(Some(id), Some([x, y, w, h]))` on entering a link and `(None, None)` on leaving, scrolling away, a modal covering it or the text unmounting; links take no `hover_delays`. A press or keyboard activation reaches `on_link`, where `tx.link_rect()` (`el/tx/press.rs:159`) gives the line box to anchor at.
- A card over a trigger needs two flags (`over_trigger`, `over_card`) and closes only when both are false: the trigger's leave can land after the card's enter (`runtime/input/hover_delay.rs:57-64`; verified in Switchboard).
- Anchor cards with `.anchored_fit(anchor_key, Side::Bottom, Align::Center, gap)`: it flips, clamps 8 pt inside the window and shrinks to the room (`runtime/anchor.rs:172-263`). Anchors match one exact key and take the first match (`runtime/anchor.rs:19-37`).
- rune-kit's `HoverCard` (`rune-kit-core/src/overlays/hover_card.rs:12-205`) mounts through `rune_kit::root(base, overlays)` (`rune-headless/src/lib.rs:547`, re-exported at `rune-kit-core/src/lib.rs:183`).

## 12. Context menus

Drawn menus are core Rune surfaces; the row captures its target at the press and every item reads only that.

```rust
/// The row captures its own target at the press; menu items read only that.
pub fn session_row(id: &str) -> El {
    let id = id.to_owned();
    col().key(format!("row:{id}")).child(text(id.clone())).on_secondary_press(move |s: &mut Menus, at: PointerPress, _tx: &mut Tx| {
        s.target = Some(id.clone());
        s.at = Some((at.x, at.y));
    })
}

/// Mounted after the base so it draws and hits above it.
pub fn overlay(s: &Menus) -> Vec<El> {
    let Some((x, y)) = s.at else { return Vec::new() };
    let point = el().key("ctx-point").absolute(x, y).size(size::ZERO, size::ZERO).unmirrored().a11y_hidden();
    let menu = col()
        .key("ctx-menu")
        .role("menu")
        .anchored_fit("ctx-point", Side::Bottom, Align::Start, size::MENU_GAP)
        .focusable(true)
        .no_focus_ring()
        .modal_tx(true, |s: &mut Menus, _tx: &mut Tx| s.at = None)
        .child(text("Fork").key("ctx-fork"));
    vec![point, menu]
}

pub fn native(id: &str) -> El {
    el().key(format!("native:{id}")).on_secondary_press(|_: &mut Menus, p: PointerPress, tx: &mut Tx| {
        let menu = PopupMenu::new().item(PopupItem::new("fork", "Fork")).separator().item(PopupItem::new("delete", "Delete"));
        tx.popup_menu(menu, p, |s: &mut Menus, picked: Option<&str>, _tx: &mut Tx| s.picked = picked.map(str::to_owned));
    })
}
```

- **Verified:** a secondary click on `row:s1` sets the target and mounts `ctx-menu`; Escape runs the `modal_tx` dismiss; a secondary click on the native target opens a three-entry `rt.popup_menu()` and `rt.resolve_popup(Some("delete"))` calls `on_pick` with `"delete"`.
- `on_secondary_press` (`el/handlers.rs:634`) fires on release inside the element and for the Menu key and Shift+F10; the **nearest** handler wins (`runtime/input/secondary.rs:111-142`).
- A `focusable(true)` modal surface with no focusable child before it takes initial focus itself (`runtime/input/modal_focus.rs:319-333`); `modal_tx` swallows wheels outside it (`el/focus/modal.rs:27-115`). The active modal is the topmost: a modal nested inside another wins, else the one painted last (`runtime/input/focus/mod.rs:376-417`): mount overlays in stacking order (lightbox, hover card, menu, picker, confirm sheet).
- On macOS a right-click elsewhere only closes the open menu (`runtime/input/secondary.rs:40-62`).
- A drawn menu that closes on a scroll outside it, as `NSPopover`'s transient behaviour does: `.modal_wheel_outside(true)` after `modal_tx` (`el/focus/modal.rs:94-115`); without it `modal_tx` swallows outside wheels. **Verified** in `ccm-ui`'s `tests/offline/row_menu.rs` with `rt.wheel` over a row.
- In process, `rt.secondary_down(x, y)` then `rt.secondary_up(x, y)` reach the nearest `on_secondary_press`, and `rt.window_focus(false)` runs `App::on_focus(false)` (**verified**, `tests/offline/row_menu.rs`).
- A row's hover-revealed ⋯: `.hover_group()` on the row, `.group_opacity(0, 1)` on the button (and `(1, 0)` on what it covers), the button `pin`ned out of flow so it adds no height (`el/visuals/interaction.rs:172,204`, `el/layout/place.rs:310`). The hidden button still takes presses, and a press on it reaches its own `on_press`, not the row's (**verified**, `tests/offline/row_menu.rs`).
- A drawn menu is still translucent 300 ms after opening (its entrance animates) unless an ancestor's `instant_changes()` lands it, as `ccm-ui`'s root does (verified in Switchboard; `tests/offline/motion.rs`).
- Native `NSMenu` (`Tx::popup_menu`, `popup_menu/mod.rs:483`) supports text, SF Symbols, checks and submenus only; `on_pick` runs exactly once, `None` on dismiss. Scripts answer with `{"type":"menu-pick","id":"delete"}` or `{"type":"menu-cancel"}`.

## 13. Tokens

Core tokens live at `rune::tok` (`rune-core/src/tok.rs`): `tok::theme(dark) -> Theme` (`:171`; fields `bg card card_border text text_secondary separator control_track control_off indicator knob hover press shadow shadow_soft edge knob_shadow`), `tok::accent(i, dark)` (`:215`), `tok::space::{S1=4,S2=8,S3=12,S6=24}`, `tok::radius::{SM=6,MD=8,LG=12}`, `tok::type_::{BODY,LABEL,SECTION,TITLE,MONO_CAPTION}`, `tok::motion::{SNAP, SETTLE, GLIDE, POP, SNAPPY, DEFAULT, ..}` (`rune-motion/src/tokens.rs:12-41`). Colours: `rune::{oklch, oklcha, hex}`, `Color::{WHITE, BLACK, TRANSPARENT}.alpha(a)`. rune-kit components read a `Kit` (`Kit::neutral(dark)`, `rune-kit-core/src/tokens/neutral.rs:17`).

Read `cx.system_dark()` in the view so `--theme light|dark` and `Env::new(dark, scale)` both switch it. `ccm-ui/src/tokens` is the only place colour literals live (`checks.toml` `rust-ui-color-literal`); a spacing or size two views share gets a token there, and a one-off stays where it is used:

Translucent fills composite in gamma (sRGB) space (`Color::premul_srgb`, `rune::color::over`), not linearly: a contrast check on a tinted row composites as the renderer does (`ccm-ui/src/tokens/tests.rs` `drawn_over`), which matches the PNG's pixels.

```rust
pub mod size {
    pub const ROW_ESTIMATE: f32 = 48.0;
    pub const WINDOW: (f32, f32) = (1280.0, 800.0);
    pub const PANE: (f32, f32) = (480.0, 320.0);
    pub const MENU_GAP: f32 = 4.0;
    pub const ZERO: f32 = 0.0;
    pub const FILL: f32 = 1.0;
}
pub mod type_ {
    use rune::TextStyle;
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0);
    pub const TITLE: TextStyle = TextStyle::new(15.0, 600.0);
    pub const CODE: TextStyle = TextStyle::new(12.0, 400.0).mono();
}
pub const SNAP: Spring = tok::motion::SNAPPY;

pub fn palette(dark: bool) -> Palette {
    let t = tok::theme(dark);
    Palette { bg: t.bg, text: t.text, muted: t.text_secondary, accent: tok::accent(0, dark), running: oklch(0.72, 0.17, 150.0) }
}
```

## 14. Testing

```rust
fn rt(running: bool) -> Runtime<Win> {
    let state = Win { running, key: "win-test".into(), ..Win::default() };
    let mut rt = Runtime::new(state, windows::view, (640.0, 400.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

#[test]
fn close_request_hook_defers_while_running_and_close_anyway_requests_shell_close() {
    let mut rt = rt(true);
    let mut resp = CloseResponse::Close;
    rt.update(|s, tx| resp = windows::on_close_request(s, tx));
    assert_eq!(resp, CloseResponse::Defer);
    assert!(rt.state.confirm_close);
    assert_eq!(rt.shell_request, None);
    rt.update(windows::close_anyway);
    assert_eq!(rt.shell_request, Some(Shell::Close));
}
```

```rust
#[test]
fn a_push_from_another_thread_lands_on_the_next_frame() {
    let mut rt = App::new(skeleton::spec()).headless_runtime((480.0, 320.0), Env::new(true, 2.0));
    rt.frame(0.0);
    let feed = rt.state.feed.clone();
    std::thread::spawn(move || feed.push("from worker".into())).join().unwrap_or_else(|_| panic!("worker panicked"));
    rt.frame(0.0);
    assert_eq!(rt.state.lines, ["from worker"]);
}

fn key(k: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key: k, mods }
}
// Inside return_sends_shift_return_breaks_and_mid_turn_sends_queue:
    let Some((x, y)) = rt.find("composer") else { panic!("no composer") };
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    rt.key(key(Key::Text("one".into()), Mods::default()));
    rt.key(key(Key::Enter, Mods { shift: true, ..Mods::default() }));
```

`App::headless_runtime` (whole app, `playground/testing.rs:8-28`) runs `init`, `setup` with a waker that wakes the `AppHandle` queue, `poll`, `on_key`, fonts, the `AppHandle` update queue (drained at the start of each `rt.frame`) and the main window's close and quit hooks through `rt.request_close()` and `rt.request_quit(reason)`; never `on_ready` (`headless_runtime_with_on_ready` opts in) or argv.

- `Runtime::new(state, view, size, env)` (`runtime.rs:648`); `frame(dt)` (`runtime/api/frame.rs:11`), `update` (`runtime/api/update.rs:87`), `elements` (`runtime/api/elements.rs:11`), `find` (`:25`, a key, a full path, or a `"row/child"` key path; returns the centre), `presented(key) -> Option<([f32; 4], f32)>` (`:74`), `take_url_requests` (`runtime/api/motion.rs:204`); input at `runtime/input/api.rs` (pointer `:21-79`, `secondary_*` `:210-218`, `key` `:317`, `paste` `:325`, `popup_menu` `:683`, `resolve_popup` `:685`, `selected_text` `:800`); `headless_runtime` at `playground/testing.rs:26`.
- Tests never `.unwrap()`/`.expect()` (the crate roots deny them, `--all-targets` included): `let Some(..) = .. else { panic!(..) }` or `unwrap_or_else(|e| panic!("…: {e}"))`.
- Inspect with `rt.state`, `rt.elements()` (`ElementInfo { key, path, role, text, rect, .. }`), `rt.presented(key)`, `rt.shell_request`, `rt.accessibility_json()`, `rt.popup_menu()`. Without `rt.use_clipboard(&rune::clipboard::memory())` a runtime never touches the OS clipboard (`rune-transfer/src/clipboard.rs:5-6`).
- A ⌘- or ⇧-click (toggle a row into a pick, pick a range): hold the modifiers with `rt.physical_input(PhysicalInput::Modifiers(mods))` before the press and release them after; the press handler reads them with `tx.mods()` (`el/tx/keys.rs:100`; **verified** in `ccm-ui`'s `tests/offline/session_select.rs`). `Mods` has a `logo` field beside `cmd`: macOS reports ⌘ as both.
- `Tx::open_folder(options, on_answer)` asks for a folder (`file_dialog.rs:727`); in process `rt.file_dialog()` names it `FileDialogKind::Folder` and `rt.resolve_file_dialog(Some(path))` answers it on the next frame (**verified**, `tests/offline/session_new.rs`).
- **Gotcha (verified):** when a `virtual_rows` list reorders (a new sort), its rows glide to their new places on the growth stack's spring, so `rt.elements()` tops read the old order for a few frames. `virtual_rows` needs a growth stack on the same element (`el/virtual_rows.rs:25`), so it cannot be dropped: `ccm-ui` gives every list `tokens::motion::STILL_GROWTH` (`Spring::NONE`, `edge::NO_MASK`) and its rows land in the frame that commits them.
- **`ccm-ui` holds still (verified, `tests/offline/motion.rs`):** the window root carries `.motion(STILL).instant_changes().hover_motion_within(Anim::INSTANT, Anim::INSTANT)`: `instant_changes` lands every mount, unmount and layout change under it (`el/motion.rs:456`), `Spring::NONE` its colour changes, and `hover_motion_within` every hover track, kit controls and anchored overlays included (`el/visuals/motion.rs:336`). Jumps use `Tx::scroll_to_instant` / `scroll_to_bottom_instant`. `checks.toml` `rust-ui-motion` refuses transitions, loops, `Tx::animated` and gliding scroll requests in `ccm-ui/src`. With nothing animating, `rt.frame` can return false on a frame whose layout handler changed state (the chat dock's cap): `support::settle` waits for two quiet frames.
- **Gotcha (verified):** a long virtual list keeps mounting rows for a frame or two after a jump while nothing moves, so `rt.frame` stays true there; assert the scroll offset and `ElementInfo::moving`, not the frame count.
- **Gotcha (verified):** presses at one virtual instant count as one multi-click (`Runtime::double_click_interval`, `runtime.rs:580`): three in-process clicks with `rt.frame(0.0)` between them never fire the third press's handler. Step `rt.frame(rt.double_click_interval + 0.01)` after each click (`ccm-ui`'s `tests/offline/support.rs` `click`), and space a script's taps past the interval (the `ccm-app` walks use 0.7 s).
- `rune::is_headless()` is **false** under `cargo test` (**verified**), so guards keyed on it don't protect `Runtime` tests: never create a tray or notifier from `setup`, `poll` or `view`.
- Run every in-process runtime with `set_paint_keep_strict(true)` and every spawned binary with `RUNE_PAINT_KEEP_STRICT=1`, so a paint-keep mismatch (a release-only glitch) panics naming the subtree (verified in Switchboard).
- **Measuring frames:** `rt.frame(dt)` returns whether anything still animates, never a duration: time it with `Instant` around the call, in an `#[ignore]`d test binary of its own (`ccm-ui`'s `tests/perf/scroll.rs` and its siblings, run one test at a time by `make perf-client`) so no other test shares the cores. Count your own view runs and rows built (`State.view_stats`) beside `rt.stats.commits` and `rt.text.shaped`.
- **Paint keep, observed in `ccm-ui`:** under a fractional fast scroll `RUNE_PAINT_KEEP_LOG=1` reports transcript rows as `moved` (painted again); a row body's `clip_rounded(0)` declines the shifted copy for most of what it holds (`runtime/paint/shift.rs:377-382`). Deep inside a row Rune does copy shifted: a ticked GFM task (`- [x]`) about ten lists and quotes deep fails the strict keep with `…/control would have copied what differs: instances`, because rune-kit's checkbox draws its pixel-snapped ✓ icon (`markdown/render/blocks.rs` `task_item_body`), while an open task (no icon) passes. Not root-caused upstream at 9adfeaf (the strict gate below still panics there); the torture fixture's deep tasks are open, and `transcript_gates/strict.rs`'s `a_ticked_task_deep_in_the_torture_mix_still_trips_the_strict_paint_keep` ticks them and expects the panic, so a fix upstream shows.
- Offscreen pictures: `rune::render::{Gpu::test_headless, Renderer::render_runtime_to_offscreen, write_png}` (`render/device.rs:431`, `render/offscreen.rs:237,315`). One `Gpu` (about 0.34 s) serves a renderer per thread; the dev-profile PNG encoder costs about 50 ms a picture (measured with every matrix worker running), so write PNGs only on request (`CCM_WRITE_SNAPS=1`). Keep one `Renderer` per runtime across its pictures (**verified**): the glyph atlas uploads only what changed since the last render, so a fresh renderer for a later picture draws text with glyphs missing. A text's `Span::bg` paints as a rect instance at full opacity only once a new element's entrance has settled (frames until `rt.frame` returns false). A PNG decodes with `rune::image::png_rgba8(&bytes)` (`rune-image/src/decode.rs:493`).

- **Copy as image** (verified, `content_height_is_the_roots_and_a_card_measures_itself`): no API draws a subtree, so build a second `Runtime` over a snapshot of the row, its root `col().w_full().h_full()` holding a keyed card. `Runtime::content_height()` is the root's height (the viewport's here, `runtime/window_requests.rs:853-858`), so read the card's rect, size the viewport to it and draw:

```rust
pub fn picture(src: &str, width: f32, scale: f32) -> Result<ClipboardImage, String> {
    let mut rt = Runtime::new(Snapshot(src.to_owned()), shot, (width, 100.0), Env::new(true, scale));
    rt.frame(0.0);
    let Some(h) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("card")).map(|e| e.rect[3]) else {
        return Err("no card".into());
    };
    rt.set_viewport((width, h), scale);
    rt.settle_all();
    rt.frame(0.0);
    let gpu = Gpu::try_new(Gpu::instance(), None)?;
    let (w, h) = ((width * scale) as u32, (h * scale).ceil() as u32);
    let target = Offscreen::new(&gpu.device, w, h);
    Renderer::new(&gpu.device, OFFSCREEN_FORMAT).render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    ClipboardImage::from_rgba(w, h, &target.read(&gpu.device)).ok_or_else(|| "too big for the clipboard".into())
}
```

  It runs on a worker thread (runtime and device are its own); hand the image back and `tx.copy_rich(ClipboardContent::default().with_image(img))`. Keep the height under `max_texture_dimension_2d` (16384 here) by lowering the scale. A `DiffView` binds to the state holding its `DiffState`, so the snapshot's state holds its own states over the same patch.

### Headless CLI (the `ccm-app` binary). Only through `client/scripts/app-tests.sh`.

Headless means `--snap`, `--tree`, `--html`, `--video`, `--strip`, `--list-scenes`, `--list-windows`, or `--script/--trace/--frames/--out` without `--native` (`tooling/args.rs:512-533`). `--realtime` alone is **not** headless and opens a window; `ccm-app` exits 2 when its raw argv asks for a test run that Rune does not see as headless.

```sh
ccm-app --snap out.png [--scene NAME] [--at 0.4] [--size 1280x800] [--scale 2] [--theme light|dark] [--window KEY]
ccm-app --tree out.json [--at T]                        # elements, text, rects, accessibility, popupMenu
ccm-app --script s.json --snap end.png --tree end.json  # virtual clock, deterministic
ccm-app --script s.json --realtime --tree t.json        # wall clock; runs on_ready (the live walks only)
ccm-app --list-scenes; ccm-app --list-windows
```

- Default theme is dark (`tooling/headless.rs:213`). Two `--snap` runs give byte-identical PNGs (verified in Switchboard).
- A script is a JSON array of `{"t": seconds, ...}` (`tooling/script.rs:29-495`). Pointer: `{"type":"tap"|"click"|"double-click"|"secondary-click"|"down"|"up"|"move"|"drag","key":"elkey"}` or `"x","y"`. Keys: `{"type":"type","text":"hi"}`, `{"type":"key","name":"Enter","shift":true,"cmd":true}` (`key` is the element, `name` the key). Other input: `wheel`, `scroll`, `paste`, `ime`, `resize`, `{"type":"mark","name":"end"}`. Menus: `menu-pick`, `menu-cancel`. Files: `drop_files`, `file-dialog`, `file-dialog-cancel`. Windows: `{"window":"KEY"}` alone focuses an open window, and on any other event targets it. App events: `{"close_request":true}`, `{"quit_request":true}`, `{"reopen":true}`, `{"open_url":"ccm://…"}`, `{"open_files":[…]}`, `{"focus":false}` (`script.rs:61-141`).
- A key path in a script names every keyed element between its ends; unkeyed steps are skipped (`runtime/commit/path.rs:210-225`), while a `--tree` element `path` keeps them (`t1/#0/b2`). A link's id (a Markdown link's URL) works as a key.
- `"wait_s"` on an event with a `key` waits in wall time for that key with the virtual clock held (`tooling/headless/windows.rs:761-797`), so it never resolves for an element that mounts only after an app timer: wait for what is up, then let `t` move the clock.
- `{"type":"type","text":…}` types one character every `every` seconds (default 0.035, `tooling/script.rs:332-338`): a key meant after the text needs a `t` past `t + 0.035 × chars`, or it lands mid-word (verified: an Enter 0.2 s after "Hello from the walk" sent "Hello").
- To wait on a state rather than an element, key the element by the state (the chat dock keys its activity words `activity-ended` once a turn is over) and put `wait_s` on an event at that key (`ccm-app`'s `tests/offline/chat.rs`). The backend's own timers (a card's arrival dwell) run on its wall clock, not on the script's virtual time.
- A run lasts until 1 s after the last event, or `--at mark:NAME±S`, which also takes the `--snap`/`--tree` at that mark (`tooling/headless/timeline.rs:20-45`); elements still animating out carry `"exiting": true`. Under `--realtime` each mark prints `rune-mark NAME T` (`tooling/headless.rs:498-502`).
- A live or footprint walk (`ccm-app`'s `tests/support/live.rs`) waits by reading each `rune-mark NAME T` line from stdout as it prints and acts at that mark (a `phys_footprint` read, the walk's checks); nothing sleeps, and a live script waits on keys, never on time.

## 15. Platform guards

- `rune::is_headless() -> bool` (`tooling/args.rs:555-569`) parses process argv once: true for the headless flags above, false in `cargo test`, plain runs and release builds without `tooling`.
- `Tray::new(TraySpec, Fn(TrayEvent) + Send + Sync)` (`tray.rs:387`) is **not** shimmed: it creates a real `NSStatusItem` even headless, on the main thread, so create it in `main` before `run()` and keep it alive. `rune-notify` is not shimmed either; `available()` is false for an unbundled binary (`rune-notify/src/lib.rs:393-412`), so a dev run posts nothing. Never `rune_notify::bring_to_front()` (`:792`): with a tray it can message the status-bar window and abort (`checks.toml` `rust-notify-bring-to-front`); bring a window forward with `AppHandle::open()` or `WindowHandle::focus()`.

```rust
/// Create in `main` before `run()`, on the main thread; keep the Tray alive.
pub fn make_tray() -> Option<Tray> {
    if rune::is_headless() {
        return None;
    }
    let icon = TrayIcon::rgba(16, 16, vec![0; 16 * 16 * 4]).template(true);
    let spec = TraySpec::new("ccm", "Claude Code Manager", icon).menu(vec![TrayItem::action("quit", "Quit")]);
    Tray::new(spec, |ev: TrayEvent| eprintln!("tray: {ev:?}")).ok()
}

pub fn notify(id: &str, title: &str, body: &str) -> bool {
    if rune::is_headless() || !rune_notify::available() {
        return false;
    }
    rune_notify::post(&rune_notify::Notification::new(id, title).body(body))
}
```

- **Colour scheme overrides:** `Tx::set_color_scheme(ColorScheme)` (`el/tx/window.rs:193`) sets `NSWindow.appearance` (ignored headless) and freezes `cx.system_dark()` while it holds (vendored winit `window_delegate.rs:464-466`): with a theme setting, derive dark or light from the setting and use the call only for native chrome.
- Headless shims cover the native menu, Keychain, clipboard, global shortcuts and URL opens; a headless binary run hosts `open_window` windows without a native window (§3). A real-window check (Spaces, focus across windows, deep links from a bundle, the system clipboard) is a user check.

## 16. Struct-literal pitfalls

Rune's `AGENTS.md:46` lists the types apps build as literals, which break whenever a pub field is added: `AppSpec`, `Env`, `PaletteSeed`, `TextStyle`, `RunOptions`, `ScrollSpec`, `Span`, `ByteFrame`, `SurfaceDraw`, `LayerSpec`, `WindowSpec<S>`. `WindowOptions` and `OverlaySpec` are `#[non_exhaustive]`: build them with `WindowOptions::default()` or `OverlaySpec::new(..)` and builder methods.

| Type | Use | Not |
|---|---|---|
| `AppSpec` | `AppSpec { setup: Some(..), ..AppSpec::new(title, size, init, view) }` | a full literal |
| `Env` | `Env::new(dark, scale)` | `Env { system_dark, scale }` |
| `ScrollSpec` | `ScrollSpec::stick_bottom()` / `ScrollSpec::default()` | `ScrollSpec { stick_bottom: true }` |
| `Span` | `Span::new(a, b).bold().color(c)` | `Span { start, end, .. }` |
| `TextStyle` (no `Default`) | `TextStyle::new(size, weight).mono()` | a literal |
| `RunOptions`, `LayerSpec`, `Elevation` | `T { field, ..Default::default() }` | a full literal |
| `WindowOptions`, `MarkdownStyle`, `DiffState`, `DiffOptions` | builders (`WindowOptions::default().resizable(..)`, `from_kit(..).text(..)`, `DiffState::new`, `DiffOptions::new().context(4)`) | `#[non_exhaustive]` or private fields: no literal compiles |

`Mods` derives `Default` (`Mods { cmd: true, ..Mods::default() }`, `rune-edit/src/keys.rs:102`); `KeyEvent` has none, so write `KeyEvent { key, mods }` or `KeyEvent::from(key)` (`keys.rs:484`). `KeyEvent` implements `Drop` (`keys.rs:490`): match on `&ev.key`, never move a field out.

## 17. Images

- `rune::image::ImageCache::load_scaled(bytes, side_pt, scale)` (`rune-image/src/cache.rs:239-267`) decodes at the drawn size, first frame only; plain `load` (`:129-147`) animates in a window. Keep the `Image` in state once the bytes land and draw with `pixels_fit(image.pixels(), SurfaceFit::Fill)` for thumbnails, `Fit` for the lightbox (`el/visuals/image.rs:27`). Tests decode with `Image::wait()` (`rune-image/src/image.rs:171-176`). Never `ImageCache::url`, `ImageCache::file` or `El::web_image`: they fetch outside the backend.
- Put `.radius(r)` on the element carrying `pixels_fit`, not on a parent: a parent's radius does not clip its children (`el/visuals/image.rs:6-33`).
- An image draws as a render instance with `params[1] == KIND_IMAGE` inside the element's rect (device pixels, ×scale).
