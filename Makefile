.PHONY: help lint test test-client test-live perf app install claude-version print clean cli-rune-free
.PHONY: test-client-live perf-client build-client-app install-client-app

# Bare `make`, and `make -p` run to read the database, only list the targets, whatever order the rules are in.
.DEFAULT_GOAL := help

help:
	@echo 'usage: make <target>'
	@printf '  %-19s %s\n' \
	  help 'this list' \
	  lint 'scripts/check against the ratchet, then clippy on the shared crates' \
	  test "make lint, the shared crates' and scripts' tests, then make test-client" \
	  cli-rune-free 'the ccm CLI resolves no rune package (part of make test)' \
	  test-client "the app's scripts/check, fmt, clippy, offline tests and script tests" \
	  test-live "the app's and the session daemon's live tests on the installed claude, agy and codex, each in its own sandbox (real model turns)" \
	  perf "the app's scroll, streaming, find and phys_footprint gates, under the heavy-test lock" \
	  app 'client/build/Claude Code Manager.app: the release app, checked and signed ad hoc, never launched' \
	  install 'make app, then install it into /Applications (user terminal, or via scripts/land.sh on merge)' \
	  claude-version 'the upgrade gate: sdk-wire.txt and the current recordings match the installed claude' \
	  own-targets 'clean target dirs another checkout built (part of every test target)' \
	  print 'list sessions through the CLI' \
	  clean 'remove build output' \
	  test-client-live 'make test-live' \
	  perf-client 'make perf' \
	  build-client-app 'make app' \
	  install-client-app 'make install'

# Run labeled jobs in parallel (each leading its own process group so signals tear down child trees cleanly), capturing
# each log to a temp dir, printing outputs in order, and failing if any job failed.
define PAR_INIT
tmp=$$(mktemp -d); \
pids=""; names=""; fail=0; \
stop() { for p in $$pids; do kill -TERM -- -"$$p" "$$p" 2>/dev/null || true; done; wait 2>/dev/null || true; }; \
trap 'rc=$$?; rm -rf "$$tmp"; exit $$rc' EXIT; \
trap 'stop; exit 130' INT; \
trap 'stop; exit 143' TERM; \
run() { n="$$1"; shift; perl -e 'setpgrp(0, 0) or die $$!; exec @ARGV' sh -c "$$1" >"$$tmp/$$n.log" 2>&1 </dev/null & pids="$$pids $$!"; names="$$names $$n"; }
endef

define PAR_WAIT
i=1; \
for p in $$pids; do \
	n=$$(printf '%s\n' $$names | sed -n "$${i}p"); \
	if wait "$$p"; then \
		printf '=== %s ===\n' "$$n"; \
		cat "$$tmp/$$n.log"; \
	else \
		printf '=== FAILED: %s ===\n' "$$n" >&2; \
		cat "$$tmp/$$n.log" >&2; \
		fail=1; \
	fi; \
	i=$$((i + 1)); \
done; \
exit "$$fail"
endef

# Shared body for `cli-rune-free` (no single quotes so `test` can pass it to `run` without invoking `$(MAKE)`).
define CLI_RUNE_FREE
tree=$$(cargo tree -p claude-code-manager-cli -e normal,build --target all --prefix none --format={p} --locked) || exit 1; \
rune=$$(printf "%s\n" "$$tree" | sed -n "s/^\(rune[^ ]*\).*/\1/p" | sort -u); \
if [ -n "$$rune" ]; then echo "claude-code-manager-cli resolves Rune ($$(echo $$rune)): keep the reach into client/ to crates/orch over ccm-core and ccm-domain" >&2; exit 1; fi; \
echo "cli-rune-free: claude-code-manager-cli resolves no rune package"
endef

# Cleans what another checkout built in a cloned or moved target dir, whose tests would otherwise run here.
.PHONY: own-targets
lint test-client test-live _perf print: own-targets
own-targets:
	@scripts/own-target.sh .
	@scripts/own-target.sh client

