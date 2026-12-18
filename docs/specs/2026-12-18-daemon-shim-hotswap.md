# Per-session shim (`ccm _shim`) for hot-swapping `ccm _daemon`

`ccm _daemon` owns discovery, settings, usage, `session-status.json`, window routing, journal, and CLI verbs. Moving each live CLI host into its own lightweight `ccm _shim` process lets `ccm _daemon` hot-swap automatically on upgrades without interrupting running Claude Code, Antigravity, or Codex turns on macOS or Linux.

## Architecture

1. **Per-session shim process (`ccm _shim`, `ccm-core/src/shim/` + `crates/cli`)**
   - One detached `ccm _shim` process owns one live session's `ChildGroup` (CLI + `/bin/sh` watchdog), `SessionLock`, `ChatDriver` (`ClaudeDriver` / `LineDriver`), and per-session `Session` state (`Queue`, `RequestLock`, `LiveTurn`, `Applied`, `ChatInfo`).
   - Listens on `<runtime_dir>/shims/<launch-id>.sock` (mode `0600`) using length-prefixed JSON frames (`SHIM_PROTOCOL = 1`).
   - Acquires `SessionLock` inside the shim so lock ownership stays unbroken across daemon restarts.
   - Tracks both `launch_id` (socket name) and `canonical_id` (updated on `SessionRekeyed`, e.g., Codex thread minting).
   - Buffers `ChatEvent`s in memory (bounded ring, e.g., 4096 events; on overflow drops the ring and marks resync so the next attach starts from a fresh `ChatSnapshot`) whenever no daemon is connected.
   - Enforces `idle_ttl_ms` on its own once idle (never killing an active turn or pending question/permission card when detached). Cleanly unlinks its `.sock` file on exit.

2. **Shim wire protocol (`ccm-domain/src/backend/shim.rs`)**
   - `SHIM_PROTOCOL: u32 = 1`, additive capabilities list for future extensions.
   - **Daemon -> Shim:**
     - `Attach { protocol_min, protocol_max }`
     - `Command { command: ChatCommand }` (`Send`, `Answer`, `Stop`, `Close`, `SetModel`, `SetEffort`, `SetMode`, `SetUltracode`, `StopTask`)
     - `SyncDisk { seq: u64 }` (Agy `sync_before_disk_delta` barrier)
     - `Detach` (daemon is hot-swapping or exiting cleanly; shim keeps CLI alive and buffers events)
   - **Shim -> Daemon:**
     - `Hello { protocol, launch_id, canonical_id, provider, cwd, pid, pgid, phase, state, snapshot: ChatSnapshot, buffered: Vec<ChatEvent>, overflowed: bool }`
     - `Event { event: ChatEvent }`
     - `DiskSynced { seq: u64 }`
     - `Exited { exit: HostExit }`
     - `Error { message: String }`

3. **Host integration (`ccm-core/src/hosts/`)**
   - When `RealConfig.shim_exe` is `Some(path)` (set by `ccm _daemon`; `None` in direct in-process tests / scripted `DriverFactory` rigs), `Hosts` spawns `ccm _shim` and talks to it through a shim client instead of holding an in-process `ChildGroup`.
   - On startup, `Hosts::attach_shims(shims_dir)` scans `<runtime_dir>/shims/*.sock`: connects to each live shim, reads `Hello`, rehydrates `Session` + `Registry` + `forwards` (`launch_id -> canonical_id`), replays `buffered` events, and removes stale sockets (`ECONNREFUSED` / dead peer).
   - `Hosts::detach_for_reload()` sends `Detach` to every connected shim and drops client sockets without terminating any CLI or releasing `SessionLock`s.

