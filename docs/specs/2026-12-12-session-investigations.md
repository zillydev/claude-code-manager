# Session investigations

Agents need to recover a decision, compare work across a stable set of sessions and inspect evidence behind a count. The session reader provides one scope, a read-only store and addresses that open in `ccm session show`.

## Selection and output

- `find --conversation` restricts matches to conversation prose, ranks user matches first and retains visible authorship. Ordinary search includes tool calls and results.
- `list` and `find --ids` emit full session IDs, one per line. `--session-file` accepts those IDs alongside explicit session flags. Empty files fail closed. `--exclude-session` removes a session across the scope.
- `--limit` bounds entries. Text pages resume with explicit size and filters. JSON and JSONL rows remain machine-readable with diagnostics on stderr. The agent guidance uses a 1,500 token budget.
- `schema <view> ...` shows just the requested columns and relevant joins. SQL errors point to nearby column names and views. Duplicate JSON labels require explicit aliases.

## Investigations

- `compare` reports parent and child metrics separately, with model, effort, elapsed reply time, usage and prompt context.
- `report commands` groups commands by program or provider with failure counts, duration coverage, percentiles and example addresses. Duration belongs to the entire tool call including any pipeline.
- `retro` combines ranked failure, stop, question, repeated prompt, timing and delegation evidence with drill-down commands. Each section has a small share of the output budget.
- Optional tree searches and failure reports open the children of the scoped parents. Inherited work is left with its owner. Child addresses identify the documents that contributed evidence.
- `check --dir` checks each JSONL reader file and reports counts. Verified output contains exact matches and uniquely corrected addresses. Batch evidence retrieval uses existing session addresses.

## Verification

Exercise the CLI against synthetic provider fixtures and a separate on-disk cache of real sessions. Check masked failures, duplicate and missing IDs, cursor replay, child addresses, SQL errors, empty scopes, mixed providers and broken citations. The real examples are in the design target under `screenshots/session-workflows/`.
