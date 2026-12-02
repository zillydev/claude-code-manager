# Claude Code Manager desktop client (Rust + Rune)

The pure-Rust desktop client: Claude Code Manager's sessions under a [Rune](https://github.com/anomalyco/rune) UI, read through the root workspace's `crates/core`. It is its own Cargo workspace beside the Tauri app (the root `Cargo.toml` excludes `client/`, and neither workspace claims the other), so run every command below from `client/`. Current behavior lives in the code, this README and `docs/rune-cheatsheet.md` (Rune's APIs at the pinned rev: read it before writing a view, and check Rune's source at that rev rather than guessing). `docs/specs/2026-12-03-rust-rune-plan.md` is the architecture, test pyramid and phases.

## Crates

| Crate | Holds | May depend on |
|---|---|---|
| `ccm-domain` | Session DTOs, the backend's `Command`/`Event` shapes, window keys (`label#nonce`, never reused) and the close decision, `ccm://` deep links. No I/O, no async | std, test-only `proptest` |
| `ccm-core` | The `Backend` trait; `RealBackend` over `claude-code-manager-core`'s discovery (in-memory cache, so it never writes ccm's on-disk cache); `FakeBackend` with the `idle` and `busy` scenarios; `timing`, every wall-clock delay the client requires (the quit's exit deadline) | `ccm-domain`, `claude-code-manager-core` (`../crates/core`), test-only `tempfile` |
| `ccm-ui` | Rune views, `tokens`, window state and the App hooks every window carries through one constructor (close and quit guards, `on_close`, `on_quit` stopping the backend, `on_open_url`), driven only through `Backend` | `ccm-domain`, `ccm-core`, `rune` (with `native-file-dialog`), `rune-kit` (with `markdown`) |
| `ccm-app` | The binary: the fail-closed headless guard, backend choice, `orderly_exit()`, notification clicks | all of the above, `rune-notify` |

`ccm-domain` and `ccm-core` never depend on a `rune*` crate on any edge (normal, build or dev), and only `ccm-core` has a path dependency outside `client/` (`claude-code-manager-core`), so a Rune bump touches only `ccm-ui` and `ccm-app` and a store change touches one adapter.

## Toolchain and Rune pin

- `rust-toolchain.toml` pins Rust `1.99.1`, the channel Rune builds on at its pinned rev.
- `rune`, `rune-kit` and `rune-notify` are pinned by git `rev` (`86df731b`) in `Cargo.toml`'s `[workspace.dependencies]`, and the `[patch.crates-io]` block (Rune's forks of `wgpu-hal`, `naga`, `winit` and five more) names the same rev: Cargo never inherits a dependency's patches. A crate adds features at its own dependency line (`rune-kit = { workspace = true, features = ["markdown"] }`), so the workspace pins stay identical.
- Never bump either in passing. A bump gets its own branch: move the rev, copy Rune's `[patch.crates-io]` block and toolchain from that rev, rerun every layer, re-pin `scripts/profiles.sha256` and re-check `docs/rune-cheatsheet.md`.
- `Cargo.lock` is committed; every cargo command takes `--locked`.
- The `[profile.dev.package.*]` tables build Rune and its text stack at `opt-level = 2`, so a test's frame timings measure a build near release speed (an upper bound on a release one). The Rune crates keep debug assertions: `rune` compiles its `--snap`/`--tree`/`--script` tooling only with them (rune `tooling/args.rs:108-110`), and without it every headless run would open a real window (`rune_tooling_is_compiled_in`, `main()`'s guard and `check-structure.sh` refuse such a build); `rune` also reads debug-only fields of `rune-image`, so the Rune crates and Rune's `parley_engine` fork must all agree. Never change these tables to speed a run up.

## Verification layers

Measured 2026-12-03 on this Mac, warm, at load averages 4–14. Never open a window: every app run is headless and goes through the window sampler with **0 windows and 0 LaunchServices apps**.

