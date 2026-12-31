# Claude Code Manager desktop client (Rust + Rune)

The app: Claude Code Manager's sessions under a [Rune](https://github.com/anomalyco/rune) UI, read through the root workspace's `crates/core`. It is its own Cargo workspace (the root `Cargo.toml` excludes `client/`), so run cargo from `client/`. Read `docs/rune-cheatsheet.md` before writing a view, and grep Rune's source at the pinned rev rather than guessing an API.

## Crates

| Crate | Holds | May depend on |
|---|---|---|
| `ccm-domain` | The backend's serializable `Command`/`Event` contract and DTOs; the state machines (`machines::host` host and turn lifecycle, `machines::queue` queue/steer/interrupt, `machines::request` the request lock and cards, `machines::focus` Escape and the window router) with proptest invariants; the pure rules views share (`appearance`, `find`, `naming`, `marks`, `jump`, `rows`, `details`, `lineage`); window keys and the close decision; deep links. No I/O, no clock | std, `serde`, `regex`, test-only `proptest` |
| `ccm-core` | The `Backend` trait, Unix socket `DaemonBackend` and in-process `RealBackend`. The daemon and in-process adapter use `HostEngine` over `store` (discovery, transcripts, tail, fork, delete, find through `claude-code-manager-core`), `persist` (settings, meta, drafts, pending prompts, the status file, Zed) and `hosts` (one host per session running the domain machines over a `DriverFactory`). `ClaudeDriver` (`claude -p` stream-json), `AgyDriver` (`agy acp`), `CodexDriver` (`codex app-server`), and `OpenCodeDriver` (`opencode serve --service` over HTTP + SSE): a sans-IO translator plus a shell over `process::ChildGroup` or `service_driver::Link`. `real::scratch`, `real::live_log`, `timing` (every wall-clock delay) and the dev/test bin `ccm-replay` | `ccm-domain`, `claude-code-manager-core`, `serde`, `serde_json`, `uuid`, `libc`, `rusqlite` |
| `ccm-ui` | Rune views over `Arc<dyn Backend>`; `tokens` (colors, typography, spacing, motion); window state and the App hooks every window carries through one constructor; the pure, clock-free rules of the chat pane (`chat`), the sessions list (`list`) and global find's autocomplete (`search`) | `ccm-domain`, `ccm-core`, `rune`, `rune-kit` |
| `ccm-app` | The binary: the fail-closed headless guard, desktop attachment via the sibling `ccm _attach` helper (`backend.rs`, `local.rs`), the sandbox a headless run reads (`sandbox.rs`), `--live` (`live.rs`), `orderly_exit()` and notification clicks | all of the above, `rune-notify` |

`ccm-domain` and `ccm-core` never depend on a `rune*` crate, and only `ccm-core` has a path dependency outside `client/`, so a Rune bump touches only `ccm-ui` and `ccm-app` (`scripts/check-structure.sh`).

## Toolchain and Rune pin

