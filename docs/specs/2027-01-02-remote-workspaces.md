# Remote Workspaces in `ccm`

Full Spaces, repos, linked worktrees, workspaces, todos, automations, sessions, and nested workers on remote Linux hosts (`omarchy` and future servers/cloud VMs over SSH), driven from the macOS desktop app's unified list without affecting the Mac workflow. Supersedes the remote exclusions in `2026-12-23-workspaces-and-repos.md`, `2026-12-29-workspace-todos.md`, and `2026-12-28-automations.md`.

**Non-goals:** CLI remote mutations or cross-machine worker spawning (nested workers stay local to their host); cross-machine todo/registry sync (each host owns its stores; remote agents see their host's todos); `localhost:PORT` SSH forwarding; cloud relay/Tailscale WebSocket/mobile client; cross-machine thread migration; macOS builds on Linux.

## 1. Hard invariants (property-tested)

- **I1 (Zero-remote identity):** With zero configured remotes, `ProjectsDoc`, `TodosDoc`, `AutomationsDoc`, `Sessions`, and `Settings` stay on the `local_only()` shared-`Arc` fast path; UI trees, pixel snapshots (including Settings — hide the Machines helper when no remotes exist, or keep it off-canvas), allocations, and quit latency match single-machine baseline. Separate disabled from enabled remotes.
- **I2 (Per-sender isolation):** Every event mutates only state keyed by its sender `(MachineId, ...)` and validates `(sender, request_kind, owning_view)` before mutating state or consuming pending asks. Misaddressed device-only commands are rejected, never redirected to `Local`. Remote `OpenSession` events are rejected.
- **I3 (No remote-as-local path):** Remote paths wrap in `MachineFolder { machine, path }` and never become `Folder::local`, local `reveal_path`, or local Zed opens.
- **I4 (Write readiness & no silent replay):** Separate link-up from write readiness. Dependent writes (`Projects`, `Todos`, `Automations`, `SaveSessions`) require a fresh post-connect snapshot for the current connection generation (`conn_gen`). Never auto-replay unacknowledged writes or blind `NewSession` (use idempotent `creation_id` or explicit manual retry); transport `Ack` ≠ completion — on drop, report uncertain completion, reload, and reconcile. Offline write controls stay disabled (never queued). Preserve terminal `ProjectAction`/`AutomationAction` replies on queue overflow.
- **I5 (Offline stability):** Cached per-machine snapshots store per-document last-good data and sync times (`projects`, `todos`, `automations`, `settings`, `health`), distinguishing unavailable, stale, and confirmed empty. Publish projects before/with rows so offline remote workspaces never degrade to UUIDs under "Other". Stop the cache writer from recreating a cache deleted by `ccm machine rm`.
- **I6 (Bounded Mac `⌘Q`):** Expose pre-handshake SSH child cancellation and cancel connects/retries/upgrades immediately on quit. Run remote detach, cache flush, and child cleanup concurrently under one shared 500 ms deadline without joining unfinished workers on the quit thread; keep `Local`'s flush intact.
- **I7 (Bidirectional skew):** Keep `PROTOCOL = 2`. Negotiate each remote capability per connection (`remote_projects`, `remote_todos`, `remote_automations`, `health`) plus explicit desktop grant in both directions, checking eligibility atomically at enqueue and on replay. All new wire fields use `#[serde(default)]`; test frozen old/new encoders against opposite decoders including reconnect to a less capable daemon.
- **I8 (Dual-end read-only CLI):** `ccm --machine` uses a dedicated versioned read-only entry point (`ccm _read-v1`) taking a framed closed typed JSON request on stdin over a fixed quoted SSH command, validated on both sides before `restore_hooks` (old binaries reject unknown subcommand before running hooks). Avoid login-profile execution, check pinned `machine-id` without creating it, use read-only/in-memory query stores and non-creating todo reads, and preserve SQL authorization.
- **I9 (Mac default muscle memory):** `+ New` inside any merged Space or Repo defaults to `This Mac` when eligible; remote-only groups require a choice among multiple online hosts and disable creation if none are online. Re-resolve Space/repo at submit; never silently retarget a draft on connectivity change.

## 2. Explicit state machines

### 2.1 Endpoint connection, refusal & recovery

Each configured target has a stable config-side `EndpointKey` before pinning (fixing unaddressable `NoCcm` first-connect failures); pinned `machine_id` keys verified data. One connection owner per endpoint tracks monotonic `attempt_gen` and distinguishes `FocusProbe` (connected only), `WakeProbe` (connected/offline/auth), and `ExplicitRetry` (all non-connected states including `Refused`).

```mermaid
stateDiagram-v2
    [*] --> Connecting : start / enable
    Connecting --> Connected : Welcome verified (id pinned/matched)
    Connecting --> Reconnecting : transient error / EOF
    Connecting --> Refused : Incompatible | IdentityMismatch | HostKey | NoCcm
    Connecting --> AuthFailed : SSH auth error
    Connected --> Probing : FocusProbe / WakeProbe / ping
    Probing --> Connected : Pong <=3s
    Probing --> Reconnecting : timeout / EOF / write error
    Connected --> Reconnecting : EOF / write error
    Reconnecting --> Connected : backoff connect ok
    Reconnecting --> Offline : down > GRACE_MS (20s)
    Reconnecting --> Refused : refusal error
    Reconnecting --> AuthFailed : SSH auth error
    Offline --> Connected : backoff ok (<=15s jitter)
    Offline --> Connecting : ExplicitRetry / WakeProbe
    AuthFailed --> Connecting : ExplicitRetry / WakeProbe (no tight loop)
    Refused --> Connecting : ExplicitRetry (except unfixed Identity/HostKey) / Upgrade ok
    Connected --> Upgrading : Upgrade (keeps link if download fails)
    Offline --> Upgrading : Upgrade
    Refused --> Upgrading : Upgrade (NoCcm / Incompatible)
    Upgrading --> Connecting : handoff ok (clear refusal, new attempt_gen)
    Upgrading --> Refused : failed (NoCcm / Incompatible)
    Upgrading --> Offline : failed (transient)
```

Every state transitions to terminal cancellation on `Disable`, `Remove`, or `Quit`; late callbacks from superseded `attempt_gen` or during `Upgrading` are discarded. Tag queued events with `(conn_gen, clock_offset)` so old snapshots never drain against a newer link.

### 2.2 Guarded remote upgrade & hot-swap (`ccm machine upgrade` & UI button)

1. **Pre-flight (before any write):** Verify SSH target, probe OS/arch/glibc/loader, check remote `machine-id` matches pinned target (missing/mismatched pin requires explicit setup), acquire host upgrade lock, inspect socket owner, unit/slice limits, live host count, and whether daemon supports `Request::Reload`. Never infer legacy from a reload refusal/timeout/EOF. If a legacy daemon has >0 live hosts (cannot hand off even under `KillMode=process`), abort before writing and instruct supervised restart when idle.
2. **Release lookup & verification:** Embed canonical 40-char `git_rev` and `dirty` flag in both Mac app and CLI via `build.rs` (invalidated on `.git/HEAD` + ref). CI publishes immutable per-SHA Linux assets (`x86_64` on `ubuntu-22.04`, `aarch64` on `ubuntu-22.04-arm`, `SHA256SUMS`) only after **both** macOS and Linux checks pass on that commit, then serially advances `main-latest`. Upgrade targets the exact running app `git_rev` (surfacing `pending`/`failed`/`canceled`/`dirty`/`diverged` explicitly; never substituting `latest` or comparing commit time for ancestry).
3. **Atomic stage & handoff:** Reconcile interrupted staging, download + verify sha256 into unique temp file in `~/.local/bin/`, smoke-run `--version`, preserve existing binary/unit/slice limits (`KillMode=process`, never resetting omitted memory limits to infinity), atomically install `~/.local/bin/ccm`, update service unit if installed, then reload (`Request::Reload` verifying individual shim sockets — fix `93569c` — or verified-idle legacy restart). Roll back prior binary/unit on pre-handoff failure; after uncertain handoff inspect running owner before any rollback.
4. **Verify & hygiene:** Reconnect and verify fresh `(machine_id, git_rev, exe_path, service_owner, adoption)`. Update `ssh.rs` probe precedence to `ccm_path` → `~/.local/bin/ccm` → `~/.cargo/bin/ccm` → `PATH`; keep custom `ccm_path` or `~/.cargo/bin/ccm` unless explicitly authorized to clear/uninstall.

## 3. Protocol, daemon & Linux environment

- **Permission split:** Keep `Attach.local_preferences` strictly for `Local` (`SaveDevice`, `PinMachine`, `ReadAttachment`). Add explicit per-feature desktop opt-in (`remote_projects`, `remote_todos`, `remote_automations`, `health`) negotiated per connection alongside daemon capabilities; strip `SessionRow.automation` only when `!works_automations()`.
- **`Welcome` & `Event::Health`:** Add `#[serde(default)]` fields to `Welcome`: `version`, `git_rev`, `dirty`, `target_triple`, `exe_path` (captured at startup to avoid Linux `(deleted)`). Add `Event::Health(MachineHealth)` (`service_installed`, `service_owns_socket`, `linger_enabled`, `kill_mode`, `login_env_active`, `timezone`, `scheduler_state`, per-provider `{provider, status: Ready|Missing|Checking|Unknown|Stale|ProbeFailed(redacted), binary_path, cli_version, probe_gen}`) and `Command::ReprobeProviders` (re-probes on binary-path change too; includes `claude`; off the connection loop).
- **Bridge & Linux startup:** Fix bridge starter (`live/mod.rs`) where serialized `--config` overrides `--login-env`: set the serialized desktop/login flag and prepend the selected `ccm` binary dir after login resolution on both bridge and service paths. Audit and align resolved provider roots (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, OpenCode) across daemon, hooks, workers, and CLI.

## 4. Identity, grouping & desktop UI

- **Composite keys:** Migrate all UI and routing state off bare IDs: `SessionKey` (`bb7944` + read marks, bulk delete, restored hosts, `workers.rs` incl. missing-parent groups, `route.rs` admitting `TodoResult`/`AutomationLog`, scoped `AttachmentRead`/preview/settings/Zed errors), `WorkspaceKey`, `RepoKey`, `SpaceKey`, `TodoKey`, `AutomationKey`, `MachineFolder`, and per-machine `Composer`/`Meta`/`Stash` docs (bind creation, attachments, tags, session, first-send to one immutable target; switching target restores its draft intact; replace `lazy.rs` local FS check with daemon clone state). Migrate all three persistence codecs (`pick.rs`, `windows/codec.rs`, `windows/todos.rs`), preserving legacy `Local` meanings and unresolved remote refs; legacy deep links/notifications stay `Local`, remote opens use pinned keys.
- **Transitive URL grouping (project picker):** Resolve harness repo IDs via each registry's repo table; merge Spaces by matching harness identity and Repos within matched Spaces by host-scoped `github_id` first, accepting URL-only matches only when unambiguous (normalize GitHub URLs, preserve case/nondefault ports elsewhere, leave unknown SSH aliases separate, strip credentials). Unmatched remote Spaces/Repos show `· <machine>`; remote workspaces show `· <machine>` and open worktrees in Zed via `ssh://<target>/<path>` (`MachineFolder`). Sidebar stays flat and status-tiered (`repo · workspace · <machine>`).
- **Unified Todos & Automations:** Per-machine stores in one view. Enforce same-store constraints on todo parents, blockers, actors, claims, moves, archive resolution, attachments, Undo receipts (rechecked on reconnect), and disable mixed-store batches. For Automations, shift timestamps (`next_ms`, `last_success_ms`, `RunView.*`, `AttemptView.*`) once per remote, keep durations/slot IDs unshifted, display per-schedule timezone (host zone only for local-time schedules), show cached read-only offline state, and suppress mutating `Open`/seen-mark actions when focusing an offline run.
- **Settings → Sessions & Machine Health:** Add segmented `This Mac | <remote>` selector in Settings → Sessions only when `data.has_remotes()`, resetting drafts on switch, binding blur-saves to `(machine, rev)`, preserving unknown fields on skew, and sending `SaveSessions` only. Add **Settings → Machines** (cards per endpoint: link/RTT, `git_rev`/stale/Upgrade/Retry, service/linger/`KillMode`, per-provider health + Reprobe) and an attention-only sidebar footer bar (`views/update.rs` style) shown only when an enabled remote needs attention.
- **Global Find honesty:** Record matching configured targets before ID/link filtering (including unpinned targets, timeouts, link loss, rejections); never let a remote failure turn local hits into `FindRefused`; show omitted machines in the Find footer.

## 5. Read-only CLI `--machine`

Fixed SSH command invokes `ccm _read-v1` (pinned `machine-id` checked without creating it) with a closed typed JSON request on stdin (preserving target validation, `--`, and path quoting; rejecting recursive `--machine`, bare `-w`/`--workspace`, missing automation refs, and unmapped local flags like `--session-file`). Allowlist: `session ls|info|outline|read|show|find|tree|files|commands|prompts|chunks`, `sessions list|find|prompts|sql|report` (incl. `report failures`, `find --jsonl`), `workspace ls|get <ref>`, `todo ls|show <ref>|ready`, `automation ls|get <ref>|runs <ref>|logs <ref>|next <ref>`. Reserve/disambiguate `all` (`--machine all` allowed only for list-shaped verbs, uniform per-host envelope `{machine_id, label, result|error}` with per-host pagination, bounded streaming, 15 s timeout cleanup; reject ambiguous `--ids`/cursors). Capture `-o <file>` locally while preserving unlimited file-output defaults; generate continuation hints in the formatter so transcript text stays exact; fail explicitly offline.

## 6. Incremental milestones & verification

Gates on every milestone: `make test`, `make perf` (add offline + busy-remote perf case and allocation/quit checks), `make test-live` where applicable, headless UI snapshots (`I1`–`I9`), and isolated live verification against `omarchy` without disturbing the active Mac app.

| Milestone | Scope | Exit criteria |
|---|---|---|
| **M0: Green CI & `omarchy` baseline** | Fix `cli-linux` (`copies.rs` sort, OpenCode guard `Killed` stderr) and triage macOS CI failures; clean 4 `mise` dirs on `omarchy`; pin/pin-version CLIs; install pinned `ccm` at `~/.local/bin/ccm` with `KillMode=process` and verified-idle legacy restart; test & fix `agy` auth under systemd after logout; add Linux-safe agent sync in `dotfiles` (never run macOS `install.sh`); preserve old `~/my/Dev/Personal` links while registering `Personal` Space. | Green CI (macOS + Linux); `omarchy` healthy (`claude`, `codex`, `agy`, `KillMode=process`, linger on) with verified live turn from Mac app. |
| **M1: Isolation & reliability** | §2.1 connection/refusal state machine (`EndpointKey`, distinct probes, working Retry); bounded `⌘Q` (**I6**); bridge config/login-env + `PATH` fix; `93569c` shim checks; `SessionKey` migration (`bb7944`+) + per-sender admission (**I2**) + per-machine composer/meta/stash + non-replayed `NewSession`; Find partial-result honesty. | Byte-identical 0-remote snapshots (**I1**); **I2** & **I6** property tests pass; Retry after simulated refusal works without restart. |
| **M2: Health, Linux CI releases & settings UI** | `build.rs` full `git_rev`/`dirty` + `Welcome` + `Event::Health` + `ReprobeProviders`; immutable per-SHA Linux CI releases (`x86_64`/`aarch64`) + serialized `main-latest`; guarded `ccm machine upgrade` (§2.2); Settings → Machines, attention footer, Settings → Sessions machine switcher. | **I1** holds; upgrade hot-swaps an isolated Linux daemon preserving a live session; remote settings save + reprobe verified on `omarchy`. |
| **M3: Remote workspaces, Spaces & repos** | Split `Attach` grants (`remote_projects`); per-machine `ProjectsDoc` + `WorkspaceKey`/`RepoKey`/`SpaceKey`/`MachineFolder` (**I3**); extended offline cache (**I5**); transitive URL grouping + `+ New` Mac default (**I9**); remote workspace CRUD + Zed `ssh://` worktrees; offline write disabling (**I4**). | Create, work in, open in Zed, and archive a real `omarchy` workspace from the unified list; offline restart preserves names/grouping (**I5**). |
| **M4: Remote todos & automations** | `remote_todos` & `remote_automations` capabilities; per-machine `TodosDoc`/`AutomationsDoc` + `TodoKey`/`AutomationKey`; same-store todo edges/Undo; clock-shifted, timezone-labeled automations + offline read-only cache + suppressed offline `Open`/seen-mark. | Manage `omarchy` workspace todos from Mac app; run a scheduled `omarchy` automation with Mac disconnected and inspect runs/logs on reconnect. |
| **M5: Read-only CLI `--machine` & VM bootstrap** | `ccm _read-v1` framed SSH read-only contract (**I8**) + `--machine <target\|all>`; fresh Linux VM bootstrap checklist/helper + KB note. | Read `omarchy` sessions/workspaces/todos/automations from Mac CLI (`--machine omarchy` and `all`); filesystem-unchanged & write-denial tests pass (**I8**). |
