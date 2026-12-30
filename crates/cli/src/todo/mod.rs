mod args;

use anyhow::{ensure, Result};
use claude_code_manager_core::registry::{Registry, RegistryStore};
use claude_code_manager_core::store::paths;
use claude_code_manager_core::todos::{Actor, Change, NewTodo, Target, TodoStore, TodoView};
use std::process::ExitCode;

pub use args::Op;

pub fn run(op: &Op) -> Result<ExitCode> {
    crate::output::print(execute(op), op.json())
}

fn actor(reg: &Registry, workspace: Option<uuid::Uuid>, session: Option<&str>) -> Result<Actor> {
    let here = reg.resolve(std::path::Path::new("."), None).ok();
    let workspace = workspace.or(here);
    let session = if let Some(s) = session {
        ensure!(
            !s.is_empty() && s.trim() == s && !s.chars().any(char::is_control),
            "invalid session ID"
        );
        Some(s.to_owned())
    } else if workspace == here {
        crate::live::own_sessions(|key| std::env::var(key).ok()).next()
    } else {
        None
    };
    Ok(Actor { workspace, session })
}

fn execute(op: &Op) -> Result<String> {
    let dir = std::path::absolute(paths::default_config_dir())?;
    let store = TodoStore::new(&dir);
    let cwd = std::path::Path::new(".");
    let json = op.json();
    let registry = RegistryStore::new(&dir);
    let change = |item: &args::Item, action| -> Result<TodoView> {
        let actor = actor(&registry.load()?, None, item.session.as_deref())?;
        Ok(store.change(&item.reference, actor, action)?.item)
    };
    let item = match op {
        Op::Path { .. } => {
            let path = paths::todos_json(&dir);
            return if json {
                Ok(serde_json::to_string(&path)?)
            } else {
                Ok(path.display().to_string())
            };
        }
        Op::Ls { list, .. } | Op::Ready(list) => {
            let mut q = list.query(&registry.load()?)?;
            if let Op::Ls {
                wip, blocked, done, ..
            } = op
            {
                q.done = *done;
                q.wip = *wip;
                q.blocked = *blocked;
            } else {
                q.ready = true;
            }
            let rows = store.list(q)?;
            return if json {
                Ok(serde_json::to_string(&rows)?)
            } else {
                Ok(listing(&rows, list.full))
            };
        }
        Op::Show(item) if !json => {
            let (t, parent, children) = store.family(&item.reference)?;
            let mut lines = vec![row(&t, true, true, false)];
            if let Some(p) = parent {
                lines.push(format!("Parent: [{}] {}", p.id, p.title));
            }
            if !children.is_empty() {
                lines.push("Sub-todos:".to_owned());
                for child in children {
                    let state = if child.done_at.is_some() {
                        "done"
                    } else {
                        "open"
                    };
                    lines.push(format!("  [{}] [{state}] {}", child.id, child.title));
                }
            }
            return Ok(lines.join("\n"));
        }
        Op::Show(item) => store.show(&item.reference)?,
        Op::Add(new) => {
            let reg = registry.load()?;
            let target = new
                .target
                .specified()
                .then(|| new.target.target(&reg))
                .transpose()?;
            // Claim attribution needs the destination workspace. The store rechecks it under both locks.
            let target = match (&new.parent, target) {
                (Some(reference), None) if new.claim => {
                    store.show(reference)?.workspace.map(Target::Workspace)
                }
                (_, target) => target,
            };
            let workspace = match &target {
                Some(Target::Workspace(w)) if new.claim => Some(*w),
                _ if new.claim => Some(reg.resolve(cwd, None)?),
                _ => None,
            };
            store.add(NewTodo {
                title: &new.title.join(" "),
                target,
                parent: new.parent.clone(),
                actor: actor(&reg, workspace, new.session.as_deref())?,
                body: new.body.clone(),
                tags: &new.tag,
                after: &new.after,
                attachments: &new.attach,
                claim: new.claim,
            })?
        }
        Op::Edit {
            item,
            title,
            body,
            add_tag,
            rm_tag,
        } => change(
            item,
            Change::Edit {
                title: title.as_deref(),
                body: body.as_deref(),
                add: add_tag,
                remove: rm_tag,
            },
        )?,
        Op::Reparent { item, parent, .. } => change(item, Change::Reparent(parent.clone()))?,
        Op::Move { item, target } => change(item, Change::Move(target.target(&registry.load()?)?))?,
        Op::Note { item, text } => change(item, Change::Note(&text.join(" ")))?,
        Op::Block { item, blockers } => change(item, Change::Block(blockers))?,
        Op::Unblock { item, blocker_ref } => change(item, Change::Unblock(blocker_ref))?,
        Op::Claim {
            item, workspace, ..
        }
        | Op::Done { item, workspace } => {
            let reg = registry.load()?;
            let action = if let Op::Claim { force, .. } = op {
                Change::Claim { force: *force }
            } else {
                Change::Done
            };
            let w = if workspace.is_some() || matches!(op, Op::Claim { .. }) {
                Some(reg.resolve(cwd, workspace.as_ref().and_then(|w| w.as_deref()))?)
            } else {
                None
            };
            store
                .change(
                    &item.reference,
                    actor(&reg, w, item.session.as_deref())?,
                    action,
                )?
                .item
        }
        Op::Unclaim(item) => change(item, Change::Unclaim)?,
        Op::Attach { item, file } => change(item, Change::Attach(file))?,
        Op::Detach { item, blob } => change(item, Change::Detach(blob))?,
        Op::Reopen(item) => change(item, Change::Reopen)?,
        Op::Rm(item) => {
            let removed = store.rm(&item.reference)?;
            if !json {
                return Ok(format!("Deleted [{}] {}", removed.id, removed.title));
            }
            removed
        }
        Op::MigrateV2 { .. } => {
            let m = store.migrate_v2()?;
            if json {
                return Ok(serde_json::to_string(&m)?);
            }
            return Ok(format!(
                "{} {} todos. Released {} claims [{}]",
                if m.migrated {
                    "Backed up todos.v1.json and migrated"
                } else {
                    "No migration needed for"
                },
                m.count,
                m.released.len(),
                m.released.join(", ")
            ));
        }
        Op::Gc { .. } => {
            let result = store.gc()?;
            if json {
                return Ok(serde_json::to_string(&result)?);
            }
            return Ok(format!(
                "Cleared {} claims, dropped {} blockers, deleted {} attachments",
                result.cleared_claims.len(),
                result.dropped_blockers.len(),
                result.deleted_attachments.len()
            ));
        }
        Op::Import { file, target, .. } => {
            let result = store.import(file, target.target(&registry.load()?)?)?;
            if json {
                return Ok(serde_json::to_string(&result)?);
            }
            return Ok(format!(
                "Added {}, skipped {}, remapped {} edges, noted {} legacy claims",
                result.added.len(),
                result.skipped,
                result.remapped_edges,
                result.noted_legacy_claims
            ));
        }
    };
    if json {
        Ok(serde_json::to_string(&item)?)
    } else {
        Ok(row(&item, true, true, true))
    }
}

