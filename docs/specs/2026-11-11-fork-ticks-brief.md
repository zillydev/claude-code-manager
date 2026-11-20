# Fork-point and bookmark ticks on the transcript scrollbar

* **Author:** zillydev
* **Date:** 2026-11-11
* **Status:** ideation; two Goldfish rounds complete; prototype tried; all user decisions made; P4, P10 and P11 proposed and not objected to

Terms used in this brief:

* **Mark:** a message in the open session that has been forked from, or bookmarked, or both.
* **Tick:** the small clickable shape drawn for a mark.
* **Track:** the transcript's custom scrollbar track (`CustomScrollbar`).
* **Overview ruler:** the existing strip that shows find matches while the find bar is open.

Every statement about the code below comes from reading it. Nothing here has been confirmed by running the app or a test, unless it says so.

## Overview

The user forks a session to ask a side question or test another hypothesis, returns to the parent, and later cannot tell which messages they forked from. The only record inside the parent is the inline "forked from here" marker, which sits at the branch message, so finding it means scrolling back through the transcript. The cost grows with how far the parent has moved on.

The user wants two things from the parent session, without scrolling: to reopen a fork they made earlier, and to start a new fork from a message where the relevant context is present. That message is sometimes one they already forked from and sometimes a different one.

The concept: the open session's transcript draws one tick per mark in a narrow lane beside its scrollbar, at that message's position in the transcript. A fork point and a bookmark have different tick shapes. Clicking a tick jumps to the message and flashes it. Hovering a tick shows a native tooltip with a snippet of the message and, for a fork point, how many forks left from it. The jump lands on the inline "forked from here" marker, whose existing buttons open the forks. A key pair steps to the previous and next mark. There is no list, rail or header control.

Three existing surfaces already show fork relationships (sidebar badges, the Tree overlay, the inline marker) and the user uses none of them. The ticks are meant to differ in one way: they are on screen at all times, in a place the eye already goes when moving through a transcript.

## Analysis

### A. Defects in the app today, independent of this feature

**A1. A fork of a fork records the wrong parent.**

- When the app forks a session, it copies the source lines unchanged and adds a `forkedFrom` stamp only to the last copied message (`crates/core/src/session/clone.rs:150-171`). A stamp already present in the copied lines is kept.
- Take B forked from A, then C forked from B at a message B added after its own fork. C's file then contains two stamps: `{A, message mB}` from the copied lines and `{B, message mC}` on its own cut line.
- The summary keeps the first session id it sees and the last message id it sees (`crates/core/src/session/summary.rs:78-88`). C is recorded as forked from A at message mC, a message A does not contain.
- Result: B never lists C as its fork, and A lists C at a message that is not there. The inline marker, the sidebar `⮌ from` badge and the Tree overlay all read this pair, so all three are wrong for forks of forks.
- Nothing corrects it later: copy inference skips any session with an explicit fork stamp (`crates/core/src/store/lineage.rs:38-41`).
- Fix: read the session id and the message id from the same (last) stamp, or strip inherited stamps when cloning. Add a test that clones a clone. Side effect: existing fork-of-fork sessions will show a different parent after the fix.

**A2. Forks cannot be told apart by label.**

- Forks are labelled by session title (`ForkMarker.tsx:24`). The title is the latest rename, otherwise the latest prompt.
- A fork made in the app gets no title of its own, and its `last-prompt` line is the parent's text at the cut. A new fork carries its parent's label until the user types in it, and the label then changes with each new prompt.
- "The first prompt typed in the fork" is stored nowhere. Read literally, a fork's first prompt is the parent's first prompt, because the fork is a copy. The intended value is the first prompt after the cut.
- Fix: a new field on the session summary, set during the parse the app already does for every file (cached by modification time), from the first prompt after the last fork stamp. No extra file reads. It must be added in every place that builds a summary: `status_file.rs`, `activity.rs`, `openSessions.ts`, `types.ts`, and test fixtures.
- The fork labels also ignore the local alias, which the transcript header already prefers.
- This fix improves the inline marker and the Tree overlay as well as the ticks.

