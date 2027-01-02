# Session archive

## Problem

A project's or workspace's list keeps every session it ever had, so finished ones bury the few still in use. Deleting is too strong: it takes the transcript away. Archiving puts a session out of the list and keeps it readable, searchable and one step from coming back.

## Non-goals

- A provider's own archive (Codex's `thread/archive`, OpenCode's `time_archived`), which only two of the four CLIs have and which hides a session from discovery. Delete uses it; archive does not. Sessions archived there are not listed here.
- Archiving by age, an archive button on a row's hover, and restoring deleted sessions.

## What it is

`session-meta.json` holds `archived_at_ms` on a session's entry, for all four CLIs; no CLI's file is touched. A time, not a flag: the session is archived while its last turn is no newer, so a turn from anywhere brings it back with no write. The mark is each session's own `max(now, its last turn)`, a last turn of a worker that hides with it included. The comparison reads `last_event_ms`, never the file's own time, which a rename moves.

| Session | Archive | Once archived |
|---|---|---|
| at rest | at once, with Undo; its idle host ends and its replies read as read | in the fold at the list's end |
| running, in background work, or waiting for an answer (an open Codex question too) | refused, and said so | cannot be: it shows again and the mark goes |
| its attached worker at work or waiting | refused | shows again and the mark goes |
| an attached worker | not offered; the CLI refuses | hides and shows with its owner |
| a worker kept in the sidebar | its own, apart from its owner's | **Return to workers** clears the mark |
| gets a turn from a terminal or `ccm session send` | | shows again, unread if nobody saw the reply |
| sent a prompt from the app | | shows again at once |
| renamed by its CLI to a new id / forked | | the mark moves / the fork has none |
| on a machine whose `ccm` is older | refused, naming the machine | |

Invariants:

- Archiving changes only what lists show. The row stays in the catalog, so workers, lineage, bookmarks, links and finds work as before.
- Nothing that works or waits for the user is ever hidden.
- A workspace's archive and a session's are apart: neither sets or clears the other.
- One process writes the file. The CLI asks the daemon.

## App

- **Fold.** With the filters admitting any archived session, the Sessions list ends in `Archived (N)`; a press shows them under it, muted, in the list's sort. The name box, work, provider, machine, tag and time filters hold for both parts. An archived workspace, picked, shows its own fold. Each window keeps its fold open or closed until it closes.
- **Counts.** The footer and the work selector leave archived sessions and their workers out. A workspace or folder whose sessions are all archived can still be picked, saved as the default Work, and shows its fold.
- **Archive / Unarchive** is in a session's menu (its row's and its header's), and for a pick in the footer and the menu. A mixed pick archives those not yet archived.
- **Undo** (⌘Z) stays over the footer for 15 seconds or until dismissed. ⌘Z stays the text field's own while the focused one holds text. A refusal that archives nothing leaves the Undo before it in place. Undo does not bring back the unread mark.
- **Reading one** leaves it archived. A line over the box says so, with **Unarchive**; the box takes prompts.
- **Find** searches archived sessions, marks them, and narrows to them and their workers with `is:archived`.

## CLI

```
ccm session archive|unarchive <id>... | - | --file FILE [--json]
ccm sessions list [--archived | --all]
```

- `archive` takes all the sessions named or, when one is refused, none: exit 1, each refused one named with why. The daemon reads the files again first, so a prompt written a moment ago counts. `--json` prints `{"type":"archived","sessions":[],"archived":true}` or the error line.
- `sessions list` leaves archived sessions out and says how many. One named by `--session` is listed all the same. `--archived` lists only archived sessions, named or not, and `--all` both. The list reads files and never asks the daemon, so there a newer turn of a worker brings back its owner and the workers under it. Every other `ccm sessions` command reads them all, and `ccm session read` and the other readers open them with no flag.

## Parts

- `ccm-domain/src/archive.rs` holds the rule and the stamp. `crates/core`'s `store/session_meta.rs` is the CLI's read-only view of the file, held to the same spelling by a test in `ccm-core`.
- `ccm-core/src/real/archive.rs` refuses, stores, ends the host and marks read. The poller clears the marks of sessions that are back, so a worker that finishes does not hide its owner again. Status publishing never calls an archived session unread.
- `MetaCommand::SetArchived` needs a daemon that offers `session_archive`; to an older one the app sends `Load` instead. An archive made while a machine is away waits for it; if it then proves older, the row comes back and a notice names it until dismissed. The CLI's request needs line protocol 6. A remote's marks are kept on its own clock and converted as its rows are.

## Verification

- `ccm-domain` and `ccm-core`: the rule, stamp, merge, rename and clock as unit and property tests; `tests/offline/backend/archive.rs` on the real backend.
- `ccm-ui/tests/offline/archive.rs` for the app and `pictures/archive.rs` for its looks.
- `crates/orch/tests/offline/archive.rs`, `crates/cli/tests/live/archive.rs` and `crates/query/tests/workers.rs` for the daemon, the verbs and the list.