| Layer | Command | Measured |
|---|---|---|
| L1 domain | `cargo test -p ccm-domain --locked`: unit tests and proptest invariants (window keys never collide across open, close and reuse; close allowed iff nothing hosted is busy; deep links round-trip) | 13 tests, `finished in` 0.04 s, 0.15 s wall |
| L2 core | `cargo test -p ccm-core --locked`: the fake's scenarios and wakers, and `tests/l2.rs` reading a fixture Claude root copied into a temp folder | 6 tests, 0.12 s wall |
| L3 in-process | `scripts/window-sampler.sh --expect l3- cargo test -p ccm-ui --locked`: `ccm_ui::app` under `headless_runtime` on `FakeBackend` through Rune's real input paths on the virtual clock, with `set_paint_keep_strict(true)`; `tests/l3/` is one target, the cheatsheet's compiled snippets (`tests/l3/cheatsheet/`) included, beside one unit test that every window comes from the one hooked constructor | 1 + 29 tests, `finished in` 0.04 s, 0.40 s wall under the sampler |
| L3 binary | `scripts/app-tests.sh` (never bare `cargo test -p ccm-app`): `check-structure.sh`, then under one sampler run the bin's own tests and `tests/l3/` running `ccm-app --fake-scenario=… --script --snap --tree` with `RUNE_PAINT_KEEP_STRICT=1`, each run in its own claimed folder with its own `HOME`, `RUNE_DIRS_ROOT` and `CLAUDE_CONFIG_DIR` | 4 + 5 tests, 8 processes, `finished in` 0.46 s, 1.80 s wall |