- `rust-toolchain.toml` pins Rust `1.99.1`, the channel Rune builds on at its pinned rev.
- `rune`, `rune-kit` and `rune-notify` are pinned by git `rev` (`d863b17d`) in `[workspace.dependencies]`, and `[patch.crates-io]` names Rune's forks at the same rev, since Cargo never inherits a dependency's patches. A crate adds features at its own dependency line.
- A bump gets its own branch: move the rev, copy Rune's patch block and toolchain from that rev, rerun every target, re-pin `scripts/profiles.sha256` and re-check the cheatsheet.
- `Cargo.lock` is committed; every cargo command takes `--locked`.
- `[profile.dev.package.*]` builds Rune at `opt-level = 2` with debug assertions, which `rune` needs to compile its headless tooling (rune `tooling/args.rs:207-209`); without it a headless run would open a window. `scripts/profiles.sha256` pins these tables and Rune's features; change them only with the user's sign-off.
- `sccache` (the user's `rustc-wrapper`) is shared across worktrees through `.cargo/config.toml`'s `SCCACHE_BASEDIRS`: a fresh worktree's `cargo test --workspace --locked --no-run` takes about 49 s cold and 14 s warm.

## Tests

Every test runs `RealBackend`. Offline it reads the store fixtures under `crates/ccm-core/tests/fixtures/` (captured from real CLI runs and scrubbed; `store/MANIFEST.txt` stamps the CLI versions), and its CLIs are `ccm-replay` playing a recorded trace from `claude-wire/` or `agy-wire/`. The one fixture built at test time is the 2,000-turn session (`ccm-ui/tests/support/fixtures.rs` `long_session`). Live, it runs the installed `claude` and `agy` in a sandbox per test.

### Offline (`make test-client`)

- **`ccm-domain`**: unit tests and proptest invariants for the machines (the queue against a model CLI), the view rules, window keys, deep links and the wire shapes.
- **`ccm-core`** (`tests/offline/`): both drivers' translators over the recorded wire and their process shells over `ccm-replay` (`src/bin/ccm-replay.rs`: one trace under the live ids, a FIFO hold a written byte releases, an exit code or signal, companion lines written to the session file at a point in the trace, a log of stdin), plus inline `/bin/sh` and `python3` children for faults no trace holds; `ChildGroup` teardown; `hosts` over a scripted `DriverFactory`; the store and persist adapters over temp roots; `RealBackend` end to end through `Command`s and `Event`s.
- **`ccm-ui`** (`tests/offline/`, one target): `ccm_ui::app` under `headless_runtime` on `TestApp` (`tests/support/`: `RealBackend` over the fixtures, laid out once read-only or copied per mutating test, a pinned clock, the backend's waker pumping frames, `Drop` shutting it down), through Rune's real input paths on the virtual clock with `set_paint_keep_strict(true)`. `chat/` covers the chat pane's keys, cards, queue and restarts; `transcript/` the open transcript, find bar, mark lane, tool cards and turn actions; `transcript_gates/` the no-drift and fast-scroll gates; `pictures/` the picture matrix (every case at 1280×800 and 820×560 in dark and light, checked for its keys and the layout invariants, `pictures/negative.rs` proving each invariant can fail); `cheatsheet/` the cheatsheet's compiled snippets.
- **`ccm-app`** (`tests/offline/`, through `scripts/app-tests.sh` only): the bin's own tests (the headless guard, the `--live` and sandbox refusals) and `ccm-app --script --snap --tree` runs on the fixtures laid out in each run's own folder (`tests/support/mod.rs` `lay`): walks, chat walks over `ccm-replay`, deep links, silent window close, the quit dialog, snaps at both sizes, and `live_dry.rs`, which dry-runs the live fork-and-find script on the fixtures so a key no view draws fails before a model turn is spent.

`CCM_WRITE_SNAPS=1` writes each picture under `target/tmp/snaps/` (`<case>[-min-sidebar]-<dark|light>-<W>x<H>.png`, `capture-<name>.png`, `app-<name>.png`); `CCM_SNAPS_ONLY=<prefix>,…` runs only the cases so named.

### Live (`make test-live`)

Real model turns, on demand: after a change to `ccm-core`'s `claude/`, `agy/`, `codex/`, `opencode/`, `service_driver.rs`, `http.rs`, `hosts/` or `real/`, to `crates/core/src/store/`, to `ccm-app`'s live path, or after a CLI upgrade. `scripts/live-tests.sh --budget 45 [FILTER…]` runs two `#[ignore]`d trees at once, each test in its own sandbox (`ccm-core/tests/shared/live_sandbox.rs`: a `TempDir` with Claude's config dir signed in by `CLAUDE_CODE_OAUTH_TOKEN`, and an agy `HOME` holding a copy of only the signed-in agy home's auth and settings files):

- **`ccm-core/tests/integration/`**: `RealBackend` through `Command`s and `Event`s for both CLIs: a new session's turn reconciling with its file, Stop mid-reply, Close then resume, quit mid-turn, Stop before the CLI is ready, the model list before a first send, ultracode, effort and thinking summaries, a live shell tool call, and a background `sleep` keeping the session `Running` past the CLI's idle (a quit mid-sleep leaving no `sleep`).
- **`ccm-app/tests/live/`** (`live::`): `ccm-app --live --realtime --script --tree` walks a new Claude and Agy session through a reply, a follow-up and a Stop, forks each from its first reply and finds the run's token across both, checking the files on disk and the title Claude wrote.

The runner scrubs inherited `CLAUDE*`, `ANTHROPIC_*`, `AGY_*`, `GEMINI_*`, `ANTIGRAVITY_*`, `CCM_AGY_*` and `GOOGLE_*`, exits 2 when a sign-in is missing, prints both CLI versions, and fails when a tree passes no test, the slowest `finished in` reaches the budget (what its walks queued for a GPU slot behind other checkouts' runs taken off, `scripts/live-queue.sh`), or a recorded process group or session outlives the run. `ccm-app --live` refuses to start unless it is headless `--realtime` and every folder its environment names holds to `Scratch`'s rule (strictly inside the temp dir or this checkout's `client/target`, never under `~/Library`, `~/.claude`, `~/.gemini` or `<config>/claude-code-manager`); its backend writes the `ccm-live:` stderr lines the harness (`ccm-app/tests/support/live.rs`) reads, acting at each `rune-mark` with no sleeps, to check `on_quit` ran once and nothing outlived the run.

### Perf (`make perf`)

Run under the heavy-test lock, one test at a time, since load moves the gates. Every test is `#[ignore = "perf: make perf-client"]`, and each step fails unless its named test reported `ok`.

| Gate | Where | Bound |
|---|---|---|
| Scroll | `ccm-ui/tests/perf/scroll.rs` | 400 frames of a 28,800 pt/s wheel over the 2,000-turn session and the torture session: p90 < 8 ms, every row presented, at most 4 row bodies built a frame |
| Streaming | `perf/stream.rs` | 8 deltas a frame for 400 frames: the last delta within 2 frames; p90 < 20 ms on a short transcript, < 26 ms at the bottom of 2,000 turns |
| Find | `perf/find.rs` | global find's first hits, the in-session search and a ⌘G step: p90 < 50, 50 and 28 ms |
| Memory | `perf/memory.rs` (own process) | a second window adds ≤ 128 MiB; five open/close cycles grow ≤ 16 MiB |
| Footprint | `ccm-app/tests/live/footprint.rs` | the binary's `phys_footprint` on the 2,000-turn session, after wheeling to its top and back and after ten session switches: ≤ 2 × idle + 64 MiB |

## Headless runs

- Never run `ccm-app` yourself: a plain run opens a window and a Dock icon. It runs only through `scripts/app-tests.sh` with a headless flag (`--snap`, `--tree`, `--script`), and the release binary only inside `scripts/bundle-app.sh`'s refusal probe. `tests/support/mod.rs` `spawn` refuses to start a process unless `app-tests.sh` set `CCM_APP_TESTS=1` after its structure gates and tooling test.
- A headless run reads only the folders its environment names (`src/sandbox.rs`): `HOME`, `CLAUDE_CONFIG_DIR`, `CCM_AGY_HOME` (or `CCM_AGY_ROOT`) and `CLAUDE_CODE_MANAGER_CONFIG_DIR` must each hold to `Scratch`'s rule, or it exits 1, so it never opens the user's own sessions. Its CLIs come from its `PATH` (`ccm-replay` in the tests) and start only in a scratch folder.
- `main()` fails closed: its first statement, `refuse_unless_headless`, exits 2 before anything opens when the raw arguments ask for a test run (`TEST_RUN_FLAGS`: `--snap`, `--tree`, `--script`, `--trace`, `--realtime`, `--live`, as `--flag value` or `--flag=value`) that Rune does not see as headless. A new test-only flag joins `TEST_RUN_FLAGS`, or the door lock has a hole.
- Headless runs never open a second or native window, so focus, a real `window_number()`, native file dialogs, the system clipboard and the `/Applications` launch are verified only in the installed app (`docs/rune-cheatsheet.md` §3, "Not verified headless").

## App bundle

`make app` runs `scripts/bundle-app.sh [--dry-run]`, which packages the release `ccm-app` as `client/build/Claude Code Manager.app` (git-ignored) and never launches it; `make install` (`scripts/install-app.sh`, the user's own terminal only) installs it as `/Applications/Claude Code Manager.app`.

- Bundle id `dev.zilly.claude-code-manager`, executables `Contents/MacOS/ClaudeCodeManager` and `Contents/MacOS/ccm`, icon `assets/AppIcon.icns`; it declares both `claude-code-manager://` and `ccm://`, reads `~/.claude`, `~/.gemini`, `~/.codex` and `~/.config/claude-code-manager`, and publishes `session-status.json` there when the setting is on.
- Before the build it refuses any argument but `--dry-run` and any build-flag or profile override. It then checks the quit path (`orderly_exit()` before `app.run()`, `on_quit` calling `s.shutdown()` after the final window flush, `ccm-core`'s `TEARDOWN_TESTS` passing), that the release binary exits 2 on each of `--snap`, `--tree` and `--script`, and the ad-hoc signature.
- `install-app.sh` refuses an agent session and any other bundle id, and swaps the new bundle in atomically even while the installed copy is running (noting that the running process stays on the previous build until relaunched). A leftover `/Applications/Claude Code Manager Rune.app` only gets a one-line note; removing it is the user's call.

## Gates

`make test-client` (repo root; root `make test` ends with it) runs, in order: `python3 -B scripts/check` (the `rust-*` rules in `checks.toml`), `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, one prebuild of every test target (`cargo test --workspace --no-run`), then at once ccm-ui's `ui-offline` target, ccm-core's targets with every library's unit tests, `scripts/app-tests.sh` and `scripts/tests/{check_structure,app_tests,live_tests,bundle_app,install_app}_test.sh`. The suites select packages whose features match the workspace's, so none compiles a workspace crate again; one that does prints a warning. It builds the `#[ignore]`d live and perf tests and runs none of them.

- `cargo fmt --check`, never `--all`, which would follow the path dependency into `../crates`.
- `unwrap_used` and `expect_used` are denied in `[workspace.lints.clippy]` and at every `src/` crate root; `clippy.toml` allows them in `#[test]` functions and `#[cfg(test)]` modules, and each `tests/*/main.rs` allows them for its helpers.
- `scripts/check-structure.sh`: the rune-free boundary of `ccm-domain` and `ccm-core`, the domain's dependency allowlist, no path dependency leaving `client/` but `ccm-core`'s, the lint wiring, Rune's tooling kept in dev and test builds, and `check_profiles_pinned`. `scripts/tests/check_structure_test.sh` proves each check fails on a mutated copy.
- `scripts/app-tests.sh [FILTER…] [-- HARNESS ARGS]`: refuses build-flag overrides, any cargo option and a target dir other than this checkout's `client/target`; runs `check-structure.sh`, then `tests::rune_tooling_is_compiled_in` alone (it must report `1 passed`), then `CCM_APP_TESTS=1 cargo test -p ccm-app --locked` with the `ccm` helper `CCM_TEST_HELPER` names when that is this checkout's own `target/debug/ccm`, or else one it builds.
- `make test-client`, `make test-live`, `make app` and `make install` time nothing, so they run at utility QoS (all but the release build) and never take the heavy-test lock (`scripts/test-lock.sh`) that `make perf` queues on; `make test` and `make test-client` hold one of this Mac's 2 work slots (`scripts/work-slot.sh`, `CCM_WORK_SLOTS`), so a third checkout waits. Every test that draws on the GPU (a `ccm-app` run, a picture, a Copy as image) holds one of this Mac's 4 GPU slots (`CCM_GPU_SLOTS`, `ccm-ui/tests/shared/gpu_slot.rs`, rule `rust-test-gpu-slot`), since unbounded concurrent suites reset the GPU and fault Metal's shared shader cache.
- `make test-client-live`, `make perf-client`, `make build-client-app` and `make install-client-app` are aliases of `make test-live`, `make perf`, `make app` and `make install`.
