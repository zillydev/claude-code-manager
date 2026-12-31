# Automations

One workspace is one automation: `automation.toml` and its script (`run.py` or `run.sh`) in the workspace root, and what it remembers between runs in `state/`. If `ccm automation get` says this workspace is not an automation, create one with `ccm automation init` and move the script there.

## Set up or change

1. Write the script and `automation.toml`, then run `ccm automation validate`. It names a bad key and its line, or prints the schedule in words with the next three slots.
2. `ccm automation apply` saves `automation.toml` and leaves the schedule on or off as it was, so a new automation stays paused. If it is already on, run `ccm automation pause` before you edit: later runs pick up script edits at once and settings at the next `apply`.
3. Start a trial with `ccm automation run`, which works while paused and prints the run ID. Read `ccm automation logs <run-id>`, and the outcome in `ccm automation runs`.
4. **Ask before `ccm automation enable`.** Show the user the schedule and the trial's result, and enable only after they confirm, also when resuming a paused one.

```toml
command = ["python3", "run.py"] # runs in the workspace root, without a shell

[[schedule]]                    # repeatable; none means manual runs only
cron = "0 9 * * 1-5"            # 5 fields
name = "morning"                # optional; the script reads it as $CCM_AUTOMATION_SLOT
timezone = "Asia/Tokyo"         # optional IANA name; the Mac's own by default

[policy]                        # optional; the first seven show the defaults, the last two are off unless set
missed = "latest"               # runs the newest slot lost to sleep; "skip" drops it
overlap = "skip"                # or "cancel_previous"
timeout = "1h"                  # per attempt; paused while a question waits
wake = "full"                   # "any" also runs in brief maintenance wakes
prevent_sleep = true            # no idle sleep while the script runs
retries = 0                     # after a failure
retry_delay = "15m"
max_lateness = "6h"             # drops a missed slot older than this
stale_after = "48h"             # alerts after this long without a success
```

## Script

- **Shared state:** read and update `state/` so a repeated run or a retry, which starts the script again from the top, does not redo work or repeat an alert.
- **Agents:** start one with `ccm session spawn`, wait with `ccm session wait --until-done <id>`, then `ccm session close <id>`. That wait sleeps through questions: the run shows as `waiting`, with its timeout paused, until the user answers. It exits 0 when the agent finished and 3 when it failed, so check it. A plain `wait` exits 2 on a question. An agent left open outlives a successful run.
- **Priority:** a script with heavy disk or CPU work, such as a backup, lowers its own priority with `taskpolicy -b`, `nice -n 10` or `os.nice(10)`. No setting does it.

## Report

`ccm automation report --summary "<one line>" [--quiet | --attention | --failed] [--key <dedupe-key>]` is optional. It works only inside a run, from the script or an agent it started, and finds the run by itself.

- `--attention` is a success the user should look at, `--failed` fails the run, and `--quiet`, the default, needs nobody. The strongest report counts.
- A non-zero exit or a timeout fails the run whatever was reported, so exit 0 after `--attention`.
- Give a finding that can recur a stable `--key`: it alerts once, not on every run.

## Workspace

- Its `AGENTS.md` keeps the sections `ccm automation init` wrote (`## Goal`, `## Schedule & script`, `## State`, `## Links`) in place of `## Context` and `## Status`.
- `ccm workspace link <repo>` lists the automation under the repo it serves, such as a fork it syncs.
- Never edit files in `~/.config/claude-code-manager/automations/`. The commands above do every change.
