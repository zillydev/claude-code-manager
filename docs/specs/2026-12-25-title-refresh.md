# Titles that follow the conversation

claude-manager todo `73e6`. Status: draft, waiting on the questions at the end.

## Problem

A session is titled once, from its opening prompt. One that opens with a link or a few words gets a generic title, and one that drifts keeps the title of its first topic. The user then presses **Regenerate title** by hand.

Measured on this Mac on 2026-12-25 (`ccm sessions sql --since 60d`, `session-meta.json`; counts only):

| What | Count |
|---|---|
| Sessions with a prompt in 60 days (Claude, Agy, Codex) | 1,696 |
| Opened with only a link, or with under 100 characters | 381 (22%) |
| Of those, sessions that went on to 3 or more prompts | 259 |
| Sessions carrying an alias (all time) | 395 |
| Claude sessions with an alias over a title Claude had generated | 316, at most 71 of them forks |

## What decides the name today

| Session | Generated title lives in | Rename in the CLI lives in | Can ccm tell them apart? |
|---|---|---|---|
| Claude | `ai-title` line, never revised | `custom-title` line | yes, by line type |
| Agy | `title` in `conversation_summaries.db`, copied to `annotations/<id>.pbtxt` | the same two places | no: all 353 annotated sessions hold the same text in both |
| Codex | thread name in `session_index.jsonl`, set by ccm | the same place | no |
| Any, **Regenerate title** or a fork's first title | `alias` in `session-meta.json` | (a rename in ccm is also `alias`) | **no** |

The last row is what blocks this feature. `MetaStore::automatic_title` and the manual **Regenerate title** both write `alias`, so nothing on disk says whether the user typed a name. Refreshing over an alias could erase one.

The rest exists. `Command::RegenerateTitle` asks a hostless Claude with `persist: false`. `title_slice` sends the opening request, the newest requests and the last reply, 2,000 characters at most. `HostEngine` already asks quietly on `TurnEnded`, for a new fork.

## Design

### 1. Generated titles get their own field

`SessionMeta` gains `auto: Option<AutoTitle>`, where `AutoTitle { title: Option<String>, over: Option<String>, step: u8 }`:

- `title`: the refreshed title, once there is one.
- `over`: the title the CLI held when this record was last written, or none if it had none. It changes when the first title that ccm's own host asked the CLI for arrives, so that title never looks like a rename.
- `step`: the last refresh step tried, saved even when it failed, so a restart never repeats one.

The record is written when the app starts or forks a session, and when it first hosts an existing Claude one. An existing Agy or Codex session gets none (question 4).

The name shown is the first of these that applies:

1. `alias`, which from now on only a rename writes.
2. The CLI's title, when it has one and it differs from `auto.over`: the user renamed the session in the CLI.
3. `auto.title`.
4. The CLI's title, then the latest prompt, as today.

Existing aliases are all treated as typed by the user, so no current name changes.

This needs one more fact. `SessionRow.title` falls back to the latest prompt, so on its own it seems to change with every prompt. The row must say which of three things the title is: a rename, a generated title or a prompt. The `workspaces` branch has a `has_generated_title` flag on the row, false for a rename and a prompt alike, so build on that branch and widen the flag to the three kinds.

### 2. When it refreshes

After a model turn ends in a session this app hosts, at most three times in the session's life:

| Prompts sent | Opening was vague | Opening was not vague |
|---|---|---|
| 1 | refresh | keep the title |
| 4 | refresh | refresh |
| 10 | refresh | refresh |
| any other | nothing | nothing |

- **Vague** means the first typed prompt is only a link, or is under 100 characters.
- The first refresh waits for the turn's end because the reply is what makes a pasted link nameable. The quick title from the prompt still appears at once.
- A step missed because the app was closed is taken at the next turn's end, once, for the highest step passed.
- Prompts are the ones the user typed. Slash commands and wake-ups do not count, nor do the prompts a fork copied. A fork's first title, made today when its first turn ends, is its step 1 whatever its opening.

### 3. States