**A3. Stale references to a removed feature.** A tooltip (`Transcript.tsx:1158`) and a comment (`Transcript.tsx:158-161`) still describe a header list of bookmarks that was removed on 2026-08-15 (commit `fc35b90`).

### B. History: the per-session bookmark list

The bookmarks design included a header `⚑ n` dropdown listing this session's bookmarks. It shipped and was removed in August as redundant with the sidebar ⚑ tab and the `is:bookmarked` search. The commit does not say it went unused.

**Decided by the user, 2026-11-11:** that removal is reversed in substance. This session's bookmarks appear as ticks. The dropdown itself does not return. After this feature the app has three places that show bookmarks: the ⚑ tab (all sessions), `is:bookmarked` (search), and the ticks (open session).

### C. The tick form

**Decided by the user, 2026-11-11:** ticks only. A list, a rail and a header popover were each declined.

**C1. Where the ticks go.** The first draft of this brief proposed a separate lane to the left of the scrollbar. The second review round showed that does not fit:

- The transcript has `pr-5` right padding and the track is `w-3`, leaving about 7px free (about 5.6px in compact density). A 12px lane would cover about 4px of message text and run into the scroll-to-top and scroll-to-bottom buttons at the bottom right, where the newest marks sit. Adding padding only when marks exist would reflow the text and move the positions being measured.
- Ticks can instead be drawn inside the track, under the thumb. The track only acts on clicks whose target is the track element itself (`CustomScrollbar.tsx:98`), so a tick drawn as a child of the track does not block dragging the thumb. A tick takes over click-to-page on its own pixels only.
- Cost of this placement: a tick under the thumb is hidden. Its message is on screen at that moment, so little is lost.
- The track is hidden when the transcript fits without scrolling (`CustomScrollbar.tsx:34-36`). Ticks are hidden with it; every message is on screen in that case.

**Decided by the user, 2026-11-15, after trying both in the prototype:** the separate lane. Ticks are never hidden under the thumb and never take clicks meant for the scrollbar. The costs listed above still apply and have to be designed for:

- The lane needs about 12px that the transcript does not have. The right padding grows by that amount, which narrows every message.
- The padding grows only when a session has marks (P1a, user decision). The text reflows when the first mark is added or the last is removed, and every tick position has to be re-measured afterwards.
- The scroll-to-top and scroll-to-bottom buttons sit where the lane ends and must move left.
- In compact density and at larger font sizes the free space differs; the lane width must be a fixed pixel value, not derived from the spacing scale.
- The lane is in the pointer's path to the scrollbar. With the native tooltip (R8) nothing opens on the way past, so this matters less than it would have with a hover card.

**C2. Sharing the track with the overview ruler.** The overview ruler is a 10px strip at the right edge, drawn above the track while the find bar is open. Ticks and find marks would share pixels. The ruler also uses a slightly different vertical frame (`inset-y-0`) from the track (`inset-y-2`). Ticks use the track's frame.

**C3. Keeping tick positions current.** This is the largest piece of new work.

- The formula for a position can be reused from find marks (`lib/findPaint.ts:137-165`): the message's offset as a fraction of the rendered transcript height.
- The triggers cannot. Find marks are recomputed only when the matches, the active match, or the view mode change (`hooks/useFind.ts:173-198`). Window resize, sidebar toggle, font or density change, expanding a tool body, an image finishing loading, and new messages arriving all leave them stale. That is tolerable for marks that exist for the seconds the find bar is open. Permanent ticks would visibly drift.
- `CustomScrollbar` already re-measures on the right events: a ResizeObserver, a content key, and a one-second interval (`CustomScrollbar.tsx:46-63`). Tick measurement belongs with it or beside it.
- Measurement must skip when the transcript is hidden. On the Terminal tab the transcript pane is `display:none` (`App.tsx:570`), every height reads zero, and every tick would land at the top.
- The find code scans every segment element on each call. Ticks should look up one element per mark and batch the reads in one animation frame.
- New runtime cost: a small number of layout reads about once a second while a session with marks is open.

