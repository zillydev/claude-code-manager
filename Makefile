.PHONY: help dev dev-guided agent agent-stop build app install lint test claude-version proofs smoke-real smoke-real-core print clean

# Bare `make`, and `make -p` run to read the database, only list the targets, whatever order the rules are in.
.DEFAULT_GOAL := help

# Vite dev-server port for `make dev` (Tauri's devUrl is overridden to match).
# Override e.g. `make dev PORT=3000`.
PORT ?= 5173

help:
	@echo 'usage: make <target>'
	@printf '  %-15s %s\n' \
	  help 'this list' \
	  dev 'the app in dev mode, a visible window on your real data (your own terminal only)' \
	  dev-guided 'make dev on the guided sandbox (your own terminal only)' \
	  agent 'start the hidden agent copy (scripts/agent-app.sh start)' \
	  agent-stop 'stop the hidden agent copy (scripts/agent-app.sh stop)' \
	  build 'compile the Rust workspace and the frontend, no bundle' \
	  app 'build the macOS app bundle and dmg' \
	  install 'make app, then install it into /Applications' \
	  lint 'scripts/check against the ratchet, then clippy' \
	  test 'make lint, then every Rust, shell, Python, page and frontend test' \
	  claude-version 'check the SDK wire recordings match the installed claude' \
	  proofs 'replay every scripts/proofs/*.sh on a fresh agent copy' \
	  smoke-real 'the installed claude and agy in the hidden copy (real model turns)' \
	  smoke-real-core "ccm-core's L2 tests against the installed claude and agy on the lanes (real model turns)" \
	  print 'list sessions through the CLI' \
	  clean 'remove build output and node_modules'

# Launch the desktop app in dev mode (scripts/dev.sh). Frontend edits hot-reload
# via Vite HMR. Rust edits never restart the app on their own (a restart steals
# focus and yanks the window onto the active macOS Space): pick them up with
# Develop → Rebuild & Relaunch (⌘⇧R), which builds while the window stays up and
# relaunches only on success, restoring windows and open sessions.
dev:
	PORT=$(PORT) scripts/dev.sh

# `make dev` as a visible window on the guided sandbox (scripts/guided.sh): its own
# Claude login and config dir, with the socket bridge on so scripts/ui --guided can watch.
dev-guided:
	GUIDED=1 scripts/dev.sh

# Hidden copy of the app for a coding agent to drive with scripts/ui: never
# activates, transparent, behind every window, own Vite and config dir.
agent:
	scripts/agent-app.sh start

agent-stop:
	scripts/agent-app.sh stop

# Build everything (Rust workspace + frontend) — a compile/CI check, no bundle.
build:
	npm --prefix crates/app/frontend install
	npm --prefix crates/app/frontend run build
	cargo build --release

APP_NAME := Claude Code Manager.app
APP_BUNDLE := target/release/bundle/macos/$(APP_NAME)

# Build the distributable macOS app: `cargo tauri build` runs the frontend
# production build (beforeBuildCommand), then compiles + bundles the release
# binary into target/release/bundle/ (.app + .dmg). npm install first because
# the before-command only runs `npm run build`, not install.
app:
	npm --prefix crates/app/frontend install
	cd crates/app && cargo tauri build

# Build the app and install it into /Applications so the Dock icon updates.
# ditto replaces the existing copy; a locally-built app carries no quarantine
# attribute, so Gatekeeper won't prompt on launch.
install: app
	rm -rf "/Applications/$(APP_NAME)" "/Applications/claude-code-manager.app"
	ditto "$(APP_BUNDLE)" "/Applications/$(APP_NAME)"
	@echo "Installed $(APP_NAME) -> /Applications (quit + reopen if it was running)"

# checks.toml rules against the ratchet baseline (scripts/check), then clippy, which also refuses a
# lock held through a whole match or if-let: the guard of a scrutinee lives until the block ends.
lint:
	python3 -B scripts/check
	cargo clippy --workspace --all-targets -- -D warnings -W clippy::significant_drop_in_scrutinee

# Run all tests
test: lint
	cargo test
	bash scripts/tests/guided_test.sh
	bash scripts/tests/fake_claude_test.sh
	bash scripts/tests/fidelity_test.sh
	bash scripts/tests/real_claude_test.sh
	bash scripts/tests/real_agy_test.sh
	bash scripts/tests/agent_app_test.sh
	bash scripts/tests/spec_hygiene_test.sh
	bash scripts/tests/file_size_test.sh
	bash scripts/tests/test_lock_test.sh </dev/null
	bash scripts/tests/land_test.sh
	bash scripts/tests/dev_launch_guard_test.sh
	python3 -B scripts/tests/check_test.py
	node --test scripts/ui-page/
	python3 -B -m unittest discover -s scripts/proofs/lib -p '*_test.py'
	npm --prefix crates/app/frontend test
	cd crates/app/frontend && npx tsc --noEmit
	@scripts/sdk-wire.sh --check || echo "warning: make claude-version fails; the recordings are not from the installed claude"

# Fails when sdk-wire.txt, the stand-in or a recording is for another claude than the installed one.
claude-version:
	scripts/sdk-wire.sh --check

# Replay every scripts/proofs/*.sh on a fresh agent copy over its own fixture sandbox.
proofs:
	scripts/prove

# The installed claude and agy in the hidden copy on the agents' lanes (scripts/smoke-real.sh): real model turns,
# so never part of `test` or `proofs`. `scripts/smoke-real.sh claude` or `agy` runs one.
smoke-real:
	scripts/smoke-real.sh

# The Rust client's opt-in real-lane L2 tests (client/scripts/real-lane-tests.sh): RealBackend driving the installed
# claude and agy on the agents' lanes. Real model turns, so never part of `test` or `proofs`.
smoke-real-core:
	client/scripts/real-lane-tests.sh

# Print session list (quick smoke test of the CLI, core and the cross-session store)
print:
	cargo run -p claude-code-manager-cli -- sessions list

clean:
	cargo clean
	rm -rf crates/app/frontend/dist crates/app/frontend/node_modules
