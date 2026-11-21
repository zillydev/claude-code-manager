---
name: session-harvest
description: Use when the user wants to mine a PAST Claude Code session for reusable artifacts — "what can be reused from session X", "make a skill/kb/script from messages <id>..<id>", "distill/harvest session X", "summarize what we did in session X". Read-only: it never rewrites a session (that's session-surgery). Produces skills, kb entries (runbooks live in the kb), one-off summaries, and scripts for deterministic flows.
---

# Session Harvest

You are mining a finished Claude Code session for knowledge worth keeping, and turning it into durable artifacts: a **skill**, a **kb entry** (the user's runbooks live in the kb), a **summary**, or a **script** for a deterministic flow.

**Read-only guarantee:** this skill only READS sessions (through `ccm session`, the commands the `session-read` skill describes) and WRITES new artifact files. It never rewrites or touches a session file — that's session-surgery's job, not this one. Confirm every file write (destination + one-line intent) before writing.

## Two modes (infer from the request)

- **Targeted** — the user names an artifact type and a span (`from`/`to` message ids) or a whole session: "make a skill from messages A..B", "summarize session X". Produce exactly that.
- **Discovery** — the user gives a session and asks what's reusable: "what can be reused from session X?". Return a **ranked candidate list**; the user picks which to generate.

## The binary

The commands below call `ccm`. If the shell says it is not found, use `claude-code-manager` in its place (the same binary under its long name); if that is missing too, tell the user to run `cargo install --path crates/cli` in a claude-code-manager checkout and stop.

## Navigation: outline → drill down → fan out

A session can be huge. Never read it all raw, and never open the `.jsonl`. The `session-read` skill has the full command set; harvesting uses these:

1. **Size it and map it.**
   ```bash
   ccm session info "$SESSION"
   ccm session outline "$SESSION"
   ```
   The outline has one entry per prompt and one per reply. A reply's entry gives its span of turns (`#308–#327`), its tool tally and size, and its closing text, which is usually the report of what was done. Entries carry the turn's 8-character id. `── segment k/N ──` dividers mark compactions: earlier segments are harvestable too, and a `recap` entry is the summary the compaction wrote, often the densest thing to `show` first. The outline stops at a token budget and prints the command that continues; follow it until you have seen the whole session.

2. **Identify & classify spans.** From the outline, mark contiguous turn ranges that carry reusable value and classify each (rubric below). Record each candidate's first and last turn, by number or id. `ccm session commands "$SESSION"` and `ccm session files "$SESSION"` list what was run and what was touched, which is often the fastest way to see a repeatable procedure.

   **Check whether the distillation already exists first.** Claude Code often auto-writes a project `memory/` file *during* the session, and the user may already keep a kb entry on the topic. Before proposing a **kb** or **summary**, scan the session's project memory dir — `~/.claude/projects/<encoded-cwd>/memory/` — and the user's knowledge base for an entry whose topic overlaps. If one exists, the candidate becomes **"promote/update that"** (sync it into the durable kb), NOT create-new — surface the existing path so you don't silently fork or duplicate the user's own notes.

3. **Drill down** only into the span(s) you will turn into an artifact:
   ```bash
   ccm session read "$SESSION" --from "$FROM" --to "$TO" --detail results -o "$FILE"
   ```
   then Read the file. Inputs and results are capped; anything cut names the `show` command that prints it whole.

4. **Fan out for scale.** If the session is large AND yields several candidates, dispatch one subagent per candidate span: each runs the drill-down for its range and returns a structured draft, so your own context only holds the outline and the aggregated results. Small sessions: do it inline. For a summary of a whole session that does not fit one context, use the `session-digest` workflow as the `session-read` skill describes.

## Classification rubric

**First, rank by reuse — not by drama.** The best candidate is the one the user will reach for *again*, which is usually the **mundane recurring operational mechanics** (how to connect to / tail logs from / deploy / inspect a service) — NOT the impressive one-off diagnostic that happened to crack this particular incident. Before listing a span, ask: *will the user do this again next month?* A clever technique used once is a story, not a skill. Weigh `reuse frequency × time saved` and lead the candidate list with the highest-reuse item.

For each surviving span, pick the type:

- **deterministic, no judgment** (a fixed command sequence that worked) → **script**
- **durable reference knowledge** — gotchas, why-it-works, a flow's shape, how to access/operate a system → **kb**
- **reusable process WITH judgment** — a repeatable way of working that needs decisions → **skill**
- **one-time recap** of this session's outcome → **summary**

Tie-breakers:

- **kb vs skill** — if the value is in *knowing the thing exists* (a fact, a gotcha, an access recipe) → **kb**; if it's in *deciding how to apply it* (judgment, trade-offs, when-to-use) → **skill**.
- **runbook vs case study** — a *recurring* operational procedure → a **kb runbook** ("do this when X"); a *rare / one-off* incident worth remembering but unlikely to recur → at most a **case-study kb** (what happened + why), **never** a triage runbook. Don't write a "when this breaks" playbook for something that breaks once.

A span that is none of these yields no candidate. Don't manufacture artifacts — and don't promote a clever-but-rare technique just because it was hard-won.

## Discovery output

Return a ranked list. For each candidate:

```
N. [type] <proposed title>
   span: <from-uuid> .. <to-uuid>   (seg <k>/<N> · <pre-compaction|active>, turns #x–#y)
   why: <one line — what makes this reusable>
```

Then ask which to generate (e.g. "make 2 and 4"). Generate each chosen one via the matching production path below.

## Producing each artifact type

**skill** — Do NOT hand-roll the format. Invoke a skill-authoring skill when one is installed (such as `skill-creator`) and author the skill from the drilled-down span. Decide destination by judgment and CONFIRM it: `~/.claude/skills/<name>/` for a general/cross-project skill, or `<repo>/skills/<name>/` for a claude-code-manager-specific one.

**kb** — Write the entry into the user's knowledge base. If they have a `kb` skill (or equivalent wiki convention), invoke it so the entry lands in the right place, matches the house style, and gets cross-referenced; otherwise ask where notes live. Runbooks are kb entries.

**summary** — Write a dense, handoff-quality recap and RENDER it in chat (don't save unless asked, then save to a path the user gives). Cover, concretely: goal; decisions made and WHY; current state; concrete artifacts verbatim (file paths, names, commands+outcomes, ids, config keys+values, URLs, errors, versions); open threads; immediate next step. Drop verbose tool output and pleasantries. (Same discipline as session-surgery's summary.)

**script** — ONLY for a genuinely deterministic flow (a fixed sequence of commands that ran, no branching/judgment). If the flow needed decisions, recommend a **skill** instead. Write the script (shell/python as fits), make it idempotent where reasonable, propose a path from what it does (repo `scripts/`, `~/.claude`, …) and CONFIRM before writing.

## Confirm before writing & report

Before any file write: show the destination path + a one-line description and get a yes. After: report what was created and where (and, for discovery, the remaining candidate list so the user can ask for more).

## Errors from the binary

- **"no message id matches '...'"** — the id is not in a turn the session shows (a rewound branch, a hidden line, or a typo). Re-read the outline and re-pick.
- **"id prefix '...' matches N turns"** — use more characters of the id, or the turn number.
- **"--from comes after --to"** — the two ends are reversed.
- **"session '...' not found"** — wrong id or path; confirm with the user (or pass the full `.jsonl` path).
