# Swarm view

claude-manager todo `1f21`. Status: draft, waiting on the questions at the end. Mockups with invented content: `screenshots/swarm-view-spec/options.png` in the main checkout (git-ignored).

## Problem

Antigravity's `/swarm` tells the user to open its live board with `/swarm board` or Alt+S. That board exists only in Antigravity's own terminal UI. In the app, the workers and what they told each other cannot be seen.

## What real swarms look like

Read from this Mac's files on 2026-12-25 (`ccm sessions sql`, `members.json`, `conversation_summaries.db`):

| What | Value |
|---|---|
| Swarms, since the first on 27 November | 12, about three a week |
| Workers in all, and per swarm | 62; 4 to 11 |
| Board posts per swarm | 8 to 30 |
| Longest post | 27,327 characters; the median post is 1,250 to 10,000 depending on the swarm |
| First to last post | 3 to 95 minutes, median 8 |
| Forks holding a copied swarm folder | 3 |

Three things follow:

- A board is a handful of long reports, not a chat. It needs reading width.
- Most swarms are over in minutes, so the view is read afterwards as often as it is watched.
- `members.json` cannot say who is working. 23 of the 74 members, all 12 coordinators and 11 workers, still say `RUNNING`, while `conversation_summaries.db` has every one of them idle.

## Options

| | A. In the background panel | B. Side pane | C. Swarm view in the main pane |
|---|---|---|---|
| Where | a group in the existing panel above the activity row | about 330 pt beside the chat, opened from the header | a **Chat / Swarm** switch in the header |
| Reading a long report | poor | cramped | full width |
| A worker's transcript | no room | cramped | the normal transcript view |
| Watching while chatting | yes | yes | one press away; the running count stays in view |
| New layout work | least | a second split; only the sidebar has one today | a rail and a list |
| At the 640 pt minimum width | works | must cover the chat | the rail collapses to a row of names |

**Recommended: C.** The coordinator mostly waits while a swarm runs (`swarm_wait` appears in all 12), so little is lost by leaving the chat, and both things worth reading get full width.

## Design

- **Switch.** The header shows **Chat / Swarm 2/4** (working of total workers) only for a session that runs a swarm. A swarm starting never moves the user off the chat. The composer and activity row stay under both, and a message always goes to the coordinator.
- **Rail.** The goal, then a row per worker, then **Board**. Workers are in the order of their first brief on the board, because the roster holds no time and is sorted by name. A row has a state dot, the roster name, one line (its latest step, else its last post) and its running time.
- **Board.** Newest first, with author, number and time. A post over 12 lines is cut with **Show more**. Briefs are folded to one line, since each worker's page opens with its brief. `@name` opens that worker.
- **Worker.** Its brief, then its transcript, read only, with find. Escape goes back to the board, then to the chat.
- **Background panel.** A swarm worker's row there opens it in this view.
- **Key.** Not ⌥S: `~/.config/skhd/skhdrc` binds it system-wide to another app, so the client would never receive it. Use a ⌘ chord that the key sheet leaves free.

### A worker's state

First match wins. "Killed" comes from `members.json`, whose flag was set on 51 workers when the summary row's was set on only 21.

| Killed | Swarm is live | Summary row says it still works | Has posted | Shown |
|---|---|---|---|---|
| yes | any | any | yes | **Done**, grey |
| yes | any | any | no | **Stopped**, amber, "Ended without a post" |
| no | yes | yes | any | **Working**, green |
| no | any | any | yes | **Done**, grey |
| no | any | any | no | **Idle**, grey, "No post yet" |

A swarm is live while this app hosts its session, or while the session list shows the session running elsewhere, such as in a terminal. Without that condition, a row left behind by a crash would show **Working** for ever. `phase` in `members.json` is not used.

### Reading the files

- `crates/core` already reads the roster, plan and board (`store/agy/swarm.rs`), and `ccm session read <id>/board` and `<id>/<worker>` render them. The client needs an event carrying that, and a transcript opened by child id: `open_transcript` refuses a session that is neither listed nor started by this app, and workers are neither.
- **Refresh:** poll the size and modification time of `board.jsonl`, `members.json` and `plan.json` from `watch_tasks` (it polls while a turn or task runs), and read a file only when they change. File events alone are not enough (KB `fsevents-open-file-writes`). A live swarm in a terminal has no host here, so poll the same way while its view is open. Otherwise read once on opening.
- **Forks:** a fork copies its parent's swarm folder. Show the switch only when `swarm_id` is this session's id (`Swarm::inherited`).
- A board line that does not parse is skipped, as today.

## Non-goals

- Posting to the board. `board.jsonl` numbers its lines and Antigravity's own process wakes the workers, so a line written from outside could clash and would wake nobody. Ask the coordinator instead.
- Stopping one worker: Antigravity's app protocol offers only a cancel of everything.
- Claude agent teams, workflows and plain subagents. They are far more common here (5,919 workflow agents and 1,306 subagents under Claude), so the rail and the read-only child transcript should be built to take them next.
- Antigravity's work-group threads and a screenshot timeline.

## Verification

- **Core:** the state table over fixtures cut from the shapes above, including a stale `RUNNING`, a killed worker whose summary row still works, a swarm in a terminal and an inherited copy.
- **UI pictures**, dark and light, at normal and minimum width: board, worker, finished swarm, 11 workers, one 27,000-character post.
- **Live** (`make test-live`): a real two-worker swarm, checking that the count rises and falls.
- **Not observed for this draft:** a swarm while it runs. Every one on disk had ended, so member values between start and stop, and how `board.jsonl` is written, must be recorded first.

## Questions for the user

1. **A, B or C?** Recommended: C.
2. **Is this worth building now, at about three swarms a week?** If not, build only the read-only child transcript, opened from the background panel and from agent cards. It covers workers, subagents and workflow agents, and is the larger half of C.
