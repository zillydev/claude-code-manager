# Remote Machines & Unified Daemon

## Goal & Scope

Run Claude Code, Antigravity (`agy`), and Codex agents on both this Mac and any number of SSH-accessible remote machines (e.g., Linux/`omarchy`) with a single unified local-feeling UX in `Claude Code Manager.app`. Agents survive quitting/restarting the Mac app (local) and closing the laptop lid (remote). Every machine's `ccm _daemon` owns its own session state and metadata so future mobile clients connect to both Mac and Linux hosts over the same framed protocol.

**Deferred (out of v1):** Settings UI revamp (`Settings → Machines` / per-machine `Settings → Sessions` UI — v1 configures remotes via `config.json` + `ccm machine` CLI), `localhost:PORT` SSH port-forwarding on link click (v1.1), automatic remote binary upload (v1 uses manual `cargo install` on remotes), cloud relay, and cross-machine thread migration.

## Architecture & Crate Boundaries

- **`HostEngine` (`client/crates/ccm-core/src/real/engine.rs`):** Extracts machine-owned runtime (`Hosts`, `Store`, `Poller`, `Catalog`, canonical `MetaStore`, `ComposerStore`, `ConfigStore` sessions slice, `ReturnedStore`, `PendingStore`, `InfoStore`, durable read watermarks, rekey meta migration, auto-retitling, `ListDirs`, `ReadImage`) from `RealBackend`.
- **`Backend` trait (`client/crates/ccm-core/src/backend.rs`):** Object-safe `Send + Sync` seam consumed by `ccm-ui`. In-process `RealBackend` implements it for fast deterministic headless/snapshot tests; production `ccm-app` uses `MultiBackend` over `DaemonBackend` connections (`LocalSocketTransport` + `SshBridgeTransport`).
- **Unified `ccm _daemon` (`crates/orch`):** Wraps one `HostEngine` serving both existing `ccm session` CLI verbs and persistent duplex UI `Attach` streams on the same Unix socket. CLI and UI share one `Hosts` instance (zero `SessionLock` self-contention; `Machine` tracks UI-originated sessions with original `PromptId`, images, modes, and request answers). `crates/cli` keeps zero Rune dependencies (`check-structure.sh`).
- **App helper packaging:** `client/scripts/bundle-app.sh` bundles `ccm` inside `Claude Code Manager.app` for deterministic local daemon launch. Wire protocol compatibility (`protocol_min..=protocol_max`) is independent of binary size/mtime auto-retirement so bundled and CLI-installed `ccm` never fight.

## Wire Protocol, Reconnect & Ownership

- **Framing & Serde:** 4-byte unsigned big-endian length prefix + UTF-8 JSON over any bidirectional byte stream (Unix socket, SSH stdio pipe, or future Tailscale WebSocket). `client/crates/ccm-domain/src/backend/wire.rs` defines an adjacently tagged envelope (`#[serde(tag = "type", content = "data")]`) round-tripping every `Command` and `Event` variant without Serde internal-tag sequence/field-collision failures. Large transcripts/images enforce bounded frame/chunk caps.
- **Handshake (`Hello` → `Welcome`):** Exchanges `protocol`, persistent `machine_id` (UUID in durable state dir, pinned per configured machine), per-process `daemon_epoch`, `home`, `os`, `build_id`, server clock (for skew correction), and `capabilities`.
- **Per-client isolation:** Each `Attach` client gets its own `Views` table, namespaced window keys/request IDs, and bounded outgoing queue (slow readers disconnect and resnapshot rather than stalling `Hosts`). Disconnect drops that client's `Views` and watchers immediately while keeping all CLI `Hosts` alive.
- **Reconnect & mutation safety:** On laptop wake or suspect socket, send `Ping(nonce)` with a 3 s deadline; timeout drops the connection generation and reconnects with jittered backoff. On reattach, register subscriptions before snapshot capture, deliver authoritative documents/activity, re-open visible transcripts, and force unconditional `ChatCommand::Snapshot` (reconciling via `(host, seq)` and resetting floors on `daemon_epoch` change). Never auto-replay unacked `Send`s; track by client `PromptId`, make `ReturnedPrompt` delivery explicitly acked, and surface ambiguous sends for explicit retry.
- **Metadata & settings ownership:** Each daemon owns `MetaStore` (`session-meta.json`), `ComposerStore` (`composer.json`), durable read watermarks, `ChatInfo`, and machine-local `sessions` settings (`binary_path`, permissions, sandbox). Writes serialize on the daemon and broadcast `(daemon_epoch, rev, origin_client, op_id)` so multi-client optimistic edits reconcile cleanly. Each client device owns only UI prefs (Theme, Typography, Behavior, Integrations), its `machines` list, and a read-only offline snapshot cache per remote.

## Lifecycle, Linux & SSH

