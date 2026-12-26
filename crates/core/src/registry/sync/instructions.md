## Workspace and repos

Your session starts in a workspace. Repos you change are in `worktrees/`; repos you only read are in `read/`.

- **Type:** `ccm workspace get` shows what this workspace is. When the work becomes something else, such as a case that now needs a code change, switch it yourself with `ccm workspace set-kind <kind>` and read the rules file it prints. Stay in this workspace.
- **Repo it is listed under:** `ccm workspace link <repo>` lists this workspace under a repo. `ccm workspace unlink` lists it on its own, such as when the work grows to several repos. Opening or removing worktrees changes neither.
- **Existing work:** before starting something new, look for it with `ccm workspace ls <text>` or `--repo <repo>`. If another workspace covers it, tell the user instead of starting a second one.
- **Find a repo:** `ccm repo ls [text]`.
- **Read one:** `ccm repo read <repo>` prints a private copy of the latest code. Run it again when you need newer code. Don't edit there.
- **Change, build or test one:** `ccm repo add <repo>` opens it in `worktrees/<repo>` on its own branch. Read its `AGENTS.md` first.
- **Before the first push,** rename the branch: `git branch -m <name>`.
- **Main copy:** `ccm repo ls <repo> --path`, only to install from.
- **Repos outside the catalog:** clone them into `scratch/`.
- **Pending work:** `ccm todo feature "<title>" --workspace`. Archiving waits until these are done.

## Knowledge base

- **Search before exploring:** `ccm kb search <query>`, then `ccm kb show <note>`.
- **Update without asking:** `ccm repo add kb`, edit the notes, then `ccm kb land -m "<message>"`.
