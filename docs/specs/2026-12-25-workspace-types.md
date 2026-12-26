# Workspace types

Adds types to [Workspaces and repos](2026-12-23-workspaces-and-repos.md) and [Harness, kb and guards](2026-12-23-harness-kb-guards.md). Everything there holds unless this file says otherwise.

## Problem

Work that ends in merged code, an investigation that ends in an answer, and an open-ended experiment start from different files, follow different rules and are looked for in different places. Telling them apart by which repos happen to be open guesses wrong, for example when a case opens a repo to test a PR.

Each workspace has a **type**, such as feature, case or spike. A space's harness defines its types. Changing a workspace's type keeps its folder, sessions, repos and IDs.

## Non-goals

- Closing as a step apart from archiving.
- Changing a type automatically, for instance when a repo is opened.
- Naming any type in `ccm`'s source: test fixtures may, production code may not.

## Harness

```text
kinds/<kind>/template/     copied into each new workspace of this type
kinds/<kind>/rules.md      optional; read by every agent in a workspace of this type
```

```toml
[kinds.feature]
title   = "Features"
by_repo = true

[kinds.case]
title         = "Cases"
default       = true
archive_needs = "Verdict"
```

- A type's key matches `[a-z][a-z0-9-]*` and has a `title` and a `template/`. Sections appear in the order the file lists them. The root `template/` does not exist.
- `default` marks the one type used when nothing chooses another. At most one type has `by_repo`: it is grouped by repo in the app and is the type of work started under a repo other than the kb.
- `archive_needs` names a `##` section of the workspace's `AGENTS.md` that must have text before archiving.
- `space add` and `space sync` save each type's key, title and settings under `spaces.<space>.kinds` in `registry.json`, so the app reads one file. `space.toml` errors, `doctor` and the harness's pre-commit check cover all of the above.

## Commands

```text
ccm workspace create [--kind <kind>] …
ccm workspace set-kind <kind> [<ref>]
ccm workspace ls [--kind <kind>] …
```

- Every workspace has a `kind` in `registry.json`. `ls` and `get` show it. An unknown kind fails and lists the space's kinds.
- **`set-kind`** works on active workspaces, under the registry lock:
  1. Add the new type's template files that the workspace lacks. Existing files are never changed, except that `AGENTS.md` gains any `##` section it lacks, at the end, with the template's text.
  2. Save the kind, clearing `linked_repo` when the new type is not `by_repo`, then deliver the new type's rules and remove the old type's.
  3. Print the path of the new type's `rules.md`, if it has one, so a running session can read it.

  A failure before the save changes nothing it cannot undo. Setting the current kind again repairs missing files and rules.
- **`archive`** gains a check between its steps 1 and 2: refuse when the `archive_needs` section is missing, or holds only blank lines and HTML comments, naming the file and section. `--force` skips this check and the todo check; it never skips step 1.
- A session cannot start in a current or former folder of an archived workspace, even with the spawn overrides. Unarchive the workspace and start from its current root.
- A kind the harness no longer defines stays valid on existing workspaces: they list, open, archive and change type, with no type rules and no `archive_needs`.

## Rules delivery

The type's rules come after the space's `rules.md` and before the workspace's `AGENTS.md`: `w/<id>/.claude/rules/<kind>.md` for Claude Code, printed at session start for Codex, and inside the plugin copy for Antigravity.

`ccm`'s instruction block gains:

```markdown
- **Type:** `ccm workspace get` shows what this workspace is. When the work becomes something else, such as a case that now needs a code change, switch it yourself with `ccm workspace set-kind <kind>` and read the rules file it prints. Stay in this workspace.
- **Repo it is listed under:** `ccm workspace link <repo>` lists this workspace under a repo. `ccm workspace unlink` lists it on its own, such as when the work grows to several repos. Opening or removing worktrees changes neither.
```

## App

```text
ACME · FEATURES
  ▾ proxy
      Proxy headers                    2d
    Webhook retries                    2m
  ▸ 37 more repos
ACME · CASES
    Checkout timeout                   3h
```

- **One section per type,** in the harness's order, titled `<SPACE> · <TITLE>`, or `<TITLE>` alone under a space pill. **Projects**, **Several repos** and **Investigations** do not exist. A type with nothing to show has no section.
- **The `by_repo` section** lists repos with the workspaces linked to them under them, then that type's other workspaces as plain rows, whatever repos they have open, then the folded repos. Other types are plain rows, whatever repos they have open.
- **Rows show the workspace's name, never its repos.** Everywhere outside the selector, labels keep `<Repo> · <Workspace>` for a `by_repo` workspace linked to a repo.
- **Selecting a repo** filters to the workspaces under it. The kb is never listed.
- **+ New** under a repo uses the `by_repo` type; under a space, the `default` type. The start screen shows the type as a chip that switches it before the first send, and keeps the draft. Unfiltered, the popover's **New** section has one row per space and type, such as "Case in Acme".
- **⋯ → Change type** lists the space's other types. The row moves to its new section and stays selected.
- **⋯ → Link to repo, Change repo, Unlink from repo** set the repo an active `by_repo` workspace is listed under. The first two open a list of its space's active repos, those open in the workspace first, then by name. Typing finds a repo by name or alias, ↑↓ move, ↵ links and esc goes back to the rows. The row moves under the repo, unfolding it, or out of it, and stays selected and in view. A refusal is said under the rows.
- **Untitled** workspaces read *New case*, from the type's key.
- **An archive refusal** for an empty section reads "Verdict is empty" with the file's path, and offers **Archive anyway**.
- A kind the harness no longer defines gets a section titled with its key, after the others.

## Harness contents

- **`acme`-style work spaces:** `feature` and `case`. **Personal spaces:** `feature` and `spike`. Each has the starting files and rules its work had before workspaces: a case starts with Ask, Verdict, Changes and Links, a spike with Question, Verdict, Experiments and Links, and a feature with Goal, How to verify, Not tested, Status and Links, plus `verify.sh`.
- The `investigate` skill goes. Its content is the case's and the spike's `rules.md`, and the space's `rules.md` keeps only how to choose a type.
- Open items are workspace todos in every type. Finding an existing workspace by its ID, evidence for each claim, and approval before outward actions stay.
- An agent that finds a code change is needed switches the workspace to `feature` and makes it there, without asking first. Merging and prod writes keep their approvals.

## Verification

- **Core:** every `[kinds]` error; `create` with each kind and none; `set-kind` both ways, twice, interrupted between steps, with the user's own file in the way, and with two running at once; the archive check with a missing, blank, comment-only and filled section, `--force`, and uncommitted work still refusing; a kind removed from the harness.
- **Live:** each real CLI, in a workspace of each type, names a marker from that type's rules and none from the other's, and switches type when its task turns into a code change.
- **App:** picture cases for all spaces, one space, a case with a repo open, 40 repos, the start screen's chip, Change type, the list of repos to link to and the new refusal; New in each type end to end; a change of type made by the CLI while the selector is open.
- **Gates:** `make test`, `make perf`, `make test-live`, and each harness's own `make test`.
