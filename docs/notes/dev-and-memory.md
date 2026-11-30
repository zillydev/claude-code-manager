# Dev loop and memory notes

## `make dev` does not watch Rust files

- `make dev` runs `scripts/dev.sh` (Vite + a relaunch loop on exit code 75), not `cargo tauri dev`. Automatic Rust-watch relaunches stole focus and yanked windows onto the active macOS Space.
- `scripts/dev.sh` starts only from the user's own interactive terminal: it refuses a non-tty stdin or a Claude Code session (`CLAUDE_CODE_SESSION_ID` / `CLAUDE_CODE_CHILD_SESSION`), and bare `make` / `make -p` run `help`, never `dev`. Agents use `scripts/agent-app.sh`; `scripts/tests/dev_launch_guard_test.sh` holds both.
- Frontend changes hot-reload through Vite HMR. Do not add a `server.watch.ignored` pattern matching `crates` in `vite.config.ts` — the frontend root is `crates/app/frontend`, so ignoring `**/crates/**` breaks HMR and makes relaunches serve stale modules.
- Rust changes are picked up by the user pressing **Develop → Rebuild & Relaunch (`⌘⇧R`)** inside the dev window, which rebuilds while windows stay up and restores open windows/sessions. Tell the user to press `⌘⇧R` after a Rust change instead of restarting `make dev`.

## System allocator over `mimalloc`

- `mimalloc` (v3.3, `purge_delay = 0`, `mi_collect` after discovery) loses to the macOS system allocator in the live app under sustained poll churn: ~175 MB steady vs. ~100 MB with system `malloc`, and ~300 MB retained after opening a 67 MB session where system `malloc` returned to ~100 MB within ~45 s (per-thread `mimalloc` heaps strand partly used pages when Tokio blocking threads exit).
- Standalone short-lived probes mislead because macOS `malloc` releases freed memory over ~40 s. Measure allocator or memory changes in the running app minutes after launch under live session churn using `phys_footprint` (`mimalloc` allocations appear as `IOAccelerator` / VM tag 100 in `footprint`). The remaining dominant consumer is each window's WebContent process.