**C4. Every drawn message has a position.** The transcript renders every turn; there is no windowing or lazy rendering (`Transcript.tsx:585-619`). Collapsed tool bodies keep their anchor element. So a tick can be placed for any message the transcript draws. This design depends on that. If the transcript is ever changed to render only the turns near the viewport, tick positions will need a different source.

**C5. Marks the transcript does not draw.**

- A mark hidden by the current view mode. Fork points are often tool-result lines, and the filtering modes drop those, so this is common. Without handling, switching mode makes fork ticks disappear.
- A mark on a rewound branch, which the transcript never draws.
- A bookmark whose message no longer exists.

The app already has a notice for jumps that cannot land, offering "Show in Default mode" or "Show this branch" (`lib/jumpTarget.ts:52-60`, `Transcript.tsx:539-557`).

**C6. One way to match a mark to a message.** Three code paths currently find a message differently:

- The inline marker looks up the turn's fork id, then its own id (`Transcript.tsx:593-596`).
- A jump matches any id the turn covers (`lib/jumpTarget.ts:25`).
- A bookmark matches the turn's first id (`Transcript.tsx:604`).

A tick placed by one rule can land on a turn where the inline marker, placed by another, is absent. The fork-point map is also rebuilt as a new object on every render of the app (`App.tsx:589-602`), which would make any effect keyed on it re-run every render. Both are solved by one memoized, tested helper that the ticks, the inline marker and the Tree all read. The same helper is where copies are filtered out; the current map includes them.

**C7. Jumping.** There is no function a tick click can call directly; scroll-and-flash lives inside an effect driven by a prop (`Transcript.tsx:341-398`). The cheapest route is the one the ⚑ tab uses: open the current session at a message id, which does not re-parse the file. Side effect: it leaves branch view, if the user is in it.

**C8. Hover.** The app has no tooltip or popover component. Hover help everywhere is the native `title` attribute, which cannot hold clickable items. The right-click menu component flips at window edges but opens with no delay, has no grace period for moving the pointer from the trigger into it, and closes on any scroll. A card that lists clickable forks therefore needs new behaviour: an open delay, a close grace period, a rule for not switching cards while the pointer crosses neighbouring ticks, leftward placement, and a height limit. It must be driven by pointer enter and leave events in code, because the project's UI test tool cannot trigger CSS hover. The fork list inside it should reuse the inline marker component so labels match.

**Decided by the user, 2026-11-15:** the first version uses the native `title` tooltip, not a card. Known limits of that choice: the tooltip appears after about a second, and it cannot show each fork's label as a separate item, so with several forks from one message the user learns which is which only after the jump, from the inline marker. The card is a later addition if the ticks get used.

**C9. Close marks.** A tick about 12px tall overlaps its neighbour whenever their centres are less than about 12px apart. A track of 600 to 700px holds about 40 to 50 separate ticks. Nothing in the repo records how many marks sessions have, and bookmarks per session are unbounded. Ticks that would overlap must be merged into one, and the merge has to be redone on every re-measure. The overview ruler does not merge (it draws over itself), so this is new.

**C10. Glyphs and labels.**

- ⑂ means "forks left from here" across the app and ⮌ means "came from". A tick for "this session left its parent here" must not use ⑂.
- The ⑂ character is probably not in the app's UI fonts and may render thin or as a fallback at 12px. An SVG icon avoids this. Not checked in the running app.
- A 12px tick cannot hold two glyphs for a message that is both forked from and bookmarked.
- Glyph-only ticks need a text label for screen readers and a visible explanation somewhere.