# checks.toml rules against the ratchet baseline (scripts/check), then clippy, which also refuses a
# lock held through a whole match or if-let: the guard of a scrutinee lives until the block ends.
lint:
	python3 -B scripts/check
	cargo clippy --workspace --all-targets -- -D warnings -W clippy::significant_drop_in_scrutinee

# Every offline gate: the shared crates (crates/) and the scripts' own tests, then the app's.
test: lint
	cargo build -p claude-code-manager-cli --bin ccm --locked
	CCM_SHIM_TEST_EXE="$(CURDIR)/target/debug/ccm" cargo test
	@$(PAR_INIT); \
	run cli-rune-free '$(CLI_RUNE_FREE)'; \
	run fidelity 'bash scripts/tests/fidelity_test.sh'; \
	run real-claude 'bash scripts/tests/real_claude_test.sh'; \
	run real-agy 'bash scripts/tests/real_agy_test.sh'; \
	run spec-hygiene 'bash scripts/tests/spec_hygiene_test.sh'; \
	run file-size 'bash scripts/tests/file_size_test.sh'; \
	run test-lock 'bash scripts/tests/test_lock_test.sh'; \
	run own-target 'bash scripts/tests/own_target_test.sh'; \
	run land 'bash scripts/tests/land_test.sh'; \
	run make-help 'bash scripts/tests/make_help_test.sh'; \
	run check-test 'python3 -B scripts/tests/check_test.py'; \
	run sdk-wire 'scripts/sdk-wire.sh --structure'; \
	$(PAR_WAIT)
	@scripts/sdk-wire.sh --check || echo "warning: make claude-version fails; the current recordings are not from the installed claude"
	@+$(MAKE) --no-print-directory test-client SKIP_CHECK=1

# Installing claude-code-manager-cli (`cargo install`, by git or path) must build `ccm` with no Rune: its one way into
# client/ is crates/orch, to the Rune-free ccm-core and ccm-domain (client/scripts/check-structure.sh holds that edge).
cli-rune-free:
	@$(CLI_RUNE_FREE)

# The upgrade gate: fails when sdk-wire.txt or a current recording (claude-wire/corpus.txt) is for another claude than
# the installed one, or a current recording or its recipe is missing; historical recordings stay as recorded.
claude-version:
	scripts/sdk-wire.sh --check

# The timed targets run their _<target> body under this Mac's one heavy-test lock (scripts/test-lock.sh), since perf's
# frame-time gates move under load.
HEAVY = scripts/test-lock.sh --label "make $@" $(MAKE) --no-print-directory _$@

# Keep offline client tests on macOS utility QoS (lower-power cores, no boosted Super-core wattage or disk I/O throttle).
COOL := $(shell command -v taskpolicy >/dev/null 2>&1 && echo 'taskpolicy -c utility')

# The app (client/), outside the heavy-test lock since nothing here is timed, so sibling worktrees test at once:
# static checks run in parallel, each client package set (and the ccm helper) precompiles under its exact feature set
# so nothing recompiles under .cargo-lock during the parallel wave, then the crate suites, headless app walks and script
# tests run concurrently with bounded thread budgets.
test-client:
	@$(PAR_INIT); \
	if [ -z "$(SKIP_CHECK)" ]; then run check 'python3 -B scripts/check'; fi; \
	run fmt 'cd client && cargo fmt --check'; \
	run clippy 'cd client && $(COOL) cargo clippy --workspace --all-targets --locked -- -D warnings'; \
	$(PAR_WAIT)
	cd client && $(COOL) cargo test -p ccm-domain -p ccm-ui --locked --no-run
	cd client && $(COOL) cargo test -p ccm-core --locked --no-run
	cd client && $(COOL) cargo test -p ccm-app --locked --no-run
	$(COOL) cargo build -p claude-code-manager-cli --bin ccm --locked
	@$(PAR_INIT); \
	run ccm-ui 'cd client && $(COOL) cargo test -p ccm-domain -p ccm-ui --locked -- --test-threads=6'; \
	run ccm-core 'cd client && $(COOL) cargo test -p ccm-core --locked -- --test-threads=4'; \
	run app-tests 'client/scripts/app-tests.sh -- --test-threads=4'; \
	run check-structure 'bash client/scripts/tests/check_structure_test.sh'; \
	run app-tests-script 'bash client/scripts/tests/app_tests_test.sh'; \
	run live-tests-script 'bash client/scripts/tests/live_tests_test.sh'; \
	run bundle-app-script 'bash client/scripts/tests/bundle_app_test.sh'; \
	run install-app-script 'bash client/scripts/tests/install_app_test.sh'; \
	$(PAR_WAIT)

