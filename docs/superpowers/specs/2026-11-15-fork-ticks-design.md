# Fork and bookmark ticks beside the transcript scrollbar

*   **Author:** zillydev
*   **Status:** Proposed
*   **Date:** 2026-11-15

--------------------------------------------------------------------------------

## Overview

claude-manager lets the user fork a session at any message. A fork is a new session that starts as a copy of the parent up to that message. The user forks to ask a side question or to test a different hypothesis without disturbing the parent.

This design adds a way to see, from inside an open session, which of its messages have been forked from and which are bookmarked, without scrolling. Each such message gets a small icon, called a tick, in a narrow lane beside the transcript's scrollbar, at the height that matches the message's position in the transcript. Clicking a tick scrolls to the message. A pair of keys steps from one marked message to the next.

When the open session is itself a fork, it also gets a tick and a line in the transcript at the message where it left its parent, so the user can see where the copied history ends and the fork's own conversation begins.

The design also fixes two defects in how the app records and labels forks today. Both make every existing fork display less reliable, and the ticks would inherit them.

The work is delivered in three stages, each usable on its own:

1.  **Lineage fix.** A fork of a fork records the right parent and the right fork point.
2.  **Fork labels and the boundary.** Each fork is labelled by the first thing the user typed in it, and each fork records which of its own messages is the last one copied from its parent.
3.  **Ticks.** The lane, the ticks, the stepping keys, and the "forked from here" line inside a fork.

Terms used in this document:

*   **Mark:** a message in the open session that has been forked from, is bookmarked, or is the message where this session left its parent.
*   **Tick:** the clickable icon drawn for a mark.
*   **Lane:** the narrow column to the left of the scrollbar where ticks are drawn.
*   **Fork point:** a message in a parent session that at least one fork left from.
*   **Boundary:** in a fork, the last message copied from the parent. Everything after it was written in the fork.
*   **Inline marker:** the existing "forked from here" line the transcript draws under a fork point, with one button per fork.
*   **Overview ruler:** the existing strip at the right edge that shows find matches while the find bar is open.

## The Problem

The user forks a session, works in the fork, and returns to the parent. Later they want to reopen that fork, or start a new fork from a message where the right context is present. To do either they first have to find the message they forked from.

The only record of a fork point inside the parent is the inline marker. It sits under the fork point itself, so reaching it means scrolling back through the transcript and reading until it appears. The further the parent has moved on, the longer this takes. The user described it as "a lot of scrolling and digging".

The app has three other displays of fork relationships: a `⮌ from` badge and a `⑂ N` badge on sidebar rows, and a Tree overlay that draws a session's whole family. The user does not use any of them. Each requires going somewhere else to look: reading a badge on a row in a list, or opening an overlay. None of them shows where in the open transcript a fork left from.

Three further problems sit underneath:

*   **Forks of forks are recorded wrongly.** When session C is forked from session B, and B was itself forked from A, the app records C as a fork of A at a message A does not contain. B never lists C. In a count of the author's own session files, 32 of the 171 sessions that carry a fork record have the shape that triggers this.
*   **Forks from the same session look alike.** A fork is labelled by its session title, which is the latest prompt typed in it. A new fork has no prompt of its own, so it shows the parent's text until the user types, and its label then changes with every prompt. The user cannot tell which fork was the one about a given question.
*   **A fork does not show where it began.** A forked session's transcript says nothing about its parent. The copied history and the fork's own messages run together with no line between them.

The proposed solution puts the fork points, and the session's bookmarks, where the eye already is when moving through a transcript: next to the scrollbar. It corrects the fork record and the fork labels so that what the ticks lead to is accurate and readable.

## Goals

*   From an open session, the user can see where every fork point and bookmark that the transcript draws is, without scrolling.
*   The user can reach any fork of the open session in two clicks without scrolling: the fork point's tick, then that fork's button on the inline marker.
*   Forks of the same session can be told apart by the first prompt typed in each.
*   The user can jump to any mark and start a new fork there with the existing "Fork from here" action.
*   The user can move through a session's marks with the keyboard alone.
*   In a fork, the user can see where the copied history ends: a tick in the lane and a line in the transcript at the boundary.
*   A fork of a fork records its direct parent and a fork point that exists in that parent.
*   A session with no marks looks and lays out exactly as it does today.
*   Tick positions stay matched to their messages when the window is resized, the sidebar is toggled, a tool result is expanded, or new messages arrive.

## Non-Goals

*   Grouping or nesting forks under their parent in the sidebar list.
*   A list, side panel or header menu of marks.
*   A hover card that lists forks. The first version uses the browser's native tooltip.
*   A "fork again" button on a tick.
*   Ticks for copies: sessions the app infers to share history through compaction or a restart, which the user did not create by forking.
*   Ticks for forks that left from a rewound branch. The transcript does not draw those messages. Such forks stay reachable through the Tree overlay.
*   A lane, ticks or stepping keys while the transcript is showing a rewound branch.
*   Changes to the sidebar bookmarks tab or the `is:bookmarked` search.
*   Naming forks by writing a title into the session file. That acts as a rename inside Claude Code.
*   Creating fork records for sessions that have none.
*   Changing what is written to disk when a session is forked, unless the lineage fix requires it.

## Open Questions

*   **Are `⌘[` and `⌘]` free?** Nothing in the app's key handlers or its native menu uses them. Whether the WebKit view itself treats them as back and forward has not been checked in the running app. If it does and the page cannot suppress it, the fallback pair is `⌥⌘↑` / `⌥⌘↓`.
*   **Is "the last stamped line" always the boundary and always this fork's own stamp?** It held for every fork shape found in the author's session files (1,227 files, 171 with fork stamps), counted with a quick script over message lines. Stage 1 and Stage 2 both depend on it. Tests cover the shapes seen; a shape not seen would be read wrongly.
*   **Where the jump lands for a tall fork point.** The existing jump centres a message shorter than 80% of the view, which keeps the inline marker under it on screen. For a taller message it aligns the top, and the marker can be below the fold. This design does not change the jump. If it proves a problem in use, a fork tick could aim at the inline marker instead of the message.
*   **How stale a tick may be after content above it grows.** Expanding a tool result or an image finishing loading moves the messages below it. The plan re-measures on a click inside the transcript and on a one-second check. Whether a tick lagging by up to a second after an image loads is noticeable has not been tried.

## Critical User Journeys (CUJs)

### CUJ 1: Reopen a fork made earlier

*   **Given**: A long session is open. The user forked from one of its messages earlier, and has since continued the session well past that point.
*   **When**: The user looks at the lane beside the scrollbar, sees a fork tick, and clicks it. The transcript scrolls to the fork point. The user clicks the fork's button on the inline marker under it.
*   **Then**: The fork opens. The user did not scroll. The button was labelled with the first prompt typed in that fork.

### CUJ 2: Start a new fork from a place worth returning to

*   **Given**: A session is open. Earlier the user bookmarked the message where a decision was settled.
*   **When**: The user clicks the bookmark's tick, then chooses "Fork from here" from that message's menu.
*   **Then**: A new fork is created from that message and opens. When the user returns to the parent, a fork tick is shown at that message.

