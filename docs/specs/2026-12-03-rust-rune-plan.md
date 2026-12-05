# Claude Code Manager — Rust + Rune Rewrite Plan (Chat-First, Claude + Agy)

Build contract for `client/`, a pure-Rust + [Rune](https://github.com/anomalyco/rune) desktop client replacing the Tauri/React/xterm UI. The unified Chat Pane becomes the default (and only) interaction surface for both **Claude Code** (`claude -p stream-json`) and **Antigravity CLI** (`agy acp`). `crates/core`, `crates/cli` (`ccm`), and `crates/query` stay intact; `crates/app` (Tauri) stays frozen as a fallback until cutover.

> References: `~/my/Dev/Personal/kb/agents/agentic-desktop-app-architecture.md`, `~/my/Dev/Personal/kb/platforms/rune-ui-framework.md`, `~/my/Dev/Personal/kb/agents/agy-acp-protocol.md`, `~/my/Dev/Personal/kb/agents/claude-code-headless-stream-json.md`, and `beeper-clone/client/` (proven Rune template).

## 1. Problem & Non-Goals

**Problem:** Multi-window Tauri holds one `WebContent` process per window (~80–220 MB dirty + ~130–400 MB reclaimable each), `Transcript.tsx` is unvirtualized, the Tauri/WebKit/Vite harness carries ~20 open reliability gaps (`TODOS.md`), and the existing Chat Pane does not support Antigravity (`agy`).

**Explicit non-goals:**
- No embedded terminal (`xterm.js` / `portable-pty`) and no "Open in Terminal" CLI escape hatch — pure chat UI only.
- No embedded `WKWebView` / `NSView` inside Rune.
- No client-server daemon or separate thread DB: on-disk Claude `.jsonl` and Agy `.db` stay the sole source of truth so sessions remain interchangeable with CLIs and `ccm`.
- No copy-on-edit message editor (`edit::commit` stays deferred); no notarized DMG or auto-updater in v1.

## 2. Architecture & 4-Crate Workspace Firewall (`client/`)

Separate Cargo workspace under `client/`, isolated from the root workspace until cutover, reusing `../crates/core` via path dependency. Pinned to Rune rev `86df731b7171f52c9918f288784dda6ed0327289`, Rust `1.99.1` (`client/rust-toolchain.toml`), and Rune's 8-crate `[patch.crates-io]` block.

```text
client/
├── Cargo.toml                 # Workspace, pinned Rune rev, [patch.crates-io], dev perf profile
├── rust-toolchain.toml        # 1.99.1 + clippy + rustfmt
└── crates/
    ├── ccm-domain/            # Pure Rust: zero I/O, zero async, zero Rune.
    │                          # Backend Command/Event DTOs + pure state machines + proptests.
    ├── ccm-core/              # Backend trait, RealBackend (../crates/core store/watcher +
    │                          # ClaudeDriver + AgyDriver + config/meta + status_file), FakeBackend.
    │                          # ZERO `rune*` dependency.
    ├── ccm-ui/                # Thin Rune + rune-kit views & single `tokens` module via Backend.
    └── ccm-app/               # Binary: RealBackend, Rune multi-window shell, headless CLI guards,
                               # fail-closed raw-arg check, orderly_exit() child-group teardown.
```

## 3. Core State Machines & Invariants (`ccm-domain` + `proptest`)

Model all four recurring-bug subsystems as pure state machines in `ccm-domain` with `proptest` invariants before wiring UI:

1. **Unified Host & Turn Lifecycle:** One active host per session app-wide (`ClaudeDriver` over `claude -p --input-format stream-json --output-format stream-json` or `AgyDriver` over `agy acp --disable-telemetry`). Child CLIs run in their own process group (`process_group(0)`) and are reaped on close/quit/drop so no CLI is orphaned. Live stream items reconcile 1-to-1 with `.jsonl`/`.db` turns on settle/reload with zero visual jump or duplicates. `AgyDriver` follows `kb/agents/agy-acp-protocol.md`: `writeTextFile: false`, `session/resume` (not `load`), `wait-for-prompt` on `session/cancel`, detached post-settle continuation for background commands/subagents, and `conversations/<id>.db` `step_type == 17` inspection for upstream API errors disguised as `end_turn`.
2. **Queue, Steer & Interrupt:** Mid-turn sends queue (Claude) or steer (`agy >= 1.5.0`); `Stop`/Esc/`⌘.`/`⌃C` stops the active turn without clearing drafts; queued prompts return to the composer on unexpected exit, close, or quit (flushed synchronously in `on_quit`).
3. **Unified Request Lock (Questions & Permissions):** One card model covering Claude `AskUserQuestion` + permission control requests, Agy `interaction_*` permission questions, and Agy `elicitation` `qN`/`qN_other` forms (numerically ordered). Enforces a 500 ms accidental-submit guard, single-flight in-flight lock (double-Enter never leaks as a prompt), and prevents Close-idle from killing a session waiting on user input.
4. **Focus, Escape & Multi-Window Router:** Declarative per-window Escape stack (`modal → menu/popover → find bar → request card → composer → stop`). Windows carry unique per-instance nonces (never colliding on reused labels), share one discovery/activity/meta state, publish `WindowHandle::window_number()` to `session-status.json`, and guard `⌘W`/`⌘Q` via `on_close_request`/`on_quit_request` when any hosted session is running or awaiting input.

## 4. v1 Feature Parity Scope

Full parity with current Manager features (`FEATURES.md`, minus Terminal tab) plus unified Claude + Agy Chat Pane as default:
- **Shell & Multi-window:** `⌘N` windows across Spaces, Obsidian-style sidebar tabs (Sessions `⌘1`, Bookmarks `⌘2`, Find `⌘3`, Open `⌘4`), project/provider/tag/time filters, sort, resize/collapse, deep links (`on_open_url`), Open in Zed, `session-status.json`, Settings (`⌘,`), dark/light themes + density + fonts.
- **Transcript & Navigation:** 120 fps `virtual_rows` + `stick_bottom()` + cross-row `selection_group`, `rune-kit` streaming Markdown/GFM tables/syntax highlighting, `DiffView` for file edits & `bashEditDiff`, all Claude & Agy tool/subagent/peer/AskAnswer/thinking cards, appearance modes (`⌘⇧D`), compaction & rewound branches, in-session Find (`⌘F`) + overview ruler, mark ticks (`⌘[`/`⌘]`), lineage tree, fork/delete/multi-delete, Copy as image (offscreen Metal PNG), inline image thumbnails + lightbox.
- **Default Chat Pane (Claude + Agy):** `auto_grow` composer, streaming turns, queued/steered messages, Stop/interrupt, Question & Permission cards, live activity row & clocks, `/` slash menu + command output, model/effort/mode picker (`⌥P`), error notices + Retry, per-session drafts & ↑/↓ recall surviving restarts.

## 5. Four-Layer Verification Pyramid (< 2 min total, 0 OS windows)

| Layer | Command | Scope & Budget |
|---|---|---|
| **L1 Domain** | `cargo test -p ccm-domain` | Pure unit + `proptest` invariants (< 2 s) |
| **L2 Core** | `cargo test -p ccm-core` | Offline store + scripted stdio `ClaudeDriver`/`AgyDriver` + `FakeBackend` (< 20 s); opt-in `make smoke-real-core` against `scripts/real-claude.sh` & `scripts/real-agy.sh` |
| **L3 UI + Binary** | `cargo test -p ccm-ui` + `client/scripts/app-tests.sh` | In-process `headless_runtime` + Metal renders (dark/light × 1280×800 & 820×560), layout-geometry invariants (no collapse/overflow/clip/anchor-drift), `RUNE_PAINT_KEEP_STRICT=1`, thin binary walks under `window-sampler.sh` (`windows=0`, `launchservices=0`; < 15 s) |
| **L4 Live Smoke** | `make test-client-l4` | Thin `--realtime` headless runs of `ccm-app` against real `claude` and real `agy acp` on agent lanes under `window-sampler.sh` (< 45 s) |

**Hard gates (enforced from Phase 1, zero debt in `client/`):** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `#![deny(clippy::unwrap_used, clippy::expect_used)]`, 400 LOC max per `.rs` file, `check-structure.sh` (rune-free `domain`/`core` + `profiles.sha256` lock), raw-arg fail-closed headless guard in `main()`, zero sleeps outside `Timing`, all UI colors/spacing in `tokens`. Client build and test changes get no `CHANGELOG.md` entry.

## 6. Phased Milestones & Exit Gates (1 Opus 5.5 Session per Phase/Slice)

| Phase | Branch | Deliverables | Exit Gate |
|---|---|---|---|
| **Phase 1** | `feat/rune-bootstrap` | `client/` workspace (Rune `86df731b`, Rust `1.99.1`, `../crates/core` dep), `docs/rune-cheatsheet.md`, `window-sampler.sh`, `check-structure.sh`, `profiles.sha256`, `test-lock.sh`, multi-window spike (`open_window`, `window_number`, `focus`, `on_close_request`, `on_open_url`), L1+L3 skeleton. | Clean `clippy -D warnings`; `../crates/core` + `rune` + `rune-kit` link cleanly; L1+L3 < 10 s; `window-sampler.sh` proves 0 windows; multi-window APIs verified. |
| **Phase 2** | `feat/rune-domain-core` | `ccm-domain` (4 state machines + `proptest`) + `ccm-core` (`RealBackend`, `ClaudeDriver`, `AgyDriver` via `agy acp`, `FakeBackend`, process-group teardown, config/meta/status_file) + L2 offline & real-lane tests. | L1 < 2 s, L2 offline < 20 s, real `claude` + real `agy acp` smoke pass with zero orphaned processes; zero `rune*` in domain/core; ≤ 400 LOC/file. |
| **Phase 3A** | `feat/rune-ui-shell` | `tokens`, multi-window shell, sidebar tabs (`⌘1`–`⌘4`), filters/tags/aliases/notes/status dots, focus & Escape router, Settings (`⌘,`), deep links, Open in Zed. | L3 dark/light renders + layout invariants green; multi-window & focus tests pass; 0 windows. |
| **Phase 3B** | `feat/rune-ui-transcript` | Virtualized 120 fps transcript, `rune-kit` Markdown/tables/syntax, `DiffView`, all Claude & Agy tool/subagent/peer/AskAnswer/thinking cards, appearance modes, compaction/branches, `⌘F` find + ruler, marks, lineage tree, fork/delete, Copy as image, lightbox. | Fast-scroll `p90 < 8 ms`; 0-px anchor drift; torture fixtures pass layout invariants in dark/light × wide/narrow. |
| **Phase 3C** | `feat/rune-ui-chat` | Default unified Chat Pane (Claude + Agy): `auto_grow` composer, live streaming, queue/steer + Stop, Question/Permission cards, activity clocks, `/` slash menu + output, model/effort/mode picker, error notices + Retry, drafts/recall across restarts. | All chat state-machine invariants + L3 interaction walks (incl. double-Enter, restart persistence, Agy `interaction_*` + `qN` forms) green. |
| **Phase 3D** | `feat/rune-l4-perf` | L4 `--realtime` live smoke on real `claude` + real `agy acp`, full dark/light picture matrix, footprint & 120 fps scroll gates (`make perf-client`), root `Makefile` integration (`make test-client`, `make test-client-l4`, `make pyramid-client`). | Full pyramid (L1–L4) < 2 min; 0 windows; memory & frame gates green. |
| **Phase 4** | `feat-rune-dogfood` | Ad-hoc signed `Claude Code Manager Rune.app` (`make build-client-app`: bundle id `com.zillydev.claude-code-manager.rune` beside the Tauri app, `ccm://` only, `session-status.rune.json`; flag overrides refused, quit-path teardown and the release binary's headless refusal checked, `codesign --verify --strict`), real-window macOS check (Spaces, clipboard, IME, deep links), 7-day daily use on Claude + Agy; then a cutover branch takes the Tauri name, bundle id, `claude-code-manager://` and `session-status.json`, and retires `crates/app`. | 7 days daily use without reverting to Tauri; Tauri frontend deleted cleanly. |