**C11. Free keys.** `⌘[` / `⌘]` and `⌥⌘↑` / `⌥⌘↓` are unused. `⌘G` is taken by find; `⌘↑`/`⌘↓` and `⌥↑`/`⌥↓` scroll; `⇧⌘↑`/`⇧⌘↓` select text in inputs.

**C12. Live data.** Bookmark ticks update through the existing metadata broadcast. Fork ticks update when the session list refreshes. Forking navigates into the new fork, so its tick is first seen on returning to the parent. Ticks move as new messages arrive.

**C13. The boundary inside a fork.**

- Today a forked session's transcript shows nothing about its parent. The banner above the transcript (`LineageBanner.tsx`) covers copies only; for a fork the parent is named only by the sidebar `⮌ from` badge and the Tree. An earlier draft of this brief said the banner covers forks; that was wrong.
- The boundary cannot be found by looking up the parent's message id in the fork. A count over the 1,227 session files on the author's machine (2026-11-15; a quick script, message lines only) found 171 with fork stamps. In 17 of the 54 that carry more than one stamp, the stamped lines have ids that differ from the ids recorded in their stamps, so those forks do not keep the parent's message ids.
- The boundary can be found inside the fork's own file in every shape seen: it is the last message line that carries a `forkedFrom` stamp. For a fork made in the app, that is the single stamped cut line. For the shape where every copied line is stamped (22 files), it is the last of them. In 53 of the 54 multi-stamp files, unstamped message lines follow the last stamp, which is the fork's own new history.
- This needs a second new field on the session summary: the fork's own id for that last stamped line. It comes from the same parse as the first-prompt field (A2), and the first prompt after the fork is by definition the first prompt after this line.
- The same count is evidence for A1: 32 of the 171 stamped files carry stamps naming two or more different source sessions, which is the chained-fork shape A1 describes.
- The marker line is drawn under the boundary message, in the fork only. It uses ⮌, not ⑂, to match the app's existing "came from" symbol. It names the parent by the same label rule as fork chips (A2). If the parent is not in the session list, the line still shows, with the parent's id and no button.
- If the boundary message is hidden by the view mode, the tick follows the P6 rule and the line is drawn under the nearest earlier drawn message.

### D. Cost

- Backend: two new summary fields (A2, C13) and the lineage fix (A1). No new storage, no migration, no new command.
- Frontend: a shared marks helper, a tick layer in the track with its own measurement, merge logic, a jump call, and a key handler. No new hover component.
- Runtime: layout reads about once a second while a session with marks is open (C3).
- The A1 fix changes which parent some existing sessions show. Nothing on disk changes.

### E. Tests and verification

Frontend tests run without a DOM, so the logic goes in pure helpers:

- Collecting marks: match by fork id, by the turn's own id, by a non-first id inside a merged turn; a message both forked from and bookmarked is one mark; copies excluded; hidden, off-branch and stale marks reported as such.
- Merging ticks: at the threshold and one pixel either side; chains of three; order kept.
- Stepping: between marks, on a mark, at both ends, with no marks.
- Position fraction: clamping and the zero-height guard.
- Backend: cloning a clone; the first-prompt field before any prompt, with a queued command, and with a rename present.

UI verification in the agent app, which refuses to fork, so it needs a sandbox of hand-written sessions with fork stamps:

1. Ticks sit in the track and do not block dragging the thumb or the scroll buttons.
2. Read a fork tick's `title` and label from the DOM; click it; the transcript lands on the inline marker; open a fork from the marker.
3. Click a bookmark tick; the message flashes.
4. Step with the key pair three times; the scroll position changes each time.
5. Shrink the window until ticks merge.
6. Toggle a bookmark; its tick appears without a reload.
7. Open the find bar with ticks present; `⌘G` still steps through matches.
8. Switch to the Terminal tab and back; ticks are not piled at the top.
9. Switch view mode; ticks for hidden messages behave as decided in P6.
10. A session with no marks shows no lane and today's padding. Add its first bookmark: the lane appears, the text re-wraps, the message at the top of the viewport stays at the top, and the tick lines up with its message. Remove it: the layout returns.
11. Open a fork: the grey parent tick is present, it jumps to the "forked from here" line, and the line's button opens the parent at that message.
12. The console log is clean.