- **Idle reap & daemon exit:** Warm CLI hosts reap after 10 minutes idle (`Timers::default`) even while UI clients are attached, resuming transparently by session ID on the next prompt. On-demand daemons exit 60 s after zero warm hosts, zero in-flight mutations, and zero attached UI clients; installed systemd daemons stay resident.
- **SSH bridge (`ccm _bridge`):** Mac spawns `ssh` with `BatchMode=yes`, no PTY, `ServerAliveInterval`, and one quoted remote command probing explicit `ccm_path` → `$HOME/.cargo/bin/ccm` → `PATH` (avoiding noisy login-shell stdout). `_bridge` connects to the remote Unix socket (auto-starting detached `ccm _daemon` via `setsid()` with no inherited SSH descriptors if absent) and shuttles framed bytes; SSH EOF detaches only that bridge.
- **Linux service (`ccm daemon install|uninstall|status`):** Installs a `systemd --user` unit running foreground `ccm _daemon --persist` inside a dedicated `ccm.slice` (configurable `MemoryHigh`/`MemoryMax`, `Restart=on-failure`, `WantedBy=default.target`), reports `loginctl` `Linger` status, and preserves `process/linux.rs` PSS/`VmRSS` reporting.
- **Quit (`⌘Q`) & window close:** Closing any window (including the last) releases its views silently with no prompt. `⌘Q` prompts only when busy **local** sessions exist (A1 layout: `Stop local & quit` Danger left stopping only the listed sessions, `Cancel` Esc, `Quit & keep running` Accent Return autofocus; 0 remotes uses `Stop & quit`). Remote hosts never block quit.

## Behavior State Table

| Trigger | Connection / UI | Local hosts | Remote hosts |
|---|---|---|---|
| App startup | Paint cached rows; connect per machine | Attach or auto-start | Attach independently |
| Connected | Live streams & synced edits `(epoch, rev, op_id)` | Continue | Continue |
| Close any window (incl. last) | Release window's `Views`; no prompt | Continue | Continue |
| `⌘Q`, no busy local hosts | Flush & detach; no prompt | Warm until 10m reap | Continue |
| `⌘Q` → Quit & keep running | Flush & detach (default / Return) | Continue | Continue |
| `⌘Q` → Stop local & quit | Stop listed local hosts, await exit, detach | Listed local hosts end | Continue |
| `⌘Q` → Cancel | Remain attached (Esc) | Continue | Continue |
| Laptop sleeps | Connections suspect; wake grace reset | Survive (OS may suspend) | Continue independently |
| Laptop wakes | 3 s `Ping(nonce)` → reconnect + forced `ChatSnapshot` | Reattach | Reattach independently |
| Remote unreachable | Dimmed cached rows, typable draft, quiet retry | Unaffected | Continue on remote host |

## Unified UX Contract (Pinned Targets in `screenshots/remote-machines-m1/`)

- **Sidebar & Find:** Unified `Waiting → Unread → Running → Idle` list across `This Mac` + `N` remotes. Remote rows append quiet `· <machine>` in `head()` (truncates before project; `This Mac` unlabelled; no `, offline` text). Offline remotes dim by ink (`p.muted`), show hollow muted rings for last-known active sessions, and drop Waiting/Running to `Other` while keeping `Unread` as `Unread`. Conditional `Machine` filter chip appears with 1+ remotes; `machine:` operator added to concurrent `GlobalFind` fan-out. `ProjectPick` merges same-name repos across machines and splits `Dir` only on same-machine collisions.
- **`+ New` & Remote Browser:** Merged `Recent` across online machines; `Other folder…` keeps macOS `NSOpenPanel` for `This Mac`; `Browse <machine>…` reuses the menu surface over `ListDirs` (`Return` enters/starts, `Tab` completes, `Backspace` goes up, `~` expands per machine `$HOME`).
- **Composer, Open Tab & Desktop Seams:** Offline composer stays typable (Send & card answers disabled; local draft syncs on reconnect, never auto-sent). `Open` tab (`⌘4`) groups by machine with amber Waiting dots and omits offline hosts from badge counts. `Details` adds a `machine` row for remotes. `Open in Zed` uses `ssh://<host>/<abs-path>`; remote file links open in Zed or copy `<host>:<path>`. Local composer attachments read on the Mac; transcript `ReadImage` routes to the session's machine.

## Milestones & Verification

- **M1 — Local Daemon Unification (`remote-machines-m1`):** Extract `HostEngine` & `Backend` trait, adjacently tagged `wire.rs` + framing, unify `crates/orch` daemon (`Attach` + CLI sharing `Hosts`), canonical stores, durable read watermarks, `bundle-app.sh` helper packaging, and `⌘Q` A1 dialog. Key test: UI + `ccm session` coexistence, mid-turn detach/reattach from fresh client with forced `ChatSnapshot`, single driver/lock verified, plus `⌘Q` snapshot test.
- **M2 — Multi-Machine Engine & SSH Transport (`remote-machines-m2`):** `MachineId`/`SessionKey`, `MultiBackend`, `ConnectionSupervisor` (wake probe, backoff, offline isolation), read-only offline cache, `SshBridgeTransport`, `ccm _bridge`, `ccm daemon install`, `ccm machine add/rm/ls`, `ListDirs`, `ReadImage` split, concurrent `GlobalFind` fan-out.
- **M3 — Remote UX (`remote-machines-m3`):** Unified sidebar pills/offline treatment/Machine filter, merged `+ New` + inline remote folder browser, machine-grouped `Open` tab, typable offline composer, `Details` machine row, remote `Open in Zed` & transcript file links, headless snapshots & live QA.
- **Gates:** `make test` (fmt, clippy, `scripts/check`, `file_size_test.sh`, `spec_hygiene_test.sh`, `check-structure.sh`, zero Rune in `crates/cli`, offline unit/integration suites) per milestone, plus `make test-live` when touching drivers/store/live paths and headless UI PNG comparison on M1 (`⌘Q`) and M3.
