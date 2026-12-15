# ccm

`ccm` reads [Claude Code](https://claude.com/claude-code), [Antigravity CLI](https://antigravity.google) (`agy`) and Codex CLI sessions without loading their files, asks questions across all of them, and spawns and steers live ones. It runs on macOS and Linux and needs neither the Claude Code Manager app nor its UI toolkit.

## Install

With [Rust](https://rustup.rs) installed:

```bash
cargo install --git https://github.com/zillydev/claude-code-manager --locked claude-code-manager-cli
```

That puts one binary, `ccm`, in `~/.cargo/bin`; the trailing package name picks it out of the repo's other binaries (the app's), which cargo otherwise refuses to choose between. From a checkout, `cargo install --path crates/cli --locked` builds the same one. `ccm --version` prints the version installed.

Agents drive `ccm` through two skills that ship in the same repo:

```bash
npx skills add zillydev/claude-code-manager                        # session-read and session-run
npx skills add zillydev/claude-code-manager --skill session-read   # or just one
```

## Where it reads

| CLI | Default root | Override |
| --- | --- | --- |
| Claude Code | `~/.claude` (`$CLAUDE_CONFIG_DIR`) | `--root` |
| Antigravity CLI | `~/.gemini/antigravity-cli` (`$CCM_AGY_ROOT`, `$CCM_AGY_HOME`) | `--agy-root` |
| Codex CLI | `~/.codex` (`$CODEX_HOME`) | `--codex-root` |

A root flag (`--root`, `--agy-root`, `--codex-root`, before the subcommand) leaves out every other CLI unless that CLI's environment variable is set. With no flag, all three are read from their defaults. The `session` reading commands and `sessions` never write to a session file.

## Read one session: `ccm session`

A session is named by its id, a unique prefix of 4+ characters, or its file's path. A turn is its number or a message-id prefix, and a tool call is `<turn>.<k>`. Every command stops at a token budget (default 6K, `--budget`) and prints the command that continues; `-o <file>` writes everything.

```bash
ccm session info <session-id>              # how big it is, and which command to read it with
ccm session outline <session-id>           # one entry per prompt and per reply
ccm session read <session-id> --from 12 --to 18 --detail calls
ccm session find <session-id> 'E0308'      # search prose, tool inputs and tool results
ccm session show <session-id> 8fa93966.4   # one tool call's whole input and result
ccm session files <session-id>             # files read, edited or written
ccm session commands <session-id> --failed # shell commands that failed
ccm session chunks <session-id> --target 20000
```

## Ask across sessions: `ccm sessions`

`ccm sessions` keeps turns, tool calls and harness events in a local SQLite cache (`~/Library/Caches/claude-code-manager` on macOS, `~/.cache/claude-code-manager` on Linux; `--cache-dir` or `$CLAUDE_CODE_MANAGER_CACHE_DIR` moves it), reads only changed sessions, and counts copied fork or resume turns once.

```bash
ccm sessions list --project my-repo --since 30d
ccm sessions find 'force-push' --since 90d
ccm sessions prompts --after-interrupt
ccm sessions report failures --provider agy
ccm sessions retro --project my-repo --since 14d --budget 1500
ccm sessions sql "select provider, program, count(*) n from commands group by 1, 2 order by n desc limit 10"
```

`ccm sessions schema` prints the views a query can read, `ccm sessions report` lists the saved queries, and `ccm sessions cache --drop` removes the cache.

## Run live sessions

The live verbs start the installed `claude`, `agy` or `codex` headless, behind one per-user daemon (`ccm _daemon`) that the first verb starts over a Unix socket and that exits a minute after its last session. The sessions they write are ordinary ones, so `ccm session read` and `ccm sessions` read them like any other.

```bash
ID=$(ccm session spawn --provider claude --model opus --cwd /abs/path 'Fix the failing test')
ccm session wait "$ID"          # 0 turn ended, 2 it asks, 3 it failed, 124 quiet or --timeout
ccm session answer "$ID" "$REQUEST" 1   # $REQUEST: the request id wait printed
ccm session send "$ID" 'Now add a regression test'
ccm session watch "$ID"         # follow its tool calls and replies
ccm session stop "$ID"          # interrupt the running turn
ccm session ls                  # every session the daemon knows
ccm session close "$ID"         # end its host; files are never deleted
```

`$CCM_ORCH_RUNTIME_DIR` moves the daemon's socket (default: `ccm-<uid>` in the temp dir).