4. **Automatic daemon hot-swap (`crates/orch` + `crates/cli` + `ccm-app`)**
   - `orch::protocol`: add `Request::Reload` and `Response::Reloading` (additive; compatible with existing clients).
   - **Upgrade direction (anti-ping-pong):** `OrchConfig::build_id` encodes `{version}-{size:x}-{mtime_ns:x}`. A connecting `ccm` triggers an automatic reload only when its binary mtime is **strictly newer** than the running daemon's `build_id` mtime (and protocol/roots are compatible), preventing ping-pong between `.cargo/bin/ccm` and `Claude Code Manager.app/Contents/MacOS/ccm`. `ccm daemon reload` forces a swap regardless of mtime.
   - `ccm _attach --probe` (used by `ccm-app`'s background update watcher) checks compatibility read-only without triggering a reload; actual `ccm _attach` (on launch / **Restart**) triggers automatic reload before printing the socket path.
   - **Swap sequence:**
     1. Old daemon receives `Request::Reload`, stops accepting new connections, sends `Detach` to all connected shims, sends `Response::Reloading` to active CLI `wait`/`watch` connections, closes desktop duplex sockets (their `ConnectionSupervisor` auto-reconnects), releases daemon locks, and exits (~10 ms).
     2. Caller waits for old daemon exit (`lock::await_exit`), spawns the new `ccm _daemon`, which binds the socket and runs `attach_shims()` before printing `ccm-daemon: ready`.
     3. Active `ccm session wait` / `watch` clients seeing `Response::Reloading` transparently reconnect via `orch::client` and continue waiting without losing completions or cards.
     4. If a running daemon is an older build that does not support `Request::Reload` (or rejects it), the caller falls back cleanly to existing shared-daemon behavior with zero disruption.

## State table

| Situation | Old daemon | Live shims (`ccm _shim`) | New daemon | Desktop UI & CLI `wait`/`watch` |
|---|---|---|---|---|
| Normal session start / resume | Spawns `ccm _shim` | Spawns CLI in `ChildGroup`, holds `SessionLock` | — | Streams `ChatEvent` unchanged |
| Newer `ccm` attaches (Restart or CLI verb) | Detaches shims, sends `Reloading`, exits (~10 ms) | Stay alive, CLIs stream, buffer `ChatEvent`s | Scans `shims/*.sock`, rehydrates `Hosts` + `Machine` + `session-status.json` | UI gets new daemon immediately; `wait`/`watch` auto-reconnect |
| Older `ccm` attaches | Serves normally (no reload) | Unaffected | — | No ping-pong between `.cargo/bin/ccm` and `.app` |
| Update watcher runs `ccm _attach --probe` | Answers read-only (no reload) | Unaffected | — | Zero reconnect flicker before user clicks Restart |
| Turn finishes or asks card during ~50 ms swap | Already exited | Buffers `TurnEnded` / `Request` card | Drains buffer on attach, updates UI + journal + status | Zero missed cards or completions |
| Codex rekeys temp UUID -> thread ID | Tracks forward | Keeps `<launch-id>.sock`, sends `launch_id` + `canonical_id` | Rebuilds `forwards` on attach | Session & `ClaimHosts` stay mapped |
| Agy writes `.db` mid-turn | — | Serves `SyncDisk` -> `DiskSynced` | Calls `SyncDisk` before disk delta | Live transcript stays reconciled |
| Daemon crashes (SIGKILL) | Gone | Stay alive & buffer on EOF | Next attach starts daemon and reattaches shims | Live sessions survive daemon crash |
| Shim/CLI exits while daemon detached | — | Watchdog cleans group, unlinks `.sock` | Removes stale `.sock`, marks ended from journal/disk | No phantom running session |
| Explicit `Stop` / `Close` / idle TTL | Sends `Close` to shim | Terminates `ChildGroup`, unlocks, unlinks `.sock`, exits | Drops host, updates status | Zero stray processes |

## Constraints & verification

- `ccm-domain` and `ccm-core` remain Rune-free (`check-structure.sh`). Production `src/` never calls `.unwrap()` / `.expect()`; no `std::thread::sleep` in `client/**/*.rs`.
- In-process tests (`shim_exe: None` / scripted `DriverFactory`) stay fast and unchanged; dedicated shim tests exercise real `ccm _shim` subprocesses against scripted stand-ins and real CLIs.
- Verification gates: `make test` (all root crates, scripts, `spec_hygiene_test.sh`, and `make test-client`) plus `make test-live` (`claude`, `agy`, `codex`) including a live daemon hot-swap mid-turn test.