### CUJ 3: Step through a session's marks from the keyboard

*   **Given**: A session with several marks is open and the transcript has focus.
*   **When**: The user presses the next-mark key repeatedly.
*   **Then**: Each press scrolls to the next mark below and flashes it. After the last mark, the next press goes to the first.

### CUJ 4: See where a fork began

*   **Given**: The user opens a session that is a fork.
*   **When**: The user clicks the grey parent tick in the lane.
*   **Then**: The transcript scrolls to a line reading "forked from here", naming the parent. Messages above the line were copied from the parent; messages below were written in the fork. A button on the line opens the parent at that message.

### CUJ 5: A fork point hidden by the view mode

*   **Given**: A session is open in a view mode that hides tool results, and one of its fork points is a tool result.
*   **When**: The user clicks the dimmed tick shown near where that fork point would be.
*   **Then**: A notice explains that the fork point is hidden in this mode and offers to switch to the mode that shows it. Accepting switches the mode and scrolls to the fork point.

### CUJ 6: The first mark in a session

*   **Given**: A session with no fork points and no bookmarks is open. It has no lane, and its layout is the same as today.
*   **When**: The user bookmarks a message.
*   **Then**: The lane appears with one tick. The message text re-wraps to make room. The message that was at the top of the view is still at the top.

### CUJ 7: A fork of a fork

*   **Given**: Session B was forked from session A. The user forks session C from a message B added after its own fork.
*   **When**: The user opens B.
*   **Then**: B shows a fork tick at the message C left from, and the inline marker under it lists C. A does not list C.

## Technical Plan (Architecture)

### How the pieces connect

```text
 session .jsonl files
        |
        |  parsed once per file, cached by modification time   (crates/core/src/store/mod.rs)
        v
 summarize()                                                    (crates/core/src/session/summary.rs)
   forked_from, forked_from_message   <- both from the LAST fork stamp        [Stage 1]
   fork_label                         <- rename, else first typed prompt
                                         after the boundary                   [Stage 2]
   fork_boundary                      <- this file's id of the last
                                         stamped message line                 [Stage 2]
        |
        |  SessionSummary[] sent to the window (existing commands, unchanged)
        v
 App.tsx
   sessions[] + open session id ----+
   session-meta (bookmarks, alias) -+--> collectMarks()         (lib/sessionMarks.ts)   [Stage 3]
   drawn messages (after view mode)-+        |
                                             |  Mark[]: one per marked message
              +------------------------------+-------------------------------+
              v                              v                               v
        MarkLane                       inline rows in the transcript     stepping keys
   (ticks beside scrollbar)        ForkMarker  (forks left from here)    ⌘[  /  ⌘]
   measures its own positions      ForkOrigin  (this fork began here)
              |                              |                               |
              +--------------+---------------+-------------------------------+
                             v
              jump to message  (the existing "open this session at message" path;
                                scrolls, flashes, or shows the "hidden by mode" notice)
```

No new command, no new stored file and no change to what forking writes. The backend gains two summary fields and changes how two existing fields are read. Everything else is in the window's frontend.

### Stage 1: lineage fix

**Today.** While scanning a file, `summarize` keeps the parent session id from the first message line that carries a fork stamp and the parent message id from the last one. The app's fork operation copies a parent's lines unchanged and stamps only the last copied message, so a fork of a fork carries two stamps naming two different parents. The summary then pairs the grandparent's id with a message id from the parent.

**Change.** `summarize` takes both values from the same stamp: the last message line in the file that carries one. Fork files are not modified and the fork operation is unchanged.

