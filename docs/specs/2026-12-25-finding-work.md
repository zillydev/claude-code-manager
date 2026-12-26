# Finding sessions and workspaces

Builds on [Workspaces and repos](2026-12-23-workspaces-and-repos.md) and [Workspace types](2026-12-25-workspace-types.md).

## Problem

`ccm sessions --project` matches folder paths and labels results with the folder's name. A workspace's folder is an ID, so neither works for sessions started in one. `ccm workspace ls` finds nothing by repo and does not show what is being worked on, so an agent cannot tell that someone has already started the same work.

## Non-goals

- Which sessions edited a repo: `ccm session files` answers that for one session.
- Searching inside workspace notes: `ccm sessions find` covers what was discussed.

## Sessions

`--project` is replaced in every `ccm sessions` command by four filters that combine:

```text
--repo <repo>         sessions in workspaces linked to this repo or with it open
--workspace <ref>     sessions in one workspace
--kind <kind>         sessions in workspaces of this type
--space <space>       sessions in one space
```

- References resolve as everywhere else in `ccm`, over active and archived workspaces and repos. A repo name held in two spaces covers both unless `--space` chooses. A miss fails with the closest names and never returns an unfiltered result.
- A session belongs to the workspace whose folder, or one of whose `former_paths`, contains the folder it started in; the longest match wins.
- **`former_paths`** is an optional list on a workspace in `registry.json`: absolute folders where the same work lived before it had this one. They need not exist, are used only to match and continue sessions, and may not lie inside another workspace's folder or former folder. The app matches its session list the same way. Only a migration writes them. `former_paths` lists every spelling recorded for the workspace, including paths through symbolic links.
- **Continuing one after its folder moved:** when the recorded folder is missing, the CLI starts in the same subfolder of the workspace, else in the workspace's own folder. An archived workspace is refused with the command that brings it back. The CLIs find a session by its ID, so its history comes along. Codex resumes a thread in the folder it recorded, so it is told the new one.
- **Sessions outside every workspace:** `--repo` also matches those with a path component equal to the repo's name or one of its aliases, ignoring case. A name no repo has still works when such a folder exists. The other three filters never match them.
- **Labels:** `<repo> · <name>` for a `by_repo` workspace linked to a repo, otherwise the workspace's name, or *New <kind>* while it has none. A session outside every workspace shows its folder's name.
- **SQL:** the `project` column becomes `workspace` (that label's name part, or the folder's name), `repos` (those open in it, comma-separated), `kind` and `space`, in every view that has it. `cwd` stays. Saved reports group by `workspace`. `sessions schema` documents them with a worked query for each.
- The registry is read on each command and never stored in the session cache, so renames, new links and changed types apply to old sessions at once. An unreadable registry gives a warning and folder names; a filter that needs it fails.

## Workspaces

```text
ccm workspace ls [<text>] [--repo <repo>] [--kind <kind>] [--space <space>] [--archived]

NAME              TYPE      REPOS                    SESSIONS    LAST
Webhook retries   feature   proxy, deploy-config     1 running   2m
Checkout timeout  case      -                        3           5h
```

- `<text>` matches names, aliases and the names of the linked and open repos. `REPOS` lists the open ones. Rows are ordered by last session activity, then by creation. A space column appears when more than one space is listed.
- `SESSIONS` shows how many are running, or else how many exist. It asks a running daemon and never starts one. `LAST` comes from the session store. If either cannot be read, that column shows `?` and the list still prints.
- `--json` has the ID, path, aliases and full lists. `ccm workspace get` prints the same details for one workspace, one per line, including its linked repo (`linked_repo` and `linked_repo_name` in `--json`), its path and its running sessions' IDs.
- **`ccm session ls`** shows the workspace's label in place of its folder, and the folder elsewhere.

`ccm`'s instruction block gains:

```markdown
- **Existing work:** before starting something new, look for it with `ccm workspace ls <text>` or `--repo <repo>`. If another workspace covers it, tell the user instead of starting a second one.
```

## Verification

- Each filter alone and combined, with archived workspaces, a repo in two spaces, a renamed repo and workspace, a repo linked or opened after the session started, one linked with nothing open, one only read, former folders that exist, are gone and clash, and folders from before workspaces, including `<repo>/worktrees/<branch>` and `<feature>/worktrees/<repo>`.
- A miss, an unreadable registry, no registry at all, and `--root` pointing at another store.
- `workspace ls` with no daemon, a running one and a session store that is being written; under 300 ms with 200 workspaces and 3,000 sessions, warm.
- Every saved report and every example in `sessions schema` runs. The `session-read` and `session-run` skills and the README name no removed flag or column.
- **Gate:** `make test`.
