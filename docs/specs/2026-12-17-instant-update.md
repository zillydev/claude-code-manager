# Instant in-app update and handoff

`Claude Code Manager.app` installs locally via `make install` while the app is running. This spec adds the macOS pre-warming, bundle-change detection, in-app **Update ready · Restart** flow, and zero-overhead native handoff so restarting into a newly installed build takes tens of milliseconds without interrupting sessions hosted in the unified `ccm` daemon.

## Architecture

1. **Install-time pre-warming & atomic swap (`client/scripts/install-app.sh` + `ccm-app`)**
   - After `ditto` + `codesign --verify --strict` into the staging bundle `$new`, `install-app.sh` strips `com.apple.quarantine` and runs `$new/Contents/MacOS/ClaudeCodeManager --stage-warm` and `$new/Contents/MacOS/ccm --version` in parallel (bounded timeout, non-fatal).
   - `--stage-warm` runs before `NSApplication`/WindowServer initialization (zero window/Dock icon), prints `ccm-app <version>`, clears macOS's once-per-file AMFI/`syspolicyd` scan, checks `MTLCreateSystemDefaultDevice`, runs `rune::prewarm_gpu_with` to warm Rune's Metal PSO cache for the new Mach-O `LC_UUID`, and exits under a 3 s watchdog.
   - `$new/Contents/MacOS/ClaudeCodeManager --swap-bundle "$new" "$dest" "$old"` requires three distinct siblings and an unused backup path. Success consumes `$new` and leaves the verified bundle at `$dest`. On first install `$old` stays absent. On replacement the helper parks the incoming bundle at `$old` and exchanges it with `$dest` using `renamex_np(RENAME_SWAP)`. The installer removes the displaced bundle at `$old`.
   - On `ENOTSUP` or `EINVAL` the helper restores staging, moves the destination aside and restores it if installation fails. The installer uses its signal-guarded `mv` path for binaries without the swap handler. A supported helper's failure stops installation.

2. **On-disk update detection & compatibility (`ccm-app/src/update/watch.rs`)**
   - On launch inside a `.app` bundle (or under `CCM_WATCH_BUNDLE` in tests), `MacUpdateHost` snapshots `(CFBundleShortVersionString, CFBundleVersion, CCMCommit)` and the executable's `(dev, ino)` from `Contents/Info.plist` and `Contents/MacOS/ClaudeCodeManager`.
   - A lightweight non-blocking poll (throttled to ~2 s, or immediately on window focus) re-reads `Info.plist` + executable stat. When the on-disk bundle differs and verifies (`CFBundleIdentifier == dev.zilly.claude-code-manager`, executable present), it transitions to `UpdateState::Ready`.
   - A background worker runs the target bundle’s `Contents/MacOS/ccm _attach` desktop handshake. The watcher caches a successful handshake for that build and executable identity and retries blocked probes on later polls. A failed handshake supplies `blocked_reason` for `UpdateState::Ready`. The desktop connection keeps the daemon alive even after active turns finish.

3. **Native `--apply-update` handoff (`ccm-app/src/update/handoff/`)**
   - Clicking **Restart** in the UI calls `UpdateHost::begin_restart(&relaunch_args)`, which spawns the *new* (already pre-warmed) canonical bundle executable detached with `--apply-update --wait <pid> --dest <bundle> --config-dir <dir> --relaunch [-- <args...>]` and returns immediately so the UI can call `tx.quit()`, bypassing the busy-session quit dialog (`MultiBackend::shutdown` detaches without stopping sessions).
   - Intercepted right after `refuse_unless_headless` in `main()` (before `NSApplication` / Dock icon):
     1. Clears any stale failure receipt when `--relaunch` is set, then starts a detached `F_RDADVISE` page-cache prefetcher (`warm.rs`) over the Mach-O `__TEXT` head (up to 32 MiB), `__DATA_CONST`, `Contents/MacOS/ccm`, and config files, overlapping 100% with the exiting app's `on_quit`.
     2. Waits on the exiting PID with `kqueue(EVFILT_PROC, NOTE_EXIT)` (30 s bounded timeout, ~50 µs wakeup).
     3. Re-reads the installed bundle after exit so a concurrent install determines both the recorded target and the executable launched via `posix_spawn` (`POSIX_SPAWN_SETSID | POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK`, `responsibility_spawnattrs_setdisclaim` via `dlsym`) with an inherited readiness pipe (`CCM_UPDATE_READY_FD=3`). The helper and the launched main thread request `QOS_CLASS_USER_INTERACTIVE` via `pthread_set_qos_class_self_np` during handoff. The SDK’s `pthread/spawn.h` limits the spawn QoS attribute to utility and background.
     4. Watches the pipe and `EVFILT_PROC NOTE_EXIT` in one `kqueue` for up to 5 s. `'M'` confirms entry into `main()` and `'R'` confirms presentation of the first frame. If the deadline passes after `'M'` with the app still running, the handoff succeeds without `frame_us` because the window may be covered or minimized.
     5. Falls back to `/usr/bin/open` (Launch Services) if `posix_spawn` fails. A failed fallback, timeout before `'M'`, or early exit before `'R'` writes `<config_dir>/update-failure.json`.
     6. Runs `LSRegisterURL` after `'R'` or a successful post-`'M'` timeout and writes microsecond milestones to `<config_dir>/update-timing.json` and `<config_dir>/update.log`.

