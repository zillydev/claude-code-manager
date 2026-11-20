# Remove the ccm-status plugin — design

## Problem

The `ccm-status` Claude Code plugin (`2026-09-17-precise-status-plugin-design.md`) relays hook events so the sidebar can tell "needs you" from "running" before the session file shows it. Since Claude Code 2.1.295, a session in ccm's terminal reports its own state through `OSC 7501` (`41b8b4a`), and that report outranks the hooks for every hosted session. On the user's machine every interactive session runs in ccm's terminal, so the hooks decide nothing there, and the plugin costs:

- **It breaks `CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS`.** Any registered `PermissionRequest` hook cancels the variable (kb `reference/claude-code-skip-dangerous-rm-var.md`); `relay.py` reads the claude process's launch env through `sysctl` to undo that.
- **Updates never reach installed copies.** Claude Code runs the plugin from its versioned cache, not the bundle, and nothing refreshes it (2026-11-18: the user's sessions still ran `1.0.0` beside a bundled `1.1.0`).
- **Setup to keep alive:** Apple's developer tools for `/usr/bin/python3`, re-pointing the marketplace when the app moves, install at launch, a Settings toggle and a sidebar notice, a backend-owned config choice, and the hook region of the status machine with its rules.

## Decisions

- **Hosted sessions** keep exact status from the `OSC 7501` report, and the PTY busy meter with Esc for an older `claude`.
- **Sessions outside ccm's terminal** (another terminal, Zed's agent panel, `claude -p`) are read from their session file alone. The one thing lost: a question, plan or permission card that hasn't been answered yet reads as running, because the file records it only once answered.
- **The state machine drops its hook region:** `Input::Hook`, `HookSignal`, `Hook`, `HookPhase`, `SessionState::hook` and the rank-4 rule. Its spec is rewritten to three sources.
- **No cleanup in the app.** ccm has one user, so the plugin, its marketplace and the leftover files are removed by hand once (`claude plugin uninstall ccm-status@claude-code-manager`, `claude plugin marketplace remove claude-code-manager`, then delete `hook-events.ndjson` and `claude-hook-relay.py` from the config dir). Measured with Claude Code 2.1.329 on a scratch `CLAUDE_CONFIG_DIR`: both commands edit `settings.json` and `installed_plugins.json` only and keep `plugins/cache/claude-code-manager/ccm-status/<version>`, so a session started before keeps calling its relay until it restarts (a missing script would exit 2, which Claude Code treats as a block).
- **Config:** `integrations.preciseStatus` goes. Config has no `deny_unknown_fields`, so the key drops out of `config.json` on its next save.

## Testing

- The state machine's property tests and transition table, with hook inputs removed.
- `scripts/proofs/session-status.sh` keeps the running and unread walks; its permission-card walk fed hook events and goes, with the `cards` fixture.
