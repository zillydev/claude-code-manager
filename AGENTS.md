# claude-manager

## Development loop

Propose -> Research -> Visual Grill (UI choices only) -> Build -> Rigorous Verify (`make test`, `make proofs`, and `make smoke-real` where it applies) -> 1–3 final screenshots -> the user says "merge".

- **Research:** ground decisions in real code, real on-disk session files and real CLI output. Findings stay in chat as concise bullets, never a committed `*-notes.md`.
- **Visual Grill:** only for a real UI/UX choice; skip it for bugfixes and obvious changes. Render 2–3 quick mockups or crops in the hidden agent copy (`verify-ui`, "Brainstorming the UI") and ask at most 2–4 high-impact questions; leave chords and layout minutiae to be judged live.
- **Specs:** only for multi-part features, at most 150 lines (Problem, Non-goals, State/Invariants, Verification); no `*-notes.md` or `*.patch` in `docs/specs/`. `scripts/tests/spec_hygiene_test.sh` enforces both.
- **WIP cap:** at most 2 active worktrees (1 feature, 1 urgent fix).
- **Merging**, only after the user's "merge": `scripts/land.sh <branch> "<msg>" [--todo <id> ...]` from the main checkout. It squash-merges, removes the worktree and branch, closes the todos and never pushes.

## Definition of done

Before handing a change to the user:

1. `make test`: `make lint` (`scripts/check` and clippy), `cargo test`, the shell tests in `scripts/tests/` (`guided_test.sh`, `real_claude_test.sh`, `real_agy_test.sh`, `agent_app_test.sh`, `spec_hygiene_test.sh`, `file_size_test.sh`, `test_lock_test.sh`, `land_test.sh`, `dev_launch_guard_test.sh`, `check_test.py`), the driver's page tests (`node --test scripts/ui-page/`), the frontend tests and `tsc --noEmit`.
2. Run `make smoke-real` (`scripts/smoke-real.sh [claude] [agy]`: the installed `claude` and `agy` in the hidden copy on the agents' lanes) when a change touches `crates/core/src/store/`, `crates/app/src/terminal/`, `crates/app/src/agy_terminal.rs` or `crates/app/src/chat/`, and after upgrading `claude` or `agy` locally; report the versions it prints. A change to a CLI's lifecycle (start, exit, close/reopen) or to working on a session a CLI holds open (fork, lock checks) is verified by it, never by `scripts/fake-claude` or `scripts/fake-agy` alone. It spends real model turns, so it is not part of `make test` or `make proofs`; a lane that is not logged in makes it exit 2 naming the one-time login command, which only the user runs.
3. For anything the UI shows, use the `verify-ui` skill: exercise the change in the hidden agent app (`scripts/agent-app.sh`, `scripts/ui`), look at the screenshots, check `scripts/ui logs`, and fix what you find. Save that walk as a proof in `scripts/proofs/` (the skill's "Proofs") and run `make proofs`: every proof must pass.
4. Report with 1–3 final screenshot paths (e.g. normal + narrow, or before/after; test results only for backend-only changes), split into **Verified mechanically** (what you exercised, the proofs you added, the `make test`, `make proofs` and `make smoke-real` results) and **What only the user can check** (usually empty; a change touching a macOS desktop seam (`/Applications` bundle launch incl. launchd `PATH` and Dock icon, Spaces/focus, the real system clipboard, opening external apps like Zed or a browser) adds exactly 1 real-app line for `make dev` / `make install`, and a change that only shows on the user's own data adds 1 `make dev` line). The user reviews the screenshots and says "merge" or what is off.
5. Prepare a guided check (`verify-ui`, "Guided check (rare)") only for a flow that writes real data (permanent delete, mutating `~/.claude/settings.json`) or auth/login, or when the user asks: ONE self-paced checklist of 2–3 bullets the user runs and answers once ("merge" or "X is off"), never multi-turn ping-pong.

Never run `make dev` or `make dev-guided`, or otherwise launch the user's own window; the `CM_AGENT` copy is the only instance you start, and for a guided check you prepare the sandbox and the user runs it. Dev-loop (`⌘⇧R` rebuild, Vite watch) and memory/allocator notes live in `docs/notes/dev-and-memory.md`.

## Checks

- When you correct an agent's mistake here, or the user corrects yours, make it a check before you make it a sentence: a `[[rule]]` in `checks.toml`, a clippy lint or a test, with a message that names the root-cause fix. Prose in this file is for what needs judgment.
- `.checks-baseline.json` is the ratchet: the timers already in the frontend pass, a new one fails. After removing some, `scripts/check --update` locks the lower count in. Never raise it to make a check pass.
- A delay that is itself the requirement (a "Copied" flash, a debounce) goes through `crates/app/frontend/src/lib/time.ts`; anything else waiting on a timer is fixing the wrong thing.

## Chat pane

- Experimental and off by default (Settings → Chat pane, `sessions.chatPaneEnabled`); with it off, no composer renders and no chat host starts. `docs/notes/chat-pane.md` holds its architecture, wire invariants, what is built and what is deferred.
- A proof that drives chat carries `# config: {"sessions":{"chatPaneEnabled":true}}`; every other proof runs with it off (`verify-ui`, "Proofs").

## Rune client (client/)

- `client/` is a separate Cargo workspace (the Rust + Rune rewrite; the root workspace excludes it): run its gates from `client/` as `client/README.md` lists them, `cargo fmt --check` and never `--all`.
- Never run `ccm-app` yourself: only through `client/scripts/app-tests.sh`, or `client/scripts/window-sampler.sh` with a headless flag (`--snap`, `--tree`, `--script`), and every sampler line must read `windows=0 launchservices=0 front-changed=no`. The release binary runs only inside `make build-client-app`'s refusal probe; never `open` the built `Claude Code Manager Rune.app`, and leave `make install-client-app` (which refuses an agent session) to the user. `--live-lanes` runs only through `client/scripts/live-tests.sh` (`make test-client-l4`).
- `make test-client` runs the client's offline gates (root `make test` does not). Run `make test-client-l4` and `make smoke-real-core` after a change to `ccm-core`'s `claude/`, `agy/`, `hosts/` or `real/` or to `ccm-app`'s live path, and report the versions they print; run `make perf-client` after a transcript, list, find or streaming change.
- Read `docs/rune-cheatsheet.md` before writing a view, and grep Rune's source at the pinned rev rather than guessing an API.
