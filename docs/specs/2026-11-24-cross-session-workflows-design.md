# Cross-session workflows — design

## Problem

`2026-11-24-cross-session-queries-design.md` answers what can be counted. A question that needs judgment ("what do my corrections have in common", "why does this keep failing", any pattern a regex cannot name) is answered by reading across sessions, and three things stand in the way:

- **Reading everything is out of reach.** The rendered conversations are about 111M tokens. The user's side is small: 14 days are 1,385 prompts, about 100K tokens with the end of the reply each one answers.
- **Readers misplace evidence.** Two readers given those prompts put 9 of 190 quotes on the wrong turn and 2 on no turn at all.
- **A merge written for one conversation is wrong for many.** `session-digest.js` tells its merging stage that a later chunk supersedes an earlier one and that an item left open may be resolved further on. Both hold inside one session and neither holds across independent ones.

## Status

Only what has been run is settled. A script goes into `skills/session-read/` after its stages have been run end to end on real sessions and the numbers are written here.

| Piece | State |
|---|---|
| `sessions pack` | Built and tested; run on 14 days: results under `sessions pack` |
| `sessions check` | Built and tested; run on the 190 observations: results under `sessions check` |
| Retro, Read stage | Run by hand on 14 days: results under "Retro" |
| Retro: Cluster, Verify, Report | Not run |
| Sweep | Not run |
| Triage | Not run |
| The three scripts | Drafted in `2026-11-24-cross-session-workflows-drafts/` beside this spec, to their designs below; none has been run |

Until a script is in the skill, `across-sessions.md` has the lead do the reading case by hand: pack, one reader per chunk, `check --fix`, merge.

## Decisions

- **Built on the `sessions` commands.** Scope flags, views and addresses are the ones in the queries spec.
- **Planned by the CLI.** `sessions pack` writes the chosen view as reader-sized files and prints the plan; a workflow's readers open their file. The plan cannot drift while sessions grow, and no agent copies ids by hand.
- **Evidence is checked mechanically.** `sessions check` says whether each quote is at its address. A workflow never spends a model on whether a quote exists.
- **Scripts sit beside `session-digest.js`** and are started by `scriptPath`. Models and efforts are set in each script: readers, investigators and verifiers on Sonnet, the merging stages on Opus, whatever the launching session runs at.
- **`session-digest.js` stays** for one session or a range of one, with `ccm session chunks` as its planner and `session info`'s hint pointing at it. The sweep is for many sessions and has its own merge rules.
- **No workflow changes a harness file.** Each writes a report with the change proposed and the evidence under it.
- **Rankings use counts from the tables,** never a model's estimate.

## `sessions pack`

```
ccm sessions pack --view prompts --since 14d --dir <dir> --target 50k
view prompts · 160 sessions · 1,308 prompts · ~124K tok · 3 chunks
not read: 273 subagent transcripts, 7 workflow runs
1/3  <dir>/chunk-01.txt  51 sessions  468 prompts  ~45.1K tok
2/3  <dir>/chunk-02.txt  51 sessions  470 prompts  ~45.2K tok
3/3  <dir>/chunk-03.txt  58 sessions  370 prompts  ~33.8K tok
```

`--view prompts` is what `sessions prompts` prints. `outline` adds each reply's tools, size and closing text, and `read` is the conversation at `--detail`; neither has been run through a workflow. Sessions go oldest first, and a session stays in one chunk unless it alone passes the target; then it is cut between prompts. Chunks aim for equal shares of the whole, at most a tenth over, so the last reader is not left a sliver. `--context`, `--full`, `--grep` and `--after-interrupt` shape the prompts view as they do in `sessions prompts`, and `--detail` sets the read view's. Chunk files of an earlier pack in `<dir>` are replaced. `--json` prints `{view, scope, totals, chunks: [{i, of, file, tokens, sessions, prompts, first, last}]}`.

`pack` prints the size before anything reads it, and the lead picks the cheapest view that can answer. For the last 7 days here: prompts with reply context 66K tokens; the same sessions' prose 0.6M, with call inputs 2.5M, with results 7.3M.

Basis: the sample is the command's output on 2026-11-25, 0.12 s, with reply context at 300 characters and prompts at 600. The prototype's pack of the same 14 days a day earlier, with context at 220 and prompts at 700 and no address line per prompt, was 166 sessions, 1,385 prompts and about 100K tokens in 2 chunks; the Read stage's numbers under "Retro" are from that one.

## `sessions check <file>`

Each line of the file is JSON with `addr` (`<sid> #n` or `<sid> <turn id>`; a `.k` after the turn is dropped) and `quote`. It checks quotes against a turn's text: what the user typed, or the assistant's prose. A quote from a tool result is checked with `session show --grep`.

- **Match:** the quote, with a trailing `…` dropped, is a substring of the turn's text once whitespace is collapsed and case ignored.
- **`ok`:** the quote is at its address.
- **`moved → <addr>`:** it is not, the quote is 20 characters or longer, and exactly one turn within 12 of the address holds it.
- **`ambiguous`:** it is not at its address and several nearby turns hold it, or it is shorter than 20 characters.
- **`missing`:** no turn within 12 holds it, or the address names no turn.

`--fix` rewrites the address of `moved` lines and adds `"check"` to every other line that is not `ok`. It never picks among candidates. A quote is checked wherever its turn is: the scope flags do not apply, and a copied turn counts.