fn listing(items: &[TodoView], full: bool) -> String {
    let scope = items.first().is_some_and(|a| {
        items
            .iter()
            .any(|b| a.space != b.space || a.repo != b.repo || a.workspace != b.workspace)
    });
    items
        .iter()
        .map(|t| row(t, scope, full, true))
        .collect::<Vec<_>>()
        .join("\n")
}

fn row(t: &TodoView, scope: bool, full: bool, under: bool) -> String {
    let mut fields = vec![format!("[{}] {}", t.id, t.title)];
    if let Some(parent) = t.parent.as_ref().filter(|_| under) {
        fields.push(format!("[under:{parent}]"));
    }
    if scope {
        let mut label = t.space.clone();
        if let Some(id) = t.repo.or(t.workspace) {
            label.push('/');
            label.push_str(
                &t.repo_name
                    .clone()
                    .or_else(|| t.workspace_name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| id.to_string()),
            );
        }
        fields.push(format!("[{label}]"));
    }
    if let (Some(state), Some(c)) = (t.claim_state, &t.claimed_by) {
        let id = c.workspace;
        let owner = t
            .claimed_by_name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.to_string());
        let session = c
            .session
            .as_ref()
            .map(|s| format!("/{s}"))
            .unwrap_or_default();
        fields.push(format!("[{state}:{owner}{session}]"));
    }
    if let Some(at) = t.done_at {
        let by = t
            .done_by
            .as_ref()
            .map(|a| {
                [a.workspace.map(|w| w.to_string()), a.session.clone()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default();
        fields.push(format!(
            "[done {at} {}]",
            if by.is_empty() { "you" } else { &by }
        ));
    }
    if !t.unmet_blockers.is_empty() {
        fields.push(format!("[after:{}]", t.unmet_blockers.join(",")));
    }
    fields.extend(t.tags.iter().map(|tag| format!("#{tag}")));
    let mut lines = vec![fields.join(" ")];
    if full {
        if let Some(body) = &t.body {
            lines.push(body.clone());
        }
        lines.extend(t.notes.iter().map(|n| format!("{} {}", n.at, n.text)));
        lines.extend(
            t.attachments
                .iter()
                .map(|a| format!("{} ({})", a.display_name, a.path.display())),
        );
    }
    lines.join("\n  ")
}