## Goals vs. Non-Goals

* **In-Scope Goals:**
  * From an open session, see where every drawn fork point and bookmark is, without scrolling the transcript.
  * Reach any fork of the open session in two clicks without scrolling: the fork point's tick, then the fork's button on the inline marker.
  * Tell forks of the same session apart by what was asked in them.
  * Jump to a mark so a new fork can be started there with the existing "Fork from here" action.
  * Correct parent and fork point for forks of forks.
  * In a fork, see where the copied history ends: a tick and a line in the transcript at the message where the fork left its parent.
* **Out-of-Scope Non-Goals:**
  * Grouping or nesting forks under their parent in the sidebar list.
  * A list, rail or header control for marks.
  * A hover card listing forks; the first version uses the native tooltip.
  * A "fork again" button on the tick.
  * Ticks for copies (sessions inferred to share history through compaction or restarts).
  * Ticks for forks that left from a rewound branch; these stay reachable through the Tree only.
  * Changing the sidebar ⚑ tab or `is:bookmarked`.
  * Naming forks through Claude Code's `custom-title`.
  * Backfilling fork links for sessions that have none.

## Alternatives Weighed

* **Nest forks under their parent in the sidebar.** Declined. It shows that forks exist but not where they branched, it conflicts with the list's single sort order, and the user's difficulty is inside the parent transcript.
* **Header dropdown listing this session's marks.** Declined. It must be opened, the same property as the unused Tree overlay, and it is the form that was removed in August.
* **A rail or strip beside the transcript, shown only when the session has marks.** Declined by the user in favour of ticks. It would have listed fork labels without hovering, at the cost of transcript width.
* **Ticks inside the scrollbar track.** Recommended by the reviewers because it needs no new space. Declined by the user after trying it in the prototype, in favour of the lane. Its weakness: a tick under the thumb is hidden, and ticks share the track with scrollbar clicks.
* **Ticks in a separate lane left of the scrollbar.** Chosen by the user. It needs more right padding, and the scroll buttons must move (C1).
* **Ticks as coloured bars instead of icons, and at 8px or 12px.** Tried in the prototype; the user chose 10px icons.
* **Overlapping ticks drawn over each other.** Tried in the prototype; the user chose merging with a count.
* **No tick for a fork point hidden by the view mode.** Tried in the prototype; the user chose a dimmed tick nearby.
* **Sharing the width between ticks and find marks while find is open.** Tried in the prototype; the user chose dimming the ticks.
* **Stepping that stops at the first and last mark.** Tried in the prototype; the user chose wrapping.
* **Improve the inline fork marker only.** Rejected: it does not remove the scrolling.
* **Label forks at creation with `custom-title`.** Rejected: it is a real rename in Claude Code.
* **Compute the first-prompt label on demand for the open session's forks.** Rejected: it reads each fork's file every time a session opens; the summary field costs nothing extra.
* **A hover card with a clickable list of forks.** Deferred by the user. It gives one hover and one click to any fork and shows fork labels before the jump, but it needs a new popover component with open delay, close grace, edge placement and a height limit (C8). The native tooltip was chosen for the first version.
* **A "fork again" button on the tick.** Rejected for the first version: it would create a session from a small target, and "Fork from here" is one menu away after the jump.

## Key Decisions & Staging for Next Steps

### Resolved