L1 + L3 together (`cargo test -p ccm-domain --locked && cargo test -p ccm-ui --locked && scripts/app-tests.sh`) take about 2.4 s warm (the plan's budget is < 10 s). Builds: a cold `cargo build --workspace --all-targets --locked` takes 42.5 s (295 s of CPU) with no compiler cache, and 4.8–6.4 s when the `sccache` that `~/.cargo/config.toml` sets as `rustc-wrapper` already holds the dependencies; a one-line change in `ccm-ui` rebuilds `ccm-app` in 0.63–0.66 s.

## Headless runs

- Never run `ccm-app` yourself: a plain run opens a window and a Dock icon on the user's Mac. It runs only through `scripts/window-sampler.sh` with a headless flag (`--snap`, `--tree` or `--script`), normally via `scripts/app-tests.sh`; `tests/support/mod.rs` `spawn` refuses to start a process unless the sampler set `CCM_WINDOW_SAMPLED=1`.
- A headless run needs `--fake-backend` or `--fake-scenario=NAME` (`ccm_core::fake::SCENARIOS`) and exits 1 otherwise, so it never reads the real `~/.claude`.
- `main()` fails closed: its first statement, `refuse_unless_headless`, exits 2 before anything opens when the raw arguments ask for a test run (`--snap`, `--tree`, `--script`, `--realtime`, `--fake-*`, in either `--flag value` or `--flag=value` form) that Rune does not see as headless. Unit tests cover the decision, and `main_runs_the_headless_guard_first` that `main` calls it first on the real arguments; no test runs the binary down that path, since a broken guard would open a window.
- Headless runs never open a second or native window, so focus, a real `window_number()`, the `on_ready` handle and the hooks of an `open_window` window are verified only by a real-window check (`docs/rune-cheatsheet.md` §3, "Not verified headless").
- In-process tests are safe by construction (`rune::open_window` under `cargo test` returns an unbound handle and opens nothing), and still run under the sampler.

## Gates

From `client/`:

- `cargo fmt --check`. Not `--all`: that also follows the path dependency into `../crates` and checks the root workspace at rustfmt's default width.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`. `unwrap_used` and `expect_used` are denied in `[workspace.lints.clippy]` and again at every crate root, tests included: use `unwrap_or_else(|e| panic!(…))` or `let … else { panic!(…) }`.
- `scripts/check-structure.sh` (about 1 s): at most 400 lines per `.rs` file under `client/`, the rune-free boundary of `ccm-domain` and `ccm-core`, the domain's empty dependency list, no path dependency leaving `client/` but `ccm-core`'s on `claude-code-manager-core` (so `crates/query` cannot carry the store in either), the lint wiring, Rune's tooling kept in dev and test builds, and `check_profiles_pinned`: the profiles, every manifest's `rune`/`rune-kit`/`rune-notify` dependencies and their resolved features hash to `scripts/profiles.sha256`, and no cargo config that applies (`client/`'s ancestors, any folder under `client/`, `CARGO_HOME`) sets a profile or `rustflags`. `scripts/cargo_facts.py` reads the manifests and configs as TOML, so a dotted key (`profile.test.debug-assertions = false`) counts like a table. Changing any needs the user's sign-off and the new hash (the `now:` line the failure prints) in the same commit.
- `scripts/tests/check_structure_test.sh` (about 12 s): every check above fails on a mutated scratch copy of `client/`, each with its own message, dotted keys and a crate's own `.cargo/config.toml` included.
- `scripts/window-sampler.sh --expect PREFIX [--at-most N] CMD…`: starts `CMD` only once `window-probe` is watching, then fails on any window, LaunchServices app, frontmost change or leftover process from the cargo target directory, on two samples (or the last sample and the stop) more than 100 ms apart, when no sample saw a `PREFIX` process, and past `--at-most`. It prints `window-sampler: samples=N windows=W launchservices=L front-changed=no procs-max=P expected-max=E samples-with-expected=K max-gap-ms=G` (measured gaps: 17–44 ms warm, 71 ms while a build ran). `l3-` names the in-process `tests/l3` binary, which lives about 40–60 ms, so on a loaded Mac whose gaps near that a run can see none of it; rerun then. A sampler ended by a signal stops the command, its witnesses and the probe; one killed outright leaves a probe that stops by itself once its parent is gone.
- `scripts/tests/window_sampler_test.sh` (about 6 s): the sampler on a scratch copy of `client/scripts`, with a stub probe each unsafe or unwatched report fails with its own message, and with the real probe a TERM or KILL to the sampler leaves no probe (nor, on TERM, the command) running and a probe stalled across the stop fails the gap.
- `scripts/app-tests.sh [FILTER…] [-- HARNESS ARGS]`: refuses `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS`, `CARGO_PROFILE_*`, `CARGO_TARGET_*_RUSTFLAGS` and every cargo option, runs `check-structure.sh`, then under one sampler run (`--at-most` twice the cores, `support::spawn`'s slots) `tests::rune_tooling_is_compiled_in` by its exact name, which must report `1 passed`, and then `cargo test -p ccm-app --locked`.
- From the repo root, `python3 -B scripts/check` (part of `make lint`) applies the `rust-*` rules in `checks.toml`: `rust-sleeps` (only in `ccm-core/src/timing.rs`), `rust-todo`, `rust-empty-closure`, `rust-comment-width`, `rust-ui-float-literal` (integer `Duration::from_*` literals too) and `rust-ui-color-literal` (literals live only in `ccm-ui/src/tokens.rs`), `rust-native-file-dialogs` and `rust-notify-bring-to-front`. Each message names the root-cause fix.

## Heavy-test lock

`scripts/test-lock.sh [--label NAME] CMD…` (repo root) runs `CMD` holding the Mac's one heavy-test lock (`/tmp/ccm-heavy-test.lock`, `CCM_HEAVY_LOCK`), so two checkouts' suites never share the cores and push each other's timing budgets over. A waiter prints the holder's pid, checkout and label once and every 60 s; dead, recycled-pid and holderless (10 s) locks are reclaimed; a nested call under the holder runs straight through (`CCM_HEAVY_LOCK_HELD`). The command is its own process group, so a signal ends the whole suite before the release, and a terminal stdin becomes `/dev/null`. No target takes it yet; `scripts/tests/test_lock_test.sh` (about 13 s, in `make test`) covers it.