Basis: the command on the 190 observations (2026-11-25, 1.3 s): 178 `ok`, 7 `moved`, 2 `ambiguous`, 3 `missing`. Checked by hand the day before, 179 were at their address, 9 were on a nearby turn with one candidate each, and 2 were not found; the two the command calls ambiguous are an 11-character quote and one that two nearby turns hold. Short quotes repeat: 9 of the 179 also match another turn within 12 ("check new versions" matches six turns of one session), and 19 quotes are under 15 characters.

## Workflows

### `sessions-sweep.js`: a question over many sessions

`args: {plan, question, bin, dir}`, where `plan` is what `sessions pack --json` printed.

- **Read** (one per chunk): reads its file and writes evidence as lines of `{addr, quote, claim}`, then runs `sessions check --fix` on them and returns what is `ok` or `moved`.
- **Answer**: merges the evidence into `<dir>/answer.md`: the answer, how many sessions and which projects each point rests on, the evidence with addresses, and the gaps. Sessions are independent: nothing in one supersedes another, and the same finding in several sessions is a count, not a repeat.

The lead says the view, the chunk count and the tokens before starting. Past eight chunks it narrows the scope or raises the target; chunks are never dropped silently.

### `sessions-retro.js`: what the user had to correct, and what would have prevented it

`args: {plan, reports, harness, bin, dir}`:

- `plan`: a `prompts` pack.
- `reports`: files holding the `stops`, `repeats`, `questions` and `failures` reports for the same scope.
- `harness`: `{global: [paths], projects: {<cwd>: [paths]}}`, the instruction files, skills, hooks and check rules that apply everywhere and in each project of the scope. The lead lists what exists.

Stages:

- **Read** (one per chunk): one line per moment the harness let the user down, `{kind, addr, quote, agent_did, needs_context}`. `kind` is `correction`, `redirect`, `repeat`, `missing-knowledge`, `standing-preference`, `env-state`, `manual-step` or `approval-nudge`. It skips ordinary prompts and SDK-driven sessions, and runs `sessions check --fix`.
- **Cluster**: groups the observations and report rows into patterns, with the sessions and projects each was seen in, and proposes for each the lowest mechanism that would have prevented it: a check, lint or test; then a hook; then a script or CLI change; then a skill or knowledge-base note; a sentence in an instruction file last. Past about 60K tokens of observations it runs once per project and a merge follows.
- **Verify** (one per pattern, told to refute): reads two or three of the cited moments with `ccm session read`, and the `harness` files that are global or belong to the pattern's projects. Verdict: `new`, `covered` (the rule exists, quoted, and it recurred anyway, so the mechanism is too weak) or `not-a-pattern`.
- **Report**: `<dir>/retro.md`, ranked by sessions affected: the pattern, its evidence, the verdict and the change written out.

Basis: the Read stage on 14 days (two Sonnet readers, 1,385 prompts) gave 190 observations in about 2 minutes and 270K tokens: 54 corrections, 30 reports of state the agent was waiting on, 28 manual steps, 27 redirects, 18 standing preferences, 17 facts the agent lacked, 10 approval nudges and 6 repeats. Those 190 lines are about 12K tokens, so 14 days cluster in one pass and the per-project path starts near 90 days. Patterns visible before any clustering: the agent handing the user a step it could run itself (9 moments in 7 sessions: "why do I need to run that, can't you run it yourself"); acting on stale remote state (4 moments in 3 sessions); steps handed to the user that fail on their side (8, one a relative-path `make` that the global rule on commands for the user forbids); a living document written as a timeline (2), which the global rule on current state covers.

What the readers asked of the view, now in `sessions prompts`: the address directly above the user's words, the call that was running when there is no reply text, a flag on SDK-driven prompts, and copies left out.

### `sessions-triage.js`: what keeps failing, and the fix

`args: {clusters, bin, dir}`: the top rows of `sessions report failures --json`, eight by default, each with its tool or program, signature, count, sessions, last-seen date and three addresses.

- **Investigate** (one per cluster): `show`s the three examples and the turns after each. Returns the cause (`missing knowledge of a schema or API`, `wrong tool for this machine`, `blocked by the harness`, `slow or flaky remote`, `auth or state`, `agent slip`), whether the reply got past the failure in each example, and the fix.
- **Merge**: groups by cause, ranks by the report's own counts, writes `<dir>/triage.md`.

## Skill

`across-sessions.md` has the reading case: `pack`, say the chunk count and size, then one reader per chunk, `check --fix` on what each brings back, and a merge that treats sessions as independent. When a script is in the skill, that case names the workflow that fits instead. `SKILL.md`'s description adds "a retro of a project or period".

## Testing

- `pack`: for any selection and target, the chunks hold each prompt once and in order, and no session is split unless it alone passes the target.
- `check`: `ok`, `moved`, `ambiguous` and `missing`; a short quote is never `moved`; `--fix` rewrites only `moved` lines.

## Open until run

Each is run by hand first, and its tokens, wall time and the number of findings that survive are written into this spec:

1. Retro's Cluster, Verify and Report on the 190 observations already gathered, then on 90 days to exercise the per-project path.
2. A sweep at `prompts` depth over 30 days, and one at `read` depth over one project-week.
3. Triage on the top eight `failures` rows.

## Later

- **A rule audit.** For each rule in the instruction files, a probe (a query where the rule is lexical, a reader question where it is not) and a count of where it was broken: the list of sentences to turn into checks.
- **Windows.** `pack --view windows --sql '<query giving sid, n>'` packs the turns around chosen moments, for questions about what led up to a failure.
