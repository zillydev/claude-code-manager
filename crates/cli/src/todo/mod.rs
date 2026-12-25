mod args;

use anyhow::Result;
use claude_code_manager_core::store::paths;
use claude_code_manager_core::todos::{Change, Kind, NewTodo, TodoStore, TodoView};
use std::process::ExitCode;

pub use args::Op;

pub fn run(op: &Op) -> Result<ExitCode> {
    crate::output::print(execute(op), op.json())
}

fn execute(op: &Op) -> Result<String> {
    let dir = std::path::absolute(paths::default_config_dir())?;
    let store = TodoStore::new(&dir);
    let cwd = std::path::Path::new(".");
    let json = op.json();
    let change = |item: &args::Item, action| store.change(cwd, &item.reference, action);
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
            let mut q = list.query();
            if let Op::Ls { wip, blocked, .. } = op {
                q.wip = *wip;
                q.blocked = *blocked;
            } else {
                q.ready = true;
            }
            let rows = store.list(cwd, q)?;
            return if json {
                Ok(serde_json::to_string(&rows)?)
            } else {
                Ok(groups(&rows, list.full))
            };
        }
        Op::Show(item) => store.show(&item.reference)?,
        Op::Bug(new) | Op::Feature(new) => store.add(
            cwd,
            NewTodo {
                title: &new.title.join(" "),
                kind: if matches!(op, Op::Bug(_)) {
                    Kind::Bug
                } else {
                    Kind::Feature
                },
                target: new.target.target(),
                body: new.body.clone(),
                tags: &new.tag,
                after: &new.after,
                attachments: &new.attach,
                claim: new.claim,
            },
        )?,
        Op::Edit {
            item,
            title,
            body,
            kind,
            add_tag,
            rm_tag,
        } => change(
            item,
            Change::Edit {
                title: title.as_deref(),
                body: body.as_deref(),
                kind: *kind,
                add: add_tag,
                remove: rm_tag,
            },
        )?,
        Op::Move { item, target } => change(item, Change::Move(target.target()))?,
        Op::Note { item, text } => change(item, Change::Note(&text.join(" ")))?,
        Op::Block { item, blockers } => change(item, Change::Block(blockers))?,
        Op::Unblock { item, blocker_ref } => change(item, Change::Unblock(blocker_ref))?,
        Op::Claim {
            item,
            workspace_ref,
            force,
        } => change(
            item,
            Change::Claim {
                workspace: workspace_ref.as_deref(),
                force: *force,
            },
        )?,
        Op::Unclaim(item) => change(item, Change::Unclaim)?,
        Op::Attach { item, file } => change(item, Change::Attach(file))?,
        Op::Detach { item, blob } => change(item, Change::Detach(blob))?,
        Op::Done(item) => {
            let result = store.done(&item.reference)?;
            if json {
                return Ok(serde_json::to_string(&result)?);
            }
            let mut lines = vec![format!(
                "Done [{}] {}",
                result.removed.id, result.removed.title
            )];
            lines.extend(
                result
                    .unblocked
                    .iter()
                    .map(|t| format!("Unblocked [{}] {}", t.id, t.title)),
            );
            return Ok(lines.join("\n"));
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
            let result = store.import(cwd, file, target.target())?;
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
        Ok(row(&item, true, true))
    }
}

fn groups(items: &[TodoView], full: bool) -> String {
    let scope = items.first().is_some_and(|a| {
        items
            .iter()
            .any(|b| a.space != b.space || a.repo != b.repo || a.workspace != b.workspace)
    });
    let mut lines = Vec::new();
    for (kind, label) in [(Kind::Bug, "Bugs"), (Kind::Feature, "Features")] {
        let rows = items.iter().filter(|t| t.kind == kind);
        lines.push(format!("{label} ({}):", rows.clone().count()));
        lines.extend(rows.map(|t| row(t, scope, full)));
    }
    lines.join("\n")
}

fn row(t: &TodoView, scope: bool, full: bool) -> String {
    let mut fields = vec![format!("[{}] {}", t.id, t.title)];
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
    if let (Some(state), Some(id)) = (t.claim_state, t.claimed_by) {
        let owner = t
            .claimed_by_name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.to_string());
        fields.push(format!("[{state}:{owner}]"));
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
        lines.extend(t.attachments.iter().map(|a| a.path.display().to_string()));
    }
    lines.join("\n  ")
}