"Renamed" means that the session has an alias, or a CLI title that differs from `auto.over`. For Claude, a `custom-title` written before the record existed counts too, except one a fork copied from its parent.

| State | Event | Next |
|---|---|---|
| Waiting | turn ends at a step, and ccm's request for the CLI's first title is still out | Waiting; the step runs when that request ends |
| Waiting | turn ends at a step, not renamed | Asking |
| Waiting | turn ends, renamed | Off |
| Asking | title arrives, not renamed | Waiting (title written) |
| Asking | title arrives, renamed meanwhile | Off (title dropped) |
| Asking | failure, timeout or too short | Waiting; that step is spent, no error shown |
| Asking | signed out, or no `claude` | Off until the app restarts |
| Off | the user clears the alias, or presses **Regenerate title** | Waiting, with `over` set to the CLI's present title, even a `custom-title` |

### 4. What the user sees

- The name changes in place in the list and the header. There is no spinner, colour, toast or failure line; those stay with the manual command.
- The list must not reorder, since a title write is not activity.
- **Settings → Sessions:** a checkbox, **Update titles as sessions develop**, on by default.
- `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` and `CLAUDE_CODE_DISABLE_TERMINAL_TITLE` turn it off, as they do for the first title.
- The rename field opens with the name on screen, and Return without a change writes nothing. Today it opens with the alias or the CLI's title, which would show an old name.
- **Regenerate title** writes `auto` and clears the alias, so the session keeps following the conversation afterwards.

## Options compared

Upper bounds for the last 60 days, over the 1,621 sessions that are not forks. Many of these ran outside the app, where nothing would be asked.

| Cadence | Title calls | Per day | Verdict |
|---|---|---|---|
| After every turn | 7,422 | 124 | names flicker, and most calls change nothing |
| Every 5 prompts | 957 | 16 | does nothing for a vague session until its fifth prompt |
| After turn 1 for all, then 4 and 10 | 2,222 | 37 | spends 1,274 calls on openings that already name the work |
| **After turn 1 if vague, then 4 and 10** | **948** | **16** | recommended |
| Detect a change of topic | not measured | | needs a model call to decide whether to make one |

Each is one small Haiku call (about 1.4 s, KB `claude-code-ai-title`). The thresholds 100, 4 and 10 are judgement, not measurement: nothing on disk records when the user regenerated a title by hand.

## Non-goals

- Writing the refreshed title into a CLI's files, so the `claude --resume`, `agy` and `codex` lists keep their own title.
- Sessions no app host runs, such as those in a terminal. They keep **Regenerate title**.
- Renaming a workspace. On the `workspaces` branch an untitled workspace takes a CLI-generated title once and keeps it.
- Migrating old aliases, or guessing which were generated.

## Invariants

- A name the user typed is never replaced without the user asking.
- At most one title request is out per session, and at most three automatic ones are made in its life.
- A refresh never delays a turn, a send or a window.

## Verification

- **Domain:** the naming order over every combination of alias, CLI title and its kind, `over` and `auto`; the steps, including a skipped one, a failed one across a restart, and a first title that arrives late.
- **Persistence:** `auto` through the three-way merge with two windows, `rekeyed`, and a document written before the field existed.
- **Backend** (`ccm-replay`): a vague opening is retitled after turn 1; a rename in ccm or in the CLI while a request is out wins; a failure shows nothing; the setting and both environment variables stop it.
- **Live** (`make test-live`): one refresh on each of the three CLIs.
- **Not checked for this draft:** how good the refreshed titles are. That takes model calls on real sessions, so try it on a few the user picks.

## Questions for the user

1. **On by default?** Recommended: yes, with the checkbox.
2. **Should Regenerate title hand the name back to ccm?** Recommended: yes, as above. The alternative keeps it as a fixed name, as today.
3. **Are 1, 4 and 10 the right moments?** Fewer steps means steadier names; more means closer ones.
4. **Agy and Codex sessions started outside the app are left alone, since a rename there looks like a generated title. Is that right?** Recommended: yes. They keep **Regenerate title**. The alternative refreshes them too and could replace a name you typed.
