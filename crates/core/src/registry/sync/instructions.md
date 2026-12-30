## Workspace and repos

- **Type & repo link:** switch type with `ccm workspace set-kind <kind>` (read any rules file it prints). For a repo-grouped type, `ccm workspace link <repo>` lists this workspace under one repo (never `kb`); `ccm workspace unlink` lists it on its own. Opening or removing worktrees changes neither.
- **Find a repo:** `ccm repo ls [text]`.
- **Read one:** `ccm repo read <repo>` prints a read-only copy under `read/`. Run it again for newer code; don't edit there.
- **Change, build or test one:** `ccm repo add <repo>` opens it in `worktrees/<repo>` on its own branch (`--as <dir>` for a second checkout; `ccm repo rm <dir>` drops it). Read its `AGENTS.md` (or `CLAUDE.md`) first.
- **Before the first push,** rename the branch: `git branch -m <name>`.
- **Main copy:** `ccm repo ls <repo> --path` is merge-only (never edit or commit directly there); use it only to install or run a repo's land or setup script.
- **Repos outside the catalog:** clone them into `scratch/`.
- **Guards:** obey guard refusals; follow the path a refusal names instead of routing around it, and tell the user if a refusal is wrong.
- **Todos:** `ccm todo add "<title>" --workspace` (or `--repo <repo>`, `--space <space>`, or `--parent <ref>` to inherit scope). Optional `--body "<details>"`, `--tag <tag>`, `--attach <path>`. List with `ccm todo ls --workspace` or `ccm todo ready --workspace`. Use `ccm todo reparent <ref> <parent-ref>` to move a subtree or `ccm todo reparent <ref> --root` to detach it. Finish or move workspace items and finish or release claims before archiving.

## Knowledge base

- **Search before exploring:** `ccm kb search <query>`, then `ccm kb show <note>`.
- **Update without asking:** `ccm repo add kb`, edit the notes, then `ccm kb land -m "<message>"` (checks, commits, rebases, pushes, and removes `worktrees/kb`).
