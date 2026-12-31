# claude-code-manager

The product is the Rust + Rune app in `client/`, its own Cargo workspace (run cargo from `client/`, `cargo fmt --check` and never `--all`), bundled as `Claude Code Manager.app`. `crates/core`, `crates/query` and `crates/cli` are the shared crates in the root workspace; `scripts/` holds the shared tooling (the checker, the recording tools, the CLI lanes, the test lock, the work slots and `land.sh`).

## Loop: align first, build fast

Design Pass -> Build -> Verify against reality -> 1–3 screenshots -> the user says "merge".

- **Design Pass** comes before any code on a UI or behavior change; skip it only for a bugfix with one obvious fix. Pin one concrete target with the user. UI: 2–3 quick mockups or single-case PNGs (`CCM_SNAPS_ONLY=<case> CCM_WRITE_SNAPS=1` writes the case's PNGs to `client/target/tmp/snaps/`). Behavior: a state table of at most 10 rows, taken from real CLI output and real on-disk session files. Ask only what would change what gets built; decide the rest yourself and show the choice in the target. Save the pinned target under `screenshots/<branch>/`; research stays in chat as bullets.
- **Specs** only for multi-part features: `docs/specs/<date>-<name>.md`, at most 150 lines, no `*-notes.md` or `*.patch` (`scripts/tests/spec_hygiene_test.sh`).
- **Merging**, only after the user's "merge": `scripts/land.sh <branch> "<msg>" [--todo <id> ...] [--no-ship]` from the main checkout. When `main` has moved since the gates ran, rebase in the worktree and rerun them before landing. `land.sh` squashes onto `main`, removes the worktree and branch, closes todos, pushes `main` to `origin`, rebuilds `ccm` when `CCM_SOURCES` changed, and runs `install-app.sh` when `APP_SOURCES` changed so the user has nothing left to run (pass `--no-ship` on all but the last branch in a multi-branch batch so push and installs run once at the end). When this repo is a space's `repos/<id>`, run it from that main copy (`ccm repo ls claude-code-manager --path`); it lands through `ccm repo land`, which pushes each branch at once.

## Definition of done

1. `make test-client`: `scripts/check`, fmt, clippy, the offline tests and `check-structure.sh`. After a change under `crates/` or `scripts/`, run `make test` instead, which runs the shared crates' and scripts' tests and then `make test-client`. Add `make perf` after a transcript, list, find or streaming change.
2. UI: write the case's PNG, crop the changed region at 2× beside the pinned target, and look at both. The headless PNG and its element tree are this client's user-level exercise.
3. Run `make test-live` (the installed `claude`, `agy`, `codex` and `opencode`, real model turns, each test in its own sandbox) after a change to `ccm-core`'s `claude/`, `agy/`, `codex/`, `opencode/`, `service_driver.rs`, `http.rs`, `hosts/` or `real/`, to `crates/core/src/store/` or to `ccm-app`'s live path, and after upgrading any of the four CLIs; report the versions they print. A CLI's lifecycle (start, exit, fork, resume) is never verified by a stand-in alone. After a `claude` upgrade, also run `scripts/wire-check --record`: it records the canary scenarios with the new CLI in the lane into scratch, runs them through the translator and the renderer, and names the envelopes that changed.
4. Report 1–3 screenshot paths (target beside result), split into **Verified mechanically** and **What only the user can check**: usually empty; a macOS desktop seam (bundle launch, Dock icon, Spaces/focus, the system clipboard, opening Zed or a browser) adds one line to check in the installed app after landing.

## Shared Mac

- Never run `ccm-app` yourself: only through `client/scripts/app-tests.sh`, which runs it headless (`--snap`, `--tree`, `--script`). The release binary runs only inside `make app`'s refusal probe; never `open` the built `Claude Code Manager.app`, and install it only through `scripts/land.sh` on a user-approved merge.
- `client/scripts/profiles.sha256` pins the cargo profiles, build flags and Rune features that keep headless runs windowless. Change them only with the user's sign-off, in the same commit.
- Other sessions work in sibling worktrees at the same time: a test keeps its files, CLI config dirs and homes in its own `TempDir`, never at a fixed path under `/tmp`, `~/.config` or `client/target`; whatever it draws on the GPU holds a GPU slot (`ccm-ui/tests/shared/gpu_slot.rs`, rule `rust-test-gpu-slot`), and `app-tests.sh` refuses a cargo target dir shared with another checkout.
- `make perf` queues behind other checkouts' runs (`scripts/test-lock.sh`), and `make test`, `make test-client` and each test binary of a bare `cargo test` in the root workspace (`scripts/cargo-runner.sh`) take one of this Mac's 3 work slots (`scripts/work-slot.sh`, `CCM_WORK_SLOTS`); a wait there is not a hang.
- Everything untimed runs at utility QoS (`$(COOL)`, `scripts/cool.sh`) with 4 compiler jobs per checkout (`.cargo/config.toml`). In `client/`, test ccm-core as `cargo test -p ccm-core -p ccm-ui --lib --test offline`: alone, it resolves other features and compiles the shared crates again.

## Code

- One cohesive responsibility per module, no god-files. About 500 lines is a soft guideline: go past it only when the code reads better together, and otherwise split by state machine, view or adapter.
- Shared colors, typography, spacing and motion live in `ccm-ui/src/tokens/`. Colors are enforced (`rust-ui-color-literal`); a spacing or size that two views share gets a token, and a one-off stays where it is used.
- Production `src/` never calls `.unwrap()` or `.expect()`; test code may.
- `ccm-domain` and `ccm-core` stay Rune-free, and only `ccm-core` reaches `crates/core` (`check-structure.sh`).
- Read `docs/rune-cheatsheet.md` before writing a view, and grep Rune's source at the pinned rev rather than guessing an API.
- A correction a pattern can catch becomes a `[[rule]]` in `checks.toml`, a clippy lint or a test whose message names the root-cause fix, before it becomes a sentence here. Never raise `.checks-baseline.json` to make a check pass.