**Why the last stamp.** Each fork adds its stamp at the end of the copied part of the file, after any stamps it inherited. This holds for the two shapes found in practice: a single stamp on the cut line (forks made in the app), and a stamp on every copied line (forks made by Claude Code's own fork command). In both, the last stamped line was written by the most recent fork.

**Effect on existing sessions.** The summary cache is keyed by file modification time and holds values computed by the old rule. The cache lives in memory only, so the corrected values appear the next time the app starts. Sessions that are forks of forks then show their direct parent in the sidebar `⮌ from` badge, the inline marker and the Tree overlay. No file changes, so reverting the code restores the old display.

**What does not change.** Copy inference still skips any session that has a fork stamp. A session with exactly one stamp reads the same before and after.

**Also in this stage.** The tooltip on the bookmark menu item and a code comment in the transcript still describe a header list of bookmarks that no longer exists. Both are reworded to describe what exists.

### Stage 2: fork label and boundary

Two fields are added to `SessionSummary`, both set in the same scan as Stage 1. Both are empty for a session that is not a fork.

| Field | Type | Meaning |
| :-- | :-- | :-- |
| `fork_boundary` | optional string | This file's own id for the last message line that carries a fork stamp. Every message after it was written in the fork. |
| `fork_label` | optional string | What to call this fork when it is listed under its parent. The latest rename made after the boundary, if there is one; otherwise the first prompt the user typed after the boundary; otherwise empty. |

**Why only renames after the boundary.** A fork copies its parent's lines, and a rename is one of those lines. Reading renames from the whole file would give every fork of a renamed session the parent's name as its label.

**Why the boundary is this file's own id.** The existing `forked_from_message` is the parent's id for the fork point. A fork made in the app keeps the parent's ids, so the two are equal there. A fork made by Claude Code's own fork command can assign new ids to the copied lines (17 such files in the author's data), so the parent's id cannot be looked up inside the fork. The fork's own id for the stamped line always can.

**What counts as the first typed prompt.** A user message after the boundary that is not a tool result, not a system-inserted line, not part of a sub-agent's conversation, not a compaction summary, and whose text does not begin with markup. That last condition excludes slash commands, shell commands entered with `!`, and task notifications. Queued commands are excluded. This is stricter than the rule the session title uses, which accepts slash commands and queued commands. The text is cut to the same 60-character limit as titles.

**Label shown to the user.** A new frontend helper, `forkLabel`, returns the first of: the session's local alias, `fork_label`, the text "(no prompt yet)". It replaces the raw session title in the two places that list forks: the buttons on the inline marker, and forked nodes in the Tree overlay. A fork's label then stays the same as the user keeps working in it, where today it changes with every prompt.

**Where the title is still used.** The sidebar row, the transcript header and the bookmark and find tabs keep showing the session title or alias. Those identify a session on its own, and its latest prompt is the right description there. `fork_label` answers a different question: what was this fork made to ask.

### Stage 3: marks, lane and inline rows

#### One source of marks

A new pure module, `lib/sessionMarks.ts`, turns the app's data into the list of marks for the open session. Its inputs are the session list, the open session's summary, that session's bookmarks, the full list of the session's messages, and the list actually drawn after the view mode is applied. Its output is one `Mark` per marked message:

| Part of a mark | Meaning |
| :-- | :-- |
| the message it belongs to | Position in the drawn list, and one id that the drawn message's element carries, used to find the element and to jump. |
| `forks` | The forks that left from this message, each with its session. Empty if none. |
| `bookmarked` | Whether the message is bookmarked. |
| `origin` | Set on the boundary message of a fork: the parent session if it is in the list, the parent's id, and the parent's id for the fork point. |
| `hidden` | True when the marked message is not drawn in the current view mode. The mark is then attached to the nearest earlier drawn message. |

Rules the module applies:

*   **Matching.** A fork point, a bookmark or a boundary id belongs to a message if it equals the message's fork id or any id the message covers. Today the inline marker, the bookmark flag and the jump each use a different rule, so a mark can match in one place and not another. The inline marker and the bookmark flag switch to this module's result.
*   **One mark per message.** A message that is forked from, bookmarked and a boundary yields a single mark with all three set.
*   **Forks only.** Sessions linked by copy inference are left out of marks. The inline marker keeps showing them, as it does today, from a second list the module also returns.
*   **Hidden by the view mode.** One view mode, Conversation, hides an assistant message that consists only of tool calls. A mark on such a message is attached to the nearest earlier drawn message and flagged hidden. This applies to fork points, bookmarks and the boundary alike.
*   **Not in this session's current path.** A mark whose message is on a rewound branch, or whose message no longer exists, is dropped.

The module's result is memoised on its inputs. The map of fork points that `App.tsx` builds inline on every render is removed in favour of it.

#### The lane

A new component, `MarkLane`, is drawn inside the transcript's existing positioned wrapper, next to the scrollbar.

```text
   message text ...................................|  lane  | track |
   message text ...................................|  [⑂]   |       |
   message text ...................................|        |  ▓▓   |
   message text ...................................|  [⚑]   |  ▓▓   |
                                                   |  12px  | as now|
   <- right padding grows by 12px when the lane is present ->
```

*   **Size and position.** The lane is 12px wide, a fixed value that does not shrink in compact density, and spans the same vertical range as the scrollbar track. It sits immediately to the left of the track. Ticks are 10px square.
*   **Only when there are marks.** With no marks the lane is not drawn and the transcript's padding is what it is today. With at least one mark, the transcript's right padding grows by 12px and the scroll-to-top and scroll-to-latest buttons move left by 12px.
*   **Keeping the reader's place.** When the lane appears or disappears, every message changes width and the text re-wraps. The transcript already handles the same problem when the view mode changes: it records which message is at the top of the view, and how far it is scrolled past the view's top edge, during the render that makes the change, and restores that after the new layout is in place. The same mechanism is run when "has marks" changes. If the view was pinned to the bottom it stays pinned.
*   **Not in branch view.** While the transcript shows a rewound branch, the lane is not drawn and the stepping keys do nothing.
*   **Hidden with the pane.** While the Terminal tab is showing, the transcript pane has no size. The lane does not measure then, and measures again when the pane becomes visible.

#### Tick positions

A tick's position is the top of its message, as a fraction of the transcript's full scrollable height, applied to the lane's height. This is the same formula the find marks use.

`MarkLane` measures positions itself and re-measures when any of these happen:

*   the list of marks changes;
*   the transcript's size changes (window resize, sidebar toggle, find bar opening);
*   the number of drawn messages changes (new messages arriving, view mode change);
*   the pane becomes visible;
*   a click inside the transcript, two frames later (expanding or collapsing a tool result);
*   a check once a second finds the transcript's full height has changed (an image finishing loading).

Each measurement reads one element per mark, found by the id the mark carries, in a single frame. It does not run on scroll: scrolling moves the view, not the messages.

The find marks are recomputed only when the search results or the view mode change. That is acceptable for marks that exist while a search is open and is why this component does not reuse that code path.

#### Merging

After measuring, ticks whose positions are less than 12px apart (the tick height plus a 2px gap) are merged, top to bottom, into one tick that shows a count. Merging is a pure function over the list of positions and is redone on every measurement. A merged tick's tooltip lists each of its marks on its own line, and its click goes to the first of them.

#### What a tick looks like and says

| Mark | Icon | Colour |
| :-- | :-- | :-- |
| Fork point | fork | accent |
| Bookmark | flag | the green used for assistant labels |
| Fork point that is also bookmarked | fork with a small filled dot | accent |
| Boundary of a fork | arrow turning back | dim text colour |
| Several merged | a count | accent, filled |

Icons come from the icon library the app already uses. Each tick is a button. Its `title` and its accessible label carry the same text, for example: "Forked from: (first 60 characters of the message) · 2 forks", "Bookmark: (snippet)", "This session was forked from its parent here: (snippet)". The snippet is taken from the drawn message.

Two states change a tick's look without changing what it does:

*   **Find bar open.** The whole lane is drawn at reduced opacity. Ticks still respond to clicks and to the stepping keys.
*   **Hidden by the view mode.** The tick has a dashed outline and its tooltip begins "Hidden in (mode name) mode:". The dashed outline is what tells it apart from the reduced opacity above.

#### Jumping

Clicking a tick asks the app to open the current session at the mark's message. This is the path the bookmark tab already uses for a message in the open session. It scrolls to the message and flashes it without re-reading the file.

For a mark hidden by the view mode, the same call is made with the hidden message's id. The existing jump already detects that the message is hidden and shows its notice with the "Show in Default mode" button, so no new notice is needed.

`Transcript` receives one new callback from `App.tsx` for this.

#### Stepping keys

`⌘]` goes to the next mark and `⌘[` to the previous one. The handler is on the window, like the existing `⌘F` handler, and acts only when the transcript pane is visible, the lane is present, and keyboard focus is not in a text field. It prevents the key's default action.

Choosing the target is a pure function. Normally it picks the nearest mark whose message top is below (or above) the top of the view, and wraps from the last mark to the first and back. One case needs memory: near the end of the transcript the next mark cannot be scrolled to the top of the view, so the view's position stops changing and the "nearest below" rule would return the same mark again. If the view has not moved since the last step, the function continues from the mark it last stepped to. A merged tick counts as its separate marks. Marks hidden by the view mode are skipped.

#### Inline rows

*   **Forks left from here.** The existing `ForkMarker` row stays where it is, under a fork point, fed by the marks module. Its buttons are labelled by `forkLabel`.
*   **This fork began here.** A new row, `ForkOrigin`, is drawn under the boundary message when the open session is a fork. It reads "⮌ forked from here · above is copied from" followed by a button labelled with the parent's `forkLabel`, or its title if the parent is not itself a fork. The button opens the parent at the fork point. If the parent is not in the session list, the row shows the first eight characters of the parent's id and no button. The row uses ⮌, the symbol the app already uses for "came from", and never ⑂, which means "forks left from here".

A fork that has forks of its own shows both kinds of row.

#### Live updates

Bookmarks reach the window through the existing metadata broadcast, and forks through the existing session-list refresh. The marks module is a pure function of both, so a new bookmark or a new fork produces a new mark with no extra wiring. Creating a fork opens the new fork, so its tick in the parent is first seen on return.

### Decisions made in this plan

*   The lineage fix reads both values from the last stamp. Fork files and the fork operation are unchanged.
*   One summary field carries the fork label, computed in the backend, so the frontend does not need to know whether a title came from a rename.
*   The boundary is stored as the fork's own message id.
*   `MarkLane` is a separate component from `CustomScrollbar`. The scrollbar stays a general-purpose control with no knowledge of marks.
*   The jump reuses the existing open-at-message path and is not rewritten.
*   No lane in branch view.
*   The lane dims, and stays active, while the find bar is open.

## Alternatives Considered

The alternatives are grouped by the question they answer. Several were tried side by side in an interactive mock of the transcript pane (https://claude.ai/artifact/U2WTkLFzbMY3i5Apej1LMa); those say so.

### Where fork relationships are shown

#### Alternative A: Nest forks under their parent in the sidebar

*   **Pros**: Shows a session's forks next to it in the list the user already scans. Uses data the sidebar already has.
*   **Cons**: Shows that forks exist, not where in the parent they left from. The sidebar has one sort order; a new fork under an old parent either pulls the old session to the top or is buried with it.
*   **Reason for Rejection**: The user's difficulty is inside the parent transcript: finding the message they forked from. A list of sessions does not answer that.

#### Alternative B: A header menu listing this session's marks

*   **Pros**: Smallest to build. Can show each fork's label in full.
*   **Cons**: Has to be opened to be seen. The Tree overlay has the same property and goes unused. A header menu of this session's bookmarks existed and was removed in August 2026 as redundant.
*   **Reason for Rejection**: Information behind a click is the pattern the user already ignores.

#### Alternative C: A side panel beside the transcript, shown when the session has marks

*   **Pros**: On screen at all times. Lists fork labels without hovering, so forks from the same message can be told apart before jumping.
*   **Cons**: Takes far more transcript width than a lane. A new layout to maintain.
*   **Reason for Rejection**: The owner chose ticks over a panel, accepting that fork labels are read on the inline marker after the jump.

#### Alternative D: Improve the inline marker only

*   **Pros**: No new surface. Could keep the marker pinned while its message is in view.
*   **Cons**: The marker is still found by scrolling to it.
*   **Reason for Rejection**: It leaves the stated problem, the scrolling, in place.

### Where ticks are drawn

#### Alternative E: Ticks inside the scrollbar track

*   **Pros**: Needs no new space, so no change to padding, no re-wrap when the first mark is added, and the scroll buttons stay where they are. The track ignores clicks that land on its children, so ticks do not block dragging.
*   **Cons**: A tick is hidden while the scrollbar thumb is over it. Ticks take over click-to-page on their own pixels. Ticks and find marks share the same pixels while a search is open.
*   **Reason for Rejection**: Tried in the mock against the lane; the owner chose the lane so that ticks are always visible and never compete with the scrollbar.

#### Alternative F: Reserve the lane's width in every session

*   **Pros**: Nothing moves when the first mark is added or the last is removed. No need to keep the reader's place across a re-wrap.
*   **Cons**: Every session, marked or not, loses 12px of message width to an empty column.
*   **Reason for Rejection**: The owner chose to keep unmarked sessions exactly as they are today and accept the re-wrap.

### What ticks look like and do

#### Alternative G: Coloured bars instead of icons, or icons at 8px or 12px

*   **Pros**: Bars are legible at any size and merge visually without extra logic. 12px icons are easier to hit; 8px icons leave more room in the lane.
*   **Cons**: Bars distinguish kinds by colour alone. 8px icons are hard to tell apart. 12px icons fill the lane edge to edge.
*   **Reason for Rejection**: Tried in the mock; the owner chose 10px icons.

#### Alternative H: Draw overlapping ticks over each other

*   **Pros**: No merge logic. This is what the find marks do.
*   **Cons**: Overlapped ticks cannot be clicked separately, and the one on top hides how many are under it.
*   **Reason for Rejection**: Tried in the mock; the owner chose merging into one tick with a count.

#### Alternative I: No tick for a mark hidden by the view mode

*   **Pros**: A tick always corresponds to a message on screen.
*   **Cons**: Switching to Conversation mode makes some fork ticks vanish with no sign they exist.
*   **Reason for Rejection**: Tried in the mock; the owner chose a dimmed tick at the nearest earlier drawn message, which leads to the existing "hidden by mode" notice.

#### Alternative J: Disable ticks, or leave them unchanged, while the find bar is open

*   **Pros**: Disabling makes find marks the only active thing at the window edge during a search. Leaving ticks unchanged needs no new visual state.
*   **Cons**: Disabling stops the user jumping to a nearby fork point without closing the find bar. Leaving them unchanged puts two full-strength columns of marks side by side.
*   **Reason for Rejection**: The owner chose a middle option: ticks dim so find marks stand out, and stay active.

#### Alternative K: Stepping that stops at the first and last mark

*   **Pros**: The user always knows when they have seen every mark.
*   **Cons**: Getting from the last mark back to the first takes as many presses as there are marks.
*   **Reason for Rejection**: Tried in the mock; the owner chose wrapping.

#### Alternative L: A hover card listing the forks at a tick

*   **Pros**: One hover and one click to any fork. Shows each fork's label before the jump.
*   **Cons**: The app has no popover component. One would need an open delay, a grace period for moving the pointer into it, placement at the window edge and a height limit. It is the largest single piece of new UI this feature could include.
*   **Reason for Rejection**: Deferred. The first version uses the native tooltip, which needs no new component. The card can be added if the ticks are used.

#### Alternative M: A "fork again" button on the tick

*   **Pros**: One click to start a new fork from a previous fork point.
*   **Cons**: Creates a session file from a 10px target, where a slip of the pointer has a lasting result.
*   **Reason for Rejection**: After the jump, the existing "Fork from here" action is one menu away.

#### Alternative N: Ticks while viewing a rewound branch

*   **Pros**: Forks made from a rewound branch would have a tick somewhere. With a jump done inside the transcript, branch view would not be left.
*   **Cons**: Requires either a jump that leaves the view the user is reading, or pulling the scroll-and-flash code out of the effect it lives in and re-checking every existing caller.
*   **Reason for Rejection**: The owner does not use rewind. The lane is not drawn in branch view, and the existing jump code is left alone.

### How forks are recorded and labelled

#### Alternative O: Remove inherited stamps when forking

*   **Pros**: Every fork made from then on has exactly one stamp, so the existing read rule gives the right answer.
*   **Cons**: Sessions that already exist stay wrong, as do forks made outside the app. It changes what forking writes, against the app's rule that a fork copies the file as it is.
*   **Reason for Rejection**: Reading both values from the last stamp corrects existing and outside-made forks with no change to any file.

#### Alternative P: Both read from the last stamp and remove inherited stamps

*   **Pros**: Existing sessions are corrected and new fork files are simpler.
*   **Cons**: Two changes to test. The on-disk change is not needed once the read rule is in place, and it removes a fork's record of its grandparent from the file.
*   **Reason for Rejection**: The read rule alone is sufficient.

#### Alternative Q: Label forks by writing a title at creation

*   **Pros**: Uses a mechanism Claude Code already has.
*   **Cons**: It is a real rename, visible in the terminal. The user would have to type a name at the moment of forking, before they have asked anything.
*   **Reason for Rejection**: The label should describe what the fork was used for, which is known only after the first prompt.

#### Alternative R: Read each fork's first prompt on demand when its parent is opened

*   **Pros**: No new field on the summary.
*   **Cons**: Reads every fork's file each time a parent session is opened.
*   **Reason for Rejection**: The summary scan already visits every line of every file and is cached; a field set there costs nothing extra.

#### Alternative S: A "first prompt" field, with the label assembled in the frontend

*   **Pros**: The field means exactly one thing.
*   **Cons**: The label prefers a rename over the first prompt, and the frontend cannot tell whether a session's title came from a rename. A third field would be needed to say so.
*   **Reason for Rejection**: Computing the label in the backend, where the rename is known, needs one field.

#### Alternative T: Place the boundary by looking up the parent's message id in the fork

*   **Pros**: Uses the existing `forked_from_message` field; no new field.
*   **Cons**: Forks made by Claude Code's own fork command can carry new ids for the copied lines, so the parent's id is not found in them.
*   **Reason for Rejection**: The fork's own id for its last stamped line can always be found.

### How tick positions are kept current

#### Alternative U: Reuse the find marks' recompute

*   **Pros**: The code exists.
*   **Cons**: It recomputes only when search results or the view mode change. Resizing, toggling the sidebar, expanding a tool result and new messages all leave positions stale.
*   **Reason for Rejection**: Acceptable for marks that last as long as a search; permanent ticks would drift away from their messages. Shown in the mock.

#### Alternative V: Wrap the transcript's messages in one element and observe its size

*   **Pros**: Any growth in content triggers a measurement at once, with no once-a-second check.
*   **Cons**: Restructures the scrolling element that the scroll restore, the live-tail pin, the find highlights and the jump all query.
*   **Reason for Rejection**: Re-measuring on clicks inside the transcript covers expanding and collapsing; the once-a-second check covers the rest. The wrapper can be revisited if the lag is noticeable in use.

--------------------------------------------------------------------------------

## Non-Functional Requirements

*   **Performance.** Measuring reads one element's position per mark, at most once a frame, and only on the triggers listed above. The once-a-second check reads a single number and measures only if it changed. Nothing runs per scroll event. The two new summary fields are computed in a scan that already visits every line; no file is read an extra time.
*   **Dependence on full rendering.** Tick positions come from elements in the page, so every drawn message must be in the page. The transcript renders all messages today. If it is later changed to render only the messages near the view, tick positions need another source.
*   **Rollout and rollback.** No setting or flag. Each stage is a code change with no stored data: the new summary fields are recomputed from the session files on every start, and bookmarks keep their existing storage. Reverting any stage restores the previous behaviour with nothing to clean up.
*   **Visible change from Stage 1.** Sessions that are forks of forks show a different parent after the fix. That is the correction, and it appears without any action by the user.
*   **Accessibility.** Every tick is a button with a text label. The stepping keys reach every mark without a pointer, and the inline rows they land on contain ordinary focusable buttons. Tick colours come from the theme and must be distinguishable in both the dark and the light theme.
*   **Privacy and security.** No new data leaves the machine or is written to disk. The fork label is text the user typed, already present in the session file and already shown as the session title.

--------------------------------------------------------------------------------

### Additional Resources

*   Interactive mock of the lane and its options: https://claude.ai/artifact/U2WTkLFzbMY3i5Apej1LMa. Standalone; it does not use the app's code. It reserves the lane's width whenever the lane option is on, so it does not show the re-wrap that happens when a session gets its first mark.
*   `concepts_brief.md` in the repository root: the brainstorm this design was drafted from, including two rounds of independent review.
*   Earlier designs this one builds on, in `docs/superpowers/specs/`: `2026-06-14-linked-sessions-design.md`, `2026-06-17-fork-point-markers-design.md`, `2026-06-24-lineage-tree-design.md`, `2026-08-05-message-bookmarks-design.md`.
*   `FEATURES.md`: entries "Fork from here", "Linked / forked sessions", "Inline forked from here markers", "Lineage tree", "Message bookmarks".
*   Basis for the fork-shape figures: a script run on 2026-11-15 over the 1,227 session files on the author's machine, counting fork stamps on message lines. 171 files carry a stamp; 117 carry exactly one; 22 carry one on every copied line; 32 carry stamps naming two or more different parents; in 17 the stamped lines' own ids differ from the ids in their stamps.

### Future Improvements

*   **A hover card listing forks**: one hover and one click to any fork, with labels visible before the jump. Needs a popover component the app does not have.
*   **Aim a fork tick's jump at the inline marker**: so the fork buttons are on screen even when the fork point is a tall message.
*   **Immediate re-measure on any content growth**: by wrapping the transcript's messages in one observed element, removing the once-a-second check.
*   **Ticks in branch view**: with a jump performed inside the transcript, so that forks made from a rewound branch have a tick.
*   **A divider style for the boundary row**: matching the existing pre-compaction segment dividers, if the row proves easy to miss.

--------------------------------------------------------------------------------

## Detailed Implementation Plan

The work is three changes, made and verified in order. Each stage is a separate branch. Paths are relative to the repository root. `FE/` stands for `crates/app/frontend/src/`.

### Target Files to Create/Modify

### Stage 1: lineage fix

#### 1. `crates/core/src/session/summary.rs` (Modify)

*   **Type / Scope**: Rust library; the function `summarize` and its tests.
*   **Proposed Changes**:
    *   In the scan loop, replace the two separate rules ("first stamp sets `forked_from`", "last stamp sets `forked_from_message`") with one: every message line that carries a fork stamp overwrites both values from that stamp. After the loop, both hold the last stamp's values.
    *   If the last stamp has a session id and no message id, `forked_from_message` is empty. It must not keep a message id from an earlier stamp.
    *   Rewrite the comment above that block and the doc comments on the two fields to state the rule: both come from the last fork stamp in the file, which is the stamp written by the fork that created this session.
    *   Why: a fork of a fork carries its parent's stamp and its own. Pairing the first stamp's session with the last stamp's message names the grandparent together with a message from the parent.
    *   Tests: keep `forked_from_message_is_the_deepest_copied_turn`. Change `forked_from_read_from_provenance` only if it asserts first-wins across differing stamps. Add: two stamps naming different sessions give the second session and the second message; a stamp on every copied line (all naming one session) gives that session and the last line's message id; a last stamp with no message id gives an empty `forked_from_message`.

#### 2. `crates/core/src/session/clone.rs` (Modify)

*   **Type / Scope**: Rust library; tests only. `clone_prefix` itself is unchanged.
*   **Proposed Changes**: Add a test that forks session A into B with `clone_prefix`, appends a message to B, forks B into C at that message, then parses C's file and runs `summarize` on it. Assert `forked_from` is B's id and `forked_from_message` is the id of the message appended to B.
    *   Why: this is the exact shape the defect affects, produced by the real fork code and not by a hand-written fixture.

#### 3. `FE/components/Transcript.tsx` (Modify)

*   **Type / Scope**: React component; text only in this stage.
*   **Proposed Changes**:
    *   The bookmark menu item's `title` reads "Flag this message; find it via the header ⚑ list or the sidebar bookmark browser". Change it to name only the sidebar bookmark browser.
    *   The comment above `bookmarkUuids` describes a list in transcript order "labelled from the rendered turns". Replace it with one line saying what the code under it builds: the set of bookmarked message ids for this session.
    *   Why: both describe a header list that was removed.

### Stage 2: fork label and boundary

#### 4. `crates/core/src/session/summary.rs` (Modify)

*   **Type / Scope**: Rust library; `SessionSummary`, `summarize`, one new private function, tests.
*   **Proposed Changes**:
    *   Add two fields to `SessionSummary`, each with a doc comment: `fork_boundary: Option<String>` and `fork_label: Option<String>`.
    *   In the scan loop, when a message line carries a fork stamp, also record that line's own id and its position in the event list. After the loop the recorded id is `fork_boundary`.
    *   Add a private function `typed_prompt_of(event) -> Option<String>`. It returns the text of a user message that is not system-inserted, not a compaction summary, not part of a sub-agent conversation, and whose trimmed text is non-empty, does not begin with `<`, and does not begin with `[Request interrupted`. Everything else, including queued-command attachments, returns nothing.
    *   Compute `fork_label` only when `forked_from` is set, looking only at events after the boundary's position: the latest rename there, otherwise the first `typed_prompt_of` result there, cut to `TITLE_MAX_CHARS` with the existing truncation function. Otherwise empty.
    *   Why "after the boundary" for the rename too: a fork copies its parent's lines, including any rename the parent had. Reading renames from the whole file would label every fork of a renamed session with the parent's name.
    *   Set both fields to empty in the struct literal when the session has no fork stamp.
    *   Tests: a fork with no events after the boundary has a boundary and an empty label; the first typed prompt after the boundary becomes the label and a later prompt does not replace it; a slash command, a `!` shell command, a queued command and a tool result after the boundary are skipped; a rename before the boundary is ignored and a rename after it wins over a typed prompt; a session with no stamp has both fields empty; a stamp on every copied line gives the last stamped line's own id as the boundary even when that id differs from the id in its stamp.

#### 5. `crates/app/src/activity.rs` (Modify)

*   **Type / Scope**: Rust; the test helper `summary(id, last)`.
*   **Proposed Changes**: Add the two new fields, empty, to the `SessionSummary` literal so the tests compile.

#### 6. `crates/app/src/status_file.rs` (Modify)

*   **Type / Scope**: Rust; the test helper `summary(id, title, last, awaiting)`.
*   **Proposed Changes**: Same as the previous file.

#### 7. `FE/types.ts` (Modify)

*   **Type / Scope**: TypeScript types.
*   **Proposed Changes**: Add `fork_boundary: string | null` and `fork_label: string | null` to `SessionSummary`, each with a one-line comment matching the Rust doc comment.

#### 8. `FE/lib/openSessions.ts` (Modify)

*   **Type / Scope**: TypeScript; `pendingSummary()`.
*   **Proposed Changes**: Add the two fields as `null` to the full `SessionSummary` literal it returns, so the type checks.

#### 9. `FE/lib/lineageTree.test.ts` (Modify)

*   **Type / Scope**: Test fixture; the `mk()` helper builds a full `SessionSummary`.
*   **Proposed Changes**: Add the two fields as `null` to its base object. The other test files build partial objects with a cast and need no change.

#### 10. `FE/lib/sessionMeta.ts` (Modify)

*   **Type / Scope**: TypeScript helper module.
*   **Proposed Changes**: Add `forkLabel(meta, session): string`, next to the existing `sessionTitle`. It returns the session's trimmed local alias if there is one, otherwise `session.fork_label` if set, otherwise `"(no prompt yet)"`.
    *   Why here: this module already owns "which name a session is shown under".

#### 11. `FE/lib/sessionMeta.test.ts` (Modify)

*   **Type / Scope**: Unit tests.
*   **Proposed Changes**: Cases for `forkLabel`: alias wins; a blank alias falls through; `fork_label` is used when there is no alias; the placeholder is returned when both are missing.

#### 12. `FE/components/ForkMarker.tsx` (Modify)

*   **Type / Scope**: React component.
*   **Proposed Changes**: Read session metadata with the existing `useSessionMeta` hook. For a ref of kind `forked`, label the button and its `title` with `forkLabel`. A ref of kind `copied` keeps the session title and its " (copy)" suffix, since a copy is not a fork and has no fork label.

#### 13. `FE/components/LineageTree.tsx` (Modify)

*   **Type / Scope**: React component.
*   **Proposed Changes**: In `renderNode`, a node whose edge is `forked` shows `forkLabel` where it now shows `node.session.title`. Root and copied nodes are unchanged.

### Stage 3: marks, lane and inline rows

#### 14. `FE/lib/sessionMarks.ts` (Create)

*   **Type / Scope**: TypeScript module of pure functions. No DOM access, so it is testable in the project's node test environment.
*   **Proposed Changes**:

    ```text
    type Origin = { parent: SessionSummary | null; parentId: string; parentMessage: string | null }

    type Mark = {
      at: number          // index, in the drawn list, of the message the tick is placed on
      uuid: string        // an id the drawn message's element carries (first id of that message)
      target: string      // the id to jump to: the marked message's own, even when hidden
      forks: SessionSummary[]
      bookmarked: boolean
      origin: Origin | null
      hidden: boolean
    }

    type TurnRows = { refs: ForkRef[]; bookmarked: boolean; origin: Origin | null }

    collectMarks(input: {
      all: RenderedTurn[]         // every message of the session's current path
      visible: RenderedTurn[]     // the messages drawn after the view mode
      derived: ForkRef[]          // sessions forked or copied from the open session
      bookmarks: string[]
      summary: SessionSummary | null
      parent: SessionSummary | null
    }): { marks: Mark[]; rows: Map<number, TurnRows> }

    mergeTicks(tops: number[], minGap: number): number[][]
    stepTarget(tops: number[], scrollTop: number, dir: 1 | -1,
               last: { index: number; scrollTop: number } | null): number | null
    tickFraction(elementTop: number, scrollHeight: number): number
    markTitle(mark: Mark, snippet: string, modeName: string): string
    turnSnippet(turn: RenderedTurn): string
    isMarkStepKey(e: { metaKey, ctrlKey, shiftKey, altKey, code }): 1 | -1 | null
    ```

    *   `collectMarks`: an id belongs to a message if it equals the message's `fork_uuid` or is in `turnUuids(message)`. Fork points come from `derived` entries of kind `forked` and their session's `forked_from_message`. The boundary comes from `summary.fork_boundary` when `summary.forked_from` is set. For each marked message found in `all`: if it is in `visible`, produce one mark there; if not, walk back through `all` to the nearest earlier message that is in `visible`, and produce a separate mark there with `hidden` set. A marked message not found in `all` produces nothing. Marks are returned in transcript order.
    *   `rows` gives the transcript what to draw under each drawn message: `refs` holds forks and copies for the inline marker (copies included, as today); `bookmarked` drives the ⚑ flag; `origin` drives the boundary row. For a hidden boundary, `origin` is placed on the message the mark was attached to. Hidden fork points add nothing to `refs`.
    *   `mergeTicks`: input sorted top to bottom; a tick joins the current group when its top is less than `minGap` below the previous tick's top; returns groups of indexes.
    *   `stepTarget`: `tops` are the content offsets of non-hidden marks in order. If `last` is set and `scrollTop` is within 2px of `last.scrollTop`, return `last.index + dir`, wrapped. Otherwise return the first index whose top is more than 4px below `scrollTop` (or the last index whose top is more than 4px above it), wrapped when none. Returns nothing for an empty list.
    *   `tickFraction`: `elementTop / scrollHeight`, clamped to 0..1; returns 0 when `scrollHeight` is 0.
    *   `markTitle`: builds the tooltip and accessible label described in the Technical Plan, including the "Hidden in (mode) mode:" prefix and the fork count.
    *   `turnSnippet`: a user message's text; an assistant message's first text block, or the name of its first tool call when it has no text; a command's or shell entry's command. Cut to 60 characters.
    *   `isMarkStepKey`: `⌘]` returns 1 and `⌘[` returns -1, matched on the key's physical code so keyboard layouts that put brackets behind a modifier still work; anything else, or any extra modifier, returns nothing.

#### 15. `FE/lib/sessionMarks.test.ts` (Create)

*   **Type / Scope**: Unit tests, modelled on `FE/lib/jumpTarget.test.ts`.
*   **Proposed Changes**:
    *   `collectMarks`: match by `fork_uuid`; match by a non-first id inside a merged assistant message; a message that is forked from, bookmarked and the boundary yields one mark; two forks from one message yield one mark with two forks; copies appear in `rows.refs` and never in `marks`; a fork point hidden by the mode yields a hidden mark on the nearest earlier drawn message, with `target` still the hidden id; a hidden mark at the very start with nothing drawn before it yields nothing; an id not in `all` yields nothing; a boundary with a parent missing from the session list yields an origin with an empty `parent`; a session with no forks, bookmarks or parent yields an empty list.
    *   `mergeTicks`: gaps of one less than, equal to and one more than `minGap`; a chain of three; order preserved; empty input.
    *   `stepTarget`: between two marks in both directions; exactly on a mark; past the last wraps to the first; before the first wraps to the last; the "view has not moved" case advances from `last`; empty list.
    *   `tickFraction`, `markTitle`, `turnSnippet`, `isMarkStepKey`: one case per branch.

#### 16. `FE/components/MarkLane.tsx` (Create)

*   **Type / Scope**: React component.
*   **Proposed Changes**:
    *   Props: the scroller's ref, the marks, a content key (the number of drawn messages), `visible`, `dimmed` (find bar open), the view mode's name, and `onActivate(mark)`.
    *   Renders one absolutely positioned container, 12px wide, spanning the same vertical range as the scrollbar track and placed immediately to its left. Inside it, one 10px button per group returned by `mergeTicks` with a `minGap` of 12.
    *   Measurement: for each mark, find its element in the scroller by `[data-msg-uuids~="<mark.uuid>"]`, take its top relative to the scroller's content, convert with `tickFraction`, multiply by the container's height. All reads happen in one animation frame. Skip entirely when the scroller's height is 0.
    *   Triggers for measuring: marks change; content key change; `visible` becoming true; a ResizeObserver on the scroller; a `click` listener on the scroller that measures two frames later; a one-second interval that measures only if the scroller's `scrollHeight` differs from the last measured value. No scroll listener.
    *   Each button: icon by kind (fork, flag, fork with a dot, turning-back arrow, or a count for a merged group), `title` and `aria-label` from `markTitle` (a merged group joins its marks' titles with line breaks), a dashed outline when the mark is hidden. The container has reduced opacity when `dimmed`.
    *   Click: call `onActivate` with the mark; for a merged group, with its first mark that is not hidden, or its first mark if all are hidden.
    *   Icons are imported from `lucide-react`, which the app already depends on.

#### 17. `FE/components/ForkOrigin.tsx` (Create)

*   **Type / Scope**: React component; the "this fork began here" row.
*   **Proposed Changes**: Props: the origin and `onOpen(parent, messageId)`. Same layout as `ForkMarker` (a centred label between two rules). Text: "⮌ forked from here · above is copied from", then a button labelled with the parent's `forkLabel` when the parent is itself a fork, otherwise its alias or title through the existing `sessionTitle`. The button calls `onOpen` with the parent and the origin's `parentMessage`. When the parent is not in the session list: the first eight characters of the parent's id as plain text, and no button.

#### 18. `FE/components/Transcript.tsx` (Modify)

*   **Type / Scope**: React component.
*   **Proposed Changes**:
    *   Props: remove `branchPoints`. Add `derived: ForkRef[]`, `summary: SessionSummary | null`, `parent: SessionSummary | null`, and `onJumpToMessage?: (uuid: string) => void`. Change `onOpenSession` to accept an optional message id as a second argument.
    *   Compute `{ marks, rows }` with `collectMarks` inside `useMemo`, keyed on `session.turns`, `visibleTurns`, `derived`, the bookmark list, `summary` and `parent`.
    *   `hasLane` is true when there is at least one mark and `viewingBranch` is false.
    *   Padding: when `hasLane`, the scroller's right padding and the scroll buttons' right offset each grow by 12px (the existing spacing-scale value plus 12px, set inline). Otherwise both are as today.
    *   Keeping the reader's place: the existing code that records the top message during a view-mode change and restores it after layout is extended to do the same when `hasLane` changes. The two triggers share one anchor and one restoring effect.
    *   In the message loop: take the `bookmarked` flag and the inline marker's refs from `rows` in place of the current lookups in `bookmarkSet` and `branchPoints`. After the inline marker, draw `ForkOrigin` when `rows` has an origin for that message, passing `onOpenSession`.
    *   Draw `MarkLane` next to `CustomScrollbar` when `hasLane`, with `dimmed` set from the find bar's open state. `onActivate` calls `onJumpToMessage(mark.target)`.
    *   Add a window `keydown` listener beside the existing `⌘F` one. It uses `isMarkStepKey`, and acts only when `visible` is true, `hasLane` is true, and the event's target is not an input, a text area or an editable element. It prevents the default action, takes the content offsets of the non-hidden marks from their elements, calls `stepTarget`, calls `onJumpToMessage`, and remembers the index and the resulting scroll position for the next press. The remembered step is cleared when the session changes.
    *   Reword the bookmark menu item's `title` to say the message also gets a tick beside the scrollbar.
    *   Why here: the transcript already owns the scroller, the drawn message list, the bookmark data and the find bar's state, which are the lane's inputs.

#### 19. `FE/App.tsx` (Modify)

*   **Type / Scope**: React component; the app shell.
*   **Proposed Changes**:
    *   Remove the inline `branchPoints` map and its `addBranch` helper.
    *   Add a top-level `useMemo`, keyed on `sessions` and the open transcript's id, that returns the open session's summary, its parent's summary (the session whose id equals the summary's `forked_from`, or nothing), and `derived`: one `ForkRef` of kind `forked` per session whose `forked_from` is the open id and which has a `forked_from_message`, and one of kind `copied` per session whose `copied_from` is the open id and which has a `copied_from_message`. Memoising matters because `Transcript` keys its own memo on these values.
    *   Pass `derived`, `summary`, `parent` to `Transcript`. Pass `onJumpToMessage` as a function that calls the existing `openSession` with the open session's summary and the message id. Change the `onOpenSession` passed to `Transcript` to forward its optional message id to `openSession`.
    *   The existing values `copiedFrom`, `copies` and `hasLineage` in the same block stay as they are.

#### 20. `scripts/fork-fixture.sh` (Create)

*   **Type / Scope**: Shell script for verification. Not part of the app.
*   **Proposed Changes**: Takes a Claude config directory and writes five small session files into one project folder inside it: a parent A with about forty messages, including one assistant message that consists only of tool calls; B, a fork of A with a single stamp on its cut line and three messages of its own; C, a fork of B at one of B's own messages, so its file carries two stamps; D, a fork of A in the every-line-stamped shape with new ids on the copied lines; and E, a fork of A at the tool-only message. It prints the five session ids.
    *   Why: the hidden agent copy of the app refuses to fork, and the fork shapes under test must be exact. The same script prepares the sandbox for the hand-off to the user.

#### 21. `.claude/skills/verify-ui/SKILL.md` (Modify)

*   **Type / Scope**: Project skill documentation.
*   **Proposed Changes**: One line in the section on preparing a sandbox, naming `scripts/fork-fixture.sh` as the way to get a family of forked sessions.
    *   Why: the script is only useful if the next person preparing a sandbox knows it exists.

#### 22. `FEATURES.md` (Modify)

*   **Type / Scope**: The project's feature catalogue.
*   **Proposed Changes**: Under "Lineage", add one entry for the mark ticks: the lane beside the scrollbar, what each tick means, the stepping keys, and the "forked from here" row inside a fork, with a pointer to this design's file name. Under "Bookmarks", add a clause to the existing "Message bookmarks" entry saying a bookmarked message also gets a tick in the open session. Edited on the Stage 3 branch. Stages 1 and 2 correct and refine existing behaviour and get no entry.

#### 23. `docs/superpowers/specs/2026-11-15-fork-ticks-design.md` (Create)

*   **Type / Scope**: This design document, saved under the project's naming pattern for designs.
*   **Proposed Changes**: The contents of `design_draft.md` once approved.

#### Files read by this design and left unchanged

`crates/core/src/session/event.rs` (the stamp accessors and `Event::uuid` already exist), `crates/core/src/store/lineage.rs` and `crates/core/src/store/mod.rs` (copy inference and the summary cache), `crates/app/src/commands.rs` (the fork command), `FE/components/CustomScrollbar.tsx`, `FE/components/LineageBanner.tsx`, `FE/components/Sidebar.tsx`, `FE/lib/jumpTarget.ts`, `FE/lib/findPaint.ts`, `FE/hooks/useFind.ts`, `FE/hooks/useSessionMeta.tsx`, `FE/lib/lineageTree.ts`, `FE/lib/scrollMemory.ts`.

### Verification Plan

*   **Compilation/Build**: `cargo build`; `(cd crates/app/frontend && npx tsc --noEmit)`.
*   **Unit Tests**: `make test` (runs `cargo test` and `bash scripts/tests/guided_test.sh`); `npm --prefix crates/app/frontend test`. `make test` does not run the frontend tests, so both commands are required.
*   **Static Analysis & Linting**: `npx tsc --noEmit` as above. The project has no separate lint step.
*   **Test Coverage Requirement**: No percentage target. Every rule stated for `summarize` in Stages 1 and 2, and every function in `FE/lib/sessionMarks.ts`, has the named test cases listed in this plan.
*   **E2E/Integration**: Each stage is exercised in the hidden agent copy of the app, following the project's `verify-ui` skill, on a sandbox prepared with `scripts/fork-fixture.sh` (from Stage 3; Stages 1 and 2 use hand-written sessions of the same shapes). Screenshots are taken after each step and the app's console log is checked for errors.

    Stage 1:
    1.  Open B. Its inline marker lists C at the message C left from.
    2.  Open A. Its inline markers list B, D and E and do not list C.
    3.  Open the Tree from C. C is drawn under B, and B under A.

    Stage 2:
    4.  Open A. Each fork button is labelled with the first prompt typed in that fork, and a fork with no prompt of its own reads "(no prompt yet)".
    5.  Give one fork a local alias. Its button shows the alias.
    6.  The sidebar rows for the same sessions still show their titles.

    Stage 3:
    7.  Open A. The lane is present beside the scrollbar with one tick per fork point and bookmark. Dragging the scrollbar thumb and clicking the scroll buttons still work.
    8.  Read a fork tick's `title` and accessible label from the page. Click it. The fork point is in view and flashes; open a fork from the inline marker under it.
    9.  Press `⌘]` three times, reading the scroll position between presses; it changes each time. Continue past the last mark; the view returns to the first. `⌘[` goes back.
    10. Resize the window short enough that ticks crowd. Close ticks merge into one with a count, and its `title` lists each mark.
    11. Toggle a bookmark from a message's menu. Its tick appears without a reload.
    12. Expand a tool result above a mark. Within a second the tick is level with its message again.
    13. Switch to the Terminal tab and back. Ticks are where they were, not gathered at the top.
    14. Switch to Conversation mode. The tick for E's fork point has a dashed outline. Clicking it shows the "hidden by Conversation mode" notice; "Show in Default mode" switches and scrolls to the fork point.
    15. Open the find bar and search. The lane is dimmer, amber find marks are beside it, a tick still jumps when clicked, and `⌘G` still steps through matches.
    16. Open a session with no forks, bookmarks or parent. No lane; the right padding and the scroll buttons are where they are today. Scroll to the middle, note the top message, bookmark a message. The lane appears, text re-wraps, and the same message is still at the top. Remove the bookmark; the lane goes and the same message is still at the top.
    17. Open B. A grey turning-back tick is present. Clicking it lands on the "forked from here" row naming A. The row's button opens A at the fork point.
    18. Open D. The boundary row is drawn under the last copied message, although D's ids differ from A's.
    19. Open C. It shows the boundary row naming B. Open B: it shows both its own boundary row and a fork marker listing C.
    20. In the running app, confirm `⌘[` and `⌘]` do not navigate the web view back or forward.

*   **Hand-off**: After the agent-app pass for each stage, the owner checks the stage in the guided dev window on a sandbox prepared the same way, one step per message, as the project's `verify-ui` skill describes. Stage 1 is the exception to "skip for backend-only changes": its effect is visible in the transcript and the Tree, so it is handed off too.

--------------------------------------------------------------------------------

*Drafted with EGM*
