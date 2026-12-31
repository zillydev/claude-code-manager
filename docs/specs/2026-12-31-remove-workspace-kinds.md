# Workspaces without types

Every workspace in a space shares one uniform model. An automation is a workspace with an automation record (`automation = true`), not a separate workspace type.

## Problem

Workspace types coupled sidebar grouping (`by_repo`) with starter files and rules. Repo-scoped questions, brainstorms, audits, and debates had to become `feature` workspaces to live under their repo, type switching was rare, and pre-seeded `AGENTS.md` templates injected empty headings into every turn's system prompt while leaving long workspaces without clear current-state boundaries.

## Non-goals

- Changing how spaces, repos, worktrees, or `linked_repo` work.
- Changing how automations schedule, run, pause, report, or archive.
- Adding an archive gate or character-count check on `AGENTS.md`.

## Harness and scaffolding

```text
space.toml    # clone, github_account, optional kb, optional protected_files
rules.md      # space rules read by every agent in the space
```

- Harnesses carry no `[kinds.*]` tables, `kinds/` directory, `template/` directory, `automation/` directory, or `automation-kind` file.
- **`ccm` owns workspace scaffolding:** `ccm workspace create` creates empty `notes/` and `scratch/` directories and no `AGENTS.md`. `ccm automation init` creates a new automation workspace with `state/`, `scratch/`, starter `AGENTS.md`, `run.sh`, and `automation.toml` (`Creation::prepare`).
- **`ccm` owns shared guidance:** `sync/instructions.md` carries the workspace `AGENTS.md` contract, prior-work search, and repo linking (`ccm workspace link`/`unlink` without `set-kind`). Built-in automation rules (`sync/automation.md`) deliver to every automation workspace across all spaces.
- **Transitional compatibility:** `SpaceConfig::parse`, `catalog`, `guard/mod.rs`, `workspace create`, `automation init`, and `ccm repo land` accept and ignore legacy `[kinds.*]`, `kinds/`, and `automation-kind` on existing harnesses so `ccm` can land before `workbench` and `lab`. `ccm space doctor` warns when a harness still defines legacy kinds.
- **Workspace `AGENTS.md` contract** (in `sync/instructions.md`): before your first report, create `AGENTS.md` in the workspace root and rewrite it before each later report with `## Context` (the ask and what counts as done), `## Status` (the answer, or where each branch stands and the next step), and `## Links`. It loads on every session — keep it short and current-state only, with history, evidence, drafts, and logs in `notes/` behind a link. Name the workspace in the words someone would search. Existing workspaces keep their files as they are.

## Registry, delivery, CLI, and SQL

| Surface | Behavior |
|---|---|
| `registry.json` | Spaces store `root`, `harness`, `kb`; workspaces store no `kind`. Loading consumes and discards only legacy `kinds`/`kind` keys while keeping `deny_unknown_fields` for other keys and version 1 checks; saving omits them. |
| `ccm workspace create` | No `--kind`. Ordinary `--repo kb` opens an unlinked checkout; `ccm automation init --repo kb` is rejected. |
| `ccm workspace link` / `unlink` | Allowed on any active workspace (never `kb`, never an archived repo). |
| `ccm workspace ls` / `get` | No `--kind` filter and no `TYPE` column. |
| `ccm workspace set-kind` | Removed (along with `kinds.rs` and `template.rs`). |
| `ccm space sync` / delivery | OpenCode (`opencode_config`, `workspace_rules`, `session_context`) and global hooks (`sync/global.rs`, `sync/codex.rs`) deliver built-in automation rules when `automation == true` (passing creation intent into initial `deliver` in `open.rs` before `automations().draft(id)`). `Outputs::apply` prunes tracked stale kind-rule files without touching user edits; archived workspaces refresh on unarchive. |
| Worktree-cwd hook (`sync/mod.rs`) | Both normal and Claude long-path fallback branches point to `w/<id>/AGENTS.md` only when that file exists, always keeping the space pointer. |
| `ccm sessions` / SQL | No `--kind` flag; no `kind` column in `sessions`, `turns`, `calls`, `children` (both union branches), `board`, `prompts`, `replies`, `questions`, `events`, `workflows`, `swarms`, `commands`, or `failures`, nor in `report.rs` schema or saved queries. Preserves `turn_kind`, `child_kind`, and `post_kind`. Labels show `<Repo> · <Workspace>` whenever `linked_repo` is set, and `New automation` / `New workspace` when untitled. |
| `ccm automation` CLI | JSON outputs in `crates/cli/src/automation/mod.rs` omit `kind`. |

