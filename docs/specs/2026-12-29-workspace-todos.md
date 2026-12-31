# Workspace todos and independent windows

## Problem and limits

A backlog needs explicit ownership, permanent completion history and clear archive refusals. People and agents share one local file. A user can browse several views across macOS Spaces without interrupting a chat. No remote sync, claim expiry, priorities, status field, multi-repo scope, compatibility decoder or chat routing from Todos.

## Store and CLI

- Strict UTC JSON with version 2 and items. Probe the version before decoding. Reject unknown fields, including nested records. Only a missing file means an empty store.
- Each item has a global six-digit lowercase hex ID, space, at most one repo or workspace UUID, title, optional body, tags, optional parent, blocked_by, optional claimed_by (workspace, optional session, at), optional done_at and done_by (optional workspace and session), notes, attachments, created_at and updated_at. Track change actor, note author, mutation and completion identities, original filenames and managed blob names separately. Unknown authors stay unknown. Historical UUIDs survive registry removal.
- Use ccm todo add, move, import, ls and ready with --space S, --repo R [--space S] or -w / --workspace [W]. Only ls and ready accept --all. No implicit scope. Import remaps external .git/todos.json IDs and deduplicates titles. Show and mutations resolve unique 4–6 digit prefixes across both tabs.
- A parent is an existing six-digit lowercase todo ID. Parent links form an acyclic forest across open and done items. Every child has exactly its parent’s space, repo and workspace. Roots omit parent on disk. Parent links and blockers are independent. Finishing or reopening a todo leaves its children attached and their states unchanged.
- `add --parent REF` inherits the active parent scope and rejects conflicting explicit scopes. `reparent REF PARENT-REF` attaches a subtree and adopts the destination scope. Refuse self, descendants and archived targets. `reparent REF --root` (alias `--none`) detaches in place. `move` detaches only across scopes. Both operations include finished items. `rm` refuses parents and lists their direct children.
- `show` names the parent and each direct child with its open or done state. Flat lists mark children with `[under:ID]`. JSON views include nullable parent and direct children IDs, independent of list filters.
- Repo lists include direct items and workspaces linked to that repo, active for open and including archived for --done. Repo ready excludes workspace items. Workspace lists include scoped items plus claims here (finishes here for --done), once each. Explicit workspace and archived browsing expose forced archive leftovers.
- A blocker counts only while present and open. Retain every edge through completion and check cycles across both tabs. Done records allow notes, attachments and tags. Only rm with the exact six-digit ID deletes an item. Garbage collection drops missing edges, dead claims and unused files.
- Inherit the first nonblank CCM, Claude, Antigravity or Codex session ID only for the calling workspace. Use --session for explicit attribution, shared Claude subagent IDs or OpenCode. Explicit targets work without a current directory.
- Only migrate-v2 reads centralized v1. Under both locks, validate, back up exact bytes as todos.v1.json without clobbering, normalize kind into #bug or #feature, preserve records and references, validate and atomically publish. Resume only with an identical backup. Keep eligible space and repo claims with migration time and no session. Report released claims including sessionless workspace claims. Valid v2 reruns are harmless.

## State and invariants

```mermaid
stateDiagram-v2
    [*] --> Open: add
    Open --> Claimed: claim
    Claimed --> Open: release, incompatible move or forced archive
    Open --> Done: finish as caller
    Claimed --> Done: finish as holder
    Done --> Open: reopen or Undo
    Done --> Claimed: Undo with eligible prior claim
```

| State | Operation | Result |
|---|---|---|
| Open | Claim | Active workspace in the same space. Workspace scope requires its own workspace and a session |
| Held | Same holder or adoption | Identical request does nothing. Same workspace may adopt a sessionless claim |
| Held | Different holder | Name holder and age. Require force unless stale. Validate destination even on force |
| Open or done | Move or reparent | Update the subtree atomically. Release incompatible claims. Archive Move also releases the workspace’s compatible claims |
| Open | Done | Copy claimant first, else caller. Clear claim, preserve files and edges |
| Done | Done | No write, revision change or receipt |
| Done | Reopen | Refuse archived owner. Clear finish, append history note and leave unclaimed |
| Reopened | Undo | Match the ownership the reopen left. Restore the finish with its actor and time, and drop the reopen’s note |
| Done | Undo | Match completion identity. Restore eligible claim without a note, report skipped restoration |
| Active workspace | Archive | Refuse open scoped items first, then claims from elsewhere, once per ID |
| Active workspace | Force archive | Keep scoped items open, release every claim held here |

Lock workspace, ordered repos, registry then todos. Check copy safety, automation and required sections on the authoritative path. Validate both states under lock. Record intent, publish the archive first and finish releasing matching claims before subsequent writes or restore. Distinguish committed cleanup failures from refusals. Unreadable data fails closed even with force.

Compare field bases or expected update time under lock. Report current value and actor on conflict. Merge unrelated changes. Confirm takeover against the displayed claim. Return guarded Undo receipts for actual changes to completion, scope, parent, release or tags. Check affected post-state and preserve unrelated notes and files. Never undo a different completion. Under the registry and todo locks, verify subtree membership, ownership and completion identities and the original destination before restoring the previous parent, scopes and eligible claims together. Reject stale Undo without writing.

## Desktop contract