* **R1.** Sidebar nesting is out of scope.
* **R2.** Marks are derived from data the app already holds in memory. The backend additions are two fields on the session summary, both taken from the existing parse: the first prompt after the fork (A2) and the fork's own id for its boundary message (C13).
* **R3.** Marks are keyed per message. A message that is both forked from and bookmarked is one mark.
* **R4.** Only direct forks of the open session are shown.
* **R5.** Bookmarks are included; the August removal is reversed in substance (user, 2026-11-11).
* **R6.** The form is ticks only (user, 2026-11-11).
* **R7.** Confirmed by the user on 2026-11-11, before the second review round:
  * The lineage fix (A1) ships as its own change before this feature.
  * Fork label order: local alias, rename, first prompt after the fork, then "(no prompt yet)". Slash commands and queued commands do not count as a first prompt.
  * No "fork again" button.
  * Copies get no tick.
  * The inline "forked from here" marker stays.

* **R8.** Hovering a tick shows the native `title` tooltip (snippet, and fork count for a fork point). No hover card in the first version (user, 2026-11-15). Success measure: any fork of the open session in two clicks, without scrolling.

### Decided by the user after trying the prototype, 2026-11-15

Prototype: https://claude.ai/artifact/U2WTkLFzbMY3i5Apej1LMa (a standalone mock; it does not use the app's code).

* **P1. Separate lane.** Ticks are drawn in their own lane to the left of the scrollbar, not inside the track. This overrides the reviewers' recommendation. See C1 for what the lane requires.
* **P2.** While the find bar is open, ticks are dimmed and ignore the pointer. Tick colours are distinct from find's amber.
* **P3.** Tick positions are kept current: measurement has its own triggers, modelled on `CustomScrollbar`, and skips while the transcript is hidden (C3).
* **P5.** Ticks are 10px SVG icons, not font glyphs and not bars. A message that is both forked from and bookmarked gets the fork icon with a small dot. Each tick is a button with a text label such as "Forked from: (snippet), 2 forks".
* **P6.** A fork point hidden by the current view mode gets a dimmed tick at the nearest earlier drawn message. Clicking it shows the existing "Show in Default mode" notice. Marks on rewound branches and stale bookmarks get no tick.
* **P7.** Ticks that would overlap (centres closer than the tick height plus 2px) merge into one tick with a count. Clicking a merged tick jumps to its first mark.
* **P8.** The key pair is `⌘[` / `⌘]`. Stepping goes to the nearest mark above or below the top of the viewport and wraps around at the ends. A merged tick counts as separate marks. Near the bottom of the transcript, where the next mark cannot be scrolled to the top, stepping continues from the last mark stepped to. It is inactive on the Terminal tab, while a text field has focus, and when there are no marks.

* **P9. In the first version, with a marker in the transcript** (user, 2026-11-15). When the open session is a fork, it gets one extra tick for the message where it left its parent, and the transcript draws a line under that message: "forked from here, above is copied from (parent)", with a button that opens the parent at that message. The tick's jump lands on that line. See C13.

* **P1a. The lane's width is reserved only when the session has marks** (user, 2026-11-15). A session with no fork points, no bookmarks and no parent keeps today's layout. Consequences to design for:
  * Adding the first mark or removing the last narrows or widens every message by the lane's width, so text re-wraps and message heights change.
  * The transcript must keep the reader's place across that change: the message at the top of the viewport before the change is at the top after it.
  * Ticks are measured after the re-wrap has settled, not before.
  * The scroll-to-top and scroll-to-bottom buttons move left by the lane's width only while the lane is present.
  * A session that is a fork always has the parent mark (P9), so it always has the lane.

### Proposed, not shown in the prototype and not objected to

* **P4.** One shared, memoized, tested helper produces the marks for the ticks, the inline marker and the Tree (C6).
* **P10.** Ticks are not shown in branch view, because the jump would leave it (C7).
* **P11.** The stale tooltip and comment (A3) are reworded in neutral terms as part of the A1 change, not held for the ticks.

### Changes that stand on their own

A1, A2 and A3 are worth doing whether or not the ticks are built.