## App UI

Sessions and Automations remain separate pickers (`Data::part_projects`) rendered by one layout builder:

```text
PERSONAL                                   EMERGENT
▾ claude-code-manager          7 · 2m          trinity l3 retention triage   14m
│   Remove workspace kinds         2m          remoto-industrial email       2h
    Discretescroll rewrite         3h          litellm-retirement            1d
▾ kuukan                       1 · 4d      ▾ integration-proxy            1 · 6d
│   Audit yabai rewrite            4d      │   Integration proxy cloudflare  6d
▸ 54 more repos                            ▸ 41 more repos
```

- **One recency-ordered list per space:** Repos (sorted by newest linked workspace) and unlinked workspaces interleave by recency under `<SPACE>` (no section header under a single space pill), followed by folded idle repos (`▸ N more repos`). No `· AUTOMATIONS` sub-header; in Automations, repo-linked and unlinked automations share the same layout.
- **`+ New` popover:** Unfiltered lists one row per space (`Workspace in Personal`, `Workspace in Emergent`); typing a repo name offers `Workspace in <repo>`.
- **Start screen:** No type chip; only the place selector (`New workspace in <Place>`).
- **Workspace `⋯` menu:** No `Change type`. Every active workspace offers `Link to repo` / `Change repo` / `Unlink from repo`.
- **Untitled workspaces:** *New automation* when `automation == true`, otherwise *New workspace*.
- **Wire (`wire::PROJECTS`):** `ProjectsDoc` omits `kinds`, `automation_kind`, and `kind`; `ProjectAction` drops `SetKind` and `CreateWorkspace.kind`. Bump `wire::PROJECTS` (local-only transport; coordinated daemon and app restart on merge).

## Space harnesses (`workbench` and `lab`)

- Both drop `[kinds.*]`, `kinds/`, and `automation-kind` (`workbench`) / `verify.sh` (`lab`).
- **`workbench/rules.md`:** Drops `Types:` / `set-kind` and text moved to `sync/instructions.md`; keeps `UNVERIFIED` tagging, keeping only reproducing files in `scratch/`, showing a spec and waiting for go-ahead on new projects, linking when work becomes a change to one repo, and splitting Definition of Done into "when you changed code" vs "when the work ends in an answer".
- **`lab/rules.md`:** Drops `Workspace type` / `set-kind` and `./verify.sh` filename; folds in ID lookup, the alias table (`t<num>`, `pd<num>`, `pr-<repo>-<num>`, `slack-p<digits>`), one-cause-one-workspace dedup, Trinity/PagerDuty KB pointers, drafts in `notes/` before posting, logging prod mutations (what, target, IST time, read-back, rollback) in `notes/changes.md` linked from `AGENTS.md`, rerunnable checks in one script logged to `notes/`, and code vs answer Definition of Done. Updates `BUDGETS` (kept below the old combined 9,809-byte case total), `Makefile`, and replaces `ccm_has_types()` probes in `tests/test_rules.py` and `workbench/tests/test_harness.py`.
- **Docs & skills:** Update `skills/session-run/SKILL.md`, `skills/session-read/across-sessions.md`, `FEATURES.md`, `crates/cli/README.md`, and retire/update `2026-12-25-workspace-types.md`, `2026-12-25-finding-work.md`, and automations specs.

## Verification

- **Core, CLI & Query (`make test`):** Legacy `space.toml`/`kinds/` tolerance + `doctor` warning; `registry.json` legacy `kinds`/`kind` consumption + strict rejection of other unknown fields; `workspace create` creating `notes/`+`scratch/` without `AGENTS.md`; `automation init` delivering built-in automation rules on initial creation; `Outputs::apply` pruning tracked stale kind rules while preserving edited files; conditional `w/<id>/AGENTS.md` pointer in both worktree-cwd hook branches; `--repo kb` and archived-repo link checks; all SQL views without `kind`.
- **Client (`make test-client` + pictures):** Pinned targets in `screenshots/remove-workspace-kinds/`; Sessions, Automations, and Todos pickers with recency-interleaved repos and unlinked workspaces; `+ New` per-space and repo rows; start screen without type chip; `⋯` menu without `Change type`; `wire::PROJECTS` version test.
- **Harnesses & landing:** `make test` in `workbench` and `lab` against the built `ccm` binary. Land `claude-code-manager` first (rebuild/install `ccm` + app, restart daemon), then land `workbench` and `lab` (each runs `ccm space sync`).