- One Rune App<WindowShell> dispatches boxed typed controllers. Register capabilities, sizes, native menu functions, codecs and factories centrally. Bind every callback to the shell. Session hosts alone receive lifecycle, chat, first-send, homes and Open counts. Resume pending sends exactly once on eligible mount.
- Both kinds keep the app alive. Track one global focus sequence. Prefer Session for the single quit guard, then latest accepted focus. Oldest mounted shell handles Dock reopen with no visible windows. External links and notifications use live eligible Session handles or spawn one, even after window zero closes. Todos interactions never route chat or focus another window.
- Restore active-first typed envelopes with kind, placement, macOS Space and opaque state, including hosted sessions or Todos scope, tab, filters, dates, search, selection and split. No legacy decoder. A restored window opens as it was.
- Require matching local projects and `todos_nested` capabilities on attach and reconnect. Todo snapshots include parent IDs. Add with a parent and All inherits its scope. Reparent takes an ID and a nullable parent. Local todo commands use ordered writes off the UI and poller, numbered per-client replies and shared snapshots published before success. Watch atomic file replacements and registry changes, retain good data on errors and reload on reconnect. Never replay uncertain writes. No remote traffic. Only relevant changes redraw Todos.

## Interaction

- File › New Session Window (⌘N) and New Todos Window (⌘T) work from either kind. Each Todos launch creates an independent untabbed window on this Space, straight onto the originating Session’s local repo, else its workspace or space, and onto All from a Todos window. No picker opens; ⌘P changes the scope. Explicit popover links open directly at the workspace and optional selection.
- Titles read Todos — All or the scope name, disambiguated by space. Default 1040×720, minimum 640×420. List 340–480 points starting at 400, handle 6, detail at least 420. Below 766 use Return to drill in and Escape to go back.
- ⌘1 Open, ⌘2 Done, ⇧⌘A archived in picker, / or ⌘F search including filenames, F tag filter, ⌘K actions. Show distinct counts. Claimed first, then space and foldable repo groups, blocked last, newest change first. Mark external changes without reordering under the pointer. Done groups by completion date with author and range filter.
- Each pane has its own header: scope, Open/Done, search and New over the list; breadcrumb, ⋯ and Mark done or Reopen over the todo. Shared rows have a leading ring that shows claims and blocks, a full-strength two-line title and one muted fact line. A row’s one action shows under the pointer or keys. Done has an inert check and one-line title. A finished todo leaves the list at once and the next is selected. N New Todo (⌘Return creates, ⇧⌘Return creates another, a typed #tag becomes a chip), A Add Note, X Done or explicit Reopen, C Claim or Release, E title, T tags, M Move, B blocker. Plain keys yield to editors. Support file drop, paste, chooser and a window-local image lightbox.
- Keep drafts by window, ID and field through navigation and failures. Save on blur, Return for title or note, ⌘Return for body. Conflict choices Keep mine and Load theirs apply to the shown revision only. Resolve drafts before close or restart. ⌘Z prioritizes text, then the window’s acknowledged actions. The Undo pill sits in a strip under the list, shown only while there is an undo or a warning, names what ⌘Z takes back and has no timeout.
- A parent’s row ends in its children’s count (`3`, or `2/5` with some done) and a chevron. Parents start folded; press it or use → and ←, which from a child goes up to its parent. Children stand oldest first, stepped in on guide lines for three levels; a deeper row names its parent instead. Unfolded parents are part of the window’s saved state. A search or tag unfolds every parent that leads to a match, dims those that do not match, and forgets its own folds afterwards.
- A finished parent stays on Open, ticked and dim, while anything under it is open; its tick reopens it. A claimed child has its row under Claimed, naming its parent, and a second one in its place once the parent is unfolded. Headings count top-level rows, and the Open tab and picker count parents: a sub-todo counts under its parent. Done stays flat and names parents.
- The page links to the parent over the title, switching tab when only the other has it, and lists sub-todos under the text, open ones first. S or Add sub-todo opens a field: Return adds and stays for the next, Escape gives up, and it is read-only while one is stored. ⋯ has Move under todo…, which leaves out the todo, its descendants and its parent, and Make top-level.
- ⇧⌘T toggles the Session header Todos popover. Count the workspace union, omit zero, disable remote, open directly for a local main copy. Quick Add focuses on open, defaults to workspace, switches to repo with Tab and retains drafts per workspace on blur. Expand rows in place. Take over compares the shown holder.
- Popover and archive card list the workspace’s own todos before those claimed from elsewhere. Preflight todos before other UI refusals. Show three per group with expansion, Move to linked repo or space and Release, including bulk operations guarded by displayed IDs and ownership. Keep resolved rows for Undo. Keep workspace is default while blocked. Archive anyway explains retained items and released claims. At zero wait for Archive now and retry ordinary safety checks without force.

## Delivery and verification

1. Core, CLI, migration, local projects negotiation and truthful archive refusals. Run make test, make test-live, golden migration, state machine, crash, race, wire and landing recovery tests. For approved cutover close sessions and windows, land without todo closures, install both artifacts, verify daemon build, migrate once, check backup and counts and sync guidance before reopening.
2. Shell, Session controller and complete local backend. Test a non-host controller, reconnect, restart, focus and redraw isolation. Run make test, make test-live and make perf.
3. Todos controller, popover and interactive archive card. Run make test and make perf. Inspect dark and light 2× todos-open-detail, todos-done-drill, todos-popover and projects-blocked at wide, narrow and threshold sizes. Check Spaces, Dock, native tabbing, title timing, clipboard and notifications on the desktop.