4. **Startup fast-path & multi-window restore (`ccm-app/src/main.rs` + `ccm-ui`)**
   - `main()` keeps `refuse_unless_headless(...)` as statement 1 (preserving `main_runs_the_headless_guard_first`), intercepts `--stage-warm`, `--swap-bundle`, and `--apply-update`, signals `'M'` (`signal_main_entered`), calls `rune::prewarm_gpu()` before `backend::choose`, restores every open window from `--relaunch-windows` (session, sidebar collapse/width, per-window list filters and sort, `WindowPlacement`, macOS Space ID via SkyLight + yabai SA before publishing its window number, and live hosted sessions via capability-gated `Command::ClaimHosts`, active window first with focus returned after sibling Spaces settle; falls back to legacy `--relaunch-session <id>` or `<machine>:<id>`) through `ccm_ui::app_with_update`, and signals `'R'` on Frame 1 presentation.

## State table

| State | Trigger | UI & behavior |
|---|---|---|
| `Current` | Launch / on-disk bundle matches running build | No pill; Settings → About shows version + build/commit |
| `Ready` (unblocked) | `make install` swaps newer bundle on disk | Sidebar footer shows compact **Update ready · Restart** pill (plus Settings → About button) |
| `Ready` (dismissed) | User clicks `×` on pill for this `(build, commit)` | Pill hides for that build; Settings → About still offers Restart; reappears if a newer build lands |
| `Ready` (blocked) | The installed helper requires a different duplex protocol | **Update ready** stays muted while the app is attached. Let active turns finish, quit the app so the older daemon can idle out, then reopen the app after the daemon exits. |
| `Restarting` | User clicks **Restart** | Spawns `--apply-update`, skips busy-session quit dialog, calls `tx.quit()`, detaches cleanly from daemon |
| `Failed` | `begin_restart` fails or previous handoff wrote `update-failure.json` | Inline warning notice with reason and Retry / Dismiss |
| Headless / dev binary | Not running from a `.app` bundle (no `CCM_WATCH_BUNDLE`) | `NoopUpdateHost`: watcher off, zero overhead |

## Constraints & verification

- `ccm-ui` stays free of macOS FFI/`libc`; it interacts strictly through `UpdateHost` (`ccm-ui/src/update.rs`).
- `ccm-domain` and `ccm-core` remain Rune-free (`check-structure.sh`). `profiles.sha256` and `client/Cargo.toml` remain unchanged (only existing workspace crates: `libc`, `serde`, `serde_json`).
- No `std::thread::sleep` in `client/**/*.rs` (`rust-sleeps` in `checks.toml`): use `kqueue` timeouts, `mpsc::recv_timeout`, or `ccm_core::timing`.
- Tests: unit/integration tests for `--stage-warm`, `--swap-bundle` (`RENAME_SWAP` + fallback), `--apply-update` (`kqueue`, `F_RDADVISE`, `'M'`/`'R'` pipe, fallback, failure receipt, timing JSON), bundle watcher, `install_app_test.sh`, and a headless `ccm-ui` snapshot PNG of the **Update ready · Restart** pill saved to `screenshots/feat-instant-update/`.