# The live tests (client/scripts/live-tests.sh): ccm-core's integration tests and ccm-app's live walks on the installed
# claude, agy and codex at once, each test in a sandbox of its own, so sibling worktrees run them at once too; the largest cargo
# `finished in` must stay under the budget. Real model turns, so never part of `test`.
# Then crates/orch's live tests (scripts/orch-live.sh): `ran` fails the run when one named here did not run.
LIVE_BUDGET_S := 45
ORCH_LIVE := claude_session_lifecycle agy_session_lifecycle codex_session_lifecycle claude_workspace_guidance agy_workspace_guidance guidance::payload::agy_full_startup_and_guard codex_workspace_guidance claude_automation_reload agy_automation_reload codex_automation_reload
test-live:
	client/scripts/live-tests.sh --budget $(LIVE_BUDGET_S)
	@$(call ran,scripts/orch-live.sh,$(ORCH_LIVE))

# The perf gates one test at a time, since load moves p90; never --workspace with --ignored, which runs the live tests.
# The memory gate gets its own process, so the other gates' allocator high-water mark is not its baseline.
PERF_GATES := scroll::a_fast_scroll_down_a_two_thousand_turn_session_stays_under_8ms_p90 \
	stream::streaming_deltas_land_the_frame_they_arrive_within_the_p90_gates \
	find::global_find_answers_under_50ms_p90 \
	find::in_session_find_searches_under_50ms_and_steps_under_10ms_p90
PERF_MEMORY := memory::a_second_window_and_five_open_close_cycles_keep_phys_footprint_bounded
PERF_FOOTPRINT := footprint::a_long_session_walk_keeps_its_phys_footprint_bounded
# $(call ran,COMMAND,TESTS): libtest exits 0 on `running 0 tests` and skips an un-ignored test under --ignored, so a
# renamed gate or a dropped #[ignore] fails here rather than passing unrun.
ran = out=$$($(1) 2>&1); status=$$?; printf '%s\n' "$$out"; [ $$status -eq 0 ] || exit $$status; \
	for t in $(2); do case "$$out" in *"test $$t ... ok"*) ;; *) echo "make $@: $$t did not run; update its name in the Makefile" >&2; exit 1;; esac; done
perf:
	@+$(HEAVY)
_perf:
	cd client && cargo test -p ccm-ui --test perf --locked --no-run
	@$(call ran,cd client && cargo test -p ccm-ui --test perf --locked -- --ignored --test-threads=1 --show-output --skip $(PERF_MEMORY),$(PERF_GATES))
	@$(call ran,cd client && cargo test -p ccm-ui --test perf --locked -- --ignored --exact $(PERF_MEMORY) --show-output,$(PERF_MEMORY))
	@$(call ran,client/scripts/app-tests.sh $(PERF_FOOTPRINT) -- --ignored --exact --show-output,$(PERF_FOOTPRINT))

# The app as client/build/Claude Code Manager.app (client/scripts/bundle-app.sh), bundle id
# dev.zilly.claude-code-manager, with the quit path, the release binary's headless refusal and the signature checked.
# Nothing here launches it.
app:
	client/scripts/bundle-app.sh

# make app, then /Applications/Claude Code Manager.app (client/scripts/install-app.sh); agents only run it via
# scripts/land.sh on merge (CCM_ALLOW_AGENT_INSTALL=1).
install:
	client/scripts/install-app.sh

# The names the client's scripts, docs and habits use.
test-client-live: test-live
perf-client: perf
build-client-app: app
install-client-app: install

# Print session list (quick smoke test of the CLI, core and the cross-session store)
print:
	cargo run -p claude-code-manager-cli -- sessions list

clean:
	cargo clean
	cd client && cargo clean
