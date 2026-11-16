# claude-manager

## Definition of done

Before handing a change to the user for verification:

1. `make lint` (`proj check` and clippy), `cargo test` and `bash scripts/tests/guided_test.sh` (all run by `make test`) and, for frontend changes, `npm --prefix crates/app/frontend test` and `(cd crates/app/frontend && npx tsc --noEmit)`.
2. For anything the UI shows, use the `verify-ui` skill: exercise the change in the hidden agent app (`scripts/agent-app.sh`, `scripts/ui`), look at the screenshots, check `scripts/ui logs`, and fix what you find. Save that walk as a proof in `scripts/proofs/` (the skill's "Proofs") and run `make proofs`: every proof must pass.
3. Report what you exercised, the proofs you added and the `make proofs` result, and attach the final screenshot paths; list only what the agent app cannot check.
4. Hand off to the user in the guided dev window per the `verify-ui` skill ("Hand off to the user"): sandbox, prepared sessions, one step per message. Skip it for backend-only changes; for real-data-only changes give plain `make dev` steps instead.

Never run `make dev` or `make dev-guided`, or otherwise launch the user's own window; the `CM_AGENT` copy is the only instance you start.

## Checks

- When you correct an agent's mistake here, or the user corrects yours, make it a check before you make it a sentence: a `[[rule]]` in `checks.toml`, a clippy lint or a test, with a message that names the root-cause fix. Prose in this file is for what needs judgment.
- `.checks-baseline.json` is the ratchet: the timers already in the frontend pass, a new one fails. After removing some, `proj check --update` locks the lower count in. Never raise it to make a check pass.
- A delay that is itself the requirement (a "Copied" flash, a debounce) goes through `crates/app/frontend/src/lib/time.ts`; anything else waiting on a timer is fixing the wrong thing.
