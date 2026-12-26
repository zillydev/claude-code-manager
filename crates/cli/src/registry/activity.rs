use super::Workspaces;
use crate::{live, Cli};
use anyhow::{anyhow, ensure, Context, Result};
use chrono::{DateTime, Utc};
use claude_code_manager_core::{
    registry::{Registry, SessionIndex, Work, WorkFilter},
    store::paths,
};
use claude_code_manager_orch::{
    client,
    protocol::{LsSpec, Response},
};
use claude_code_manager_query::Store;
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path, time::Duration};
use uuid::Uuid;

#[derive(Default)]
struct History {
    ids: Vec<String>,
    last: Option<String>,
}

fn history(cli: &Cli, index: &SessionIndex<'_>) -> Result<HashMap<Uuid, History>> {
    let roots = cli.session_roots()?;
    let cache = cli
        .cache_dir
        .clone()
        .or_else(paths::default_cache_dir)
        .context("no session cache")?;
    let mut store = Store::open(&roots, &cache)?;
    let mut map = HashMap::<Uuid, History>::new();
    for session in store.activity()? {
        if let Some(id) = index.owner(Path::new(&session.cwd)) {
            let h = map.entry(id).or_default();
            if session.last > h.last {
                h.last = session.last;
            }
            h.ids.push(session.id);
        }
    }
    Ok(map)
}

fn running(index: &SessionIndex<'_>, deadline: Duration) -> Result<HashMap<Uuid, Vec<String>>> {
    let mut map = HashMap::<Uuid, Vec<String>>::new();
    let cfg = live::config()?;
    if !client::running(&cfg).map_err(|e| anyhow!(e))? {
        return Ok(map);
    }
    let spec = LsSpec {
        live: true,
        limit: None,
    };
    let Response::Listing(list) =
        client::listing(&cfg, spec, Some(deadline)).map_err(|e| anyhow!(e))?
    else {
        anyhow::bail!("no listing from session daemon")
    };
    for row in list.sessions {
        if row.state.busy() {
            if let Some(id) = index.owner(Path::new(&row.cwd)) {
                map.entry(id).or_default().push(row.session);
            }
        }
    }
    Ok(map)
}

/// Refuses while a session other than the caller's works in `id`, whose folders an archive would remove under it.
pub(super) fn check_idle(reg: &Registry, id: Uuid) -> Result<()> {
    if reg.workspaces[&id].archived_at.is_some() {
        return Ok(());
    }
    let mut busy = running(&reg.session_index(), Duration::from_secs(5))
        .with_context(|| {
            format!("cannot tell whether sessions still work in {id}. Try again, or run ccm daemon reload first")
        })?
        .remove(&id)
        .unwrap_or_default();
    let own: Vec<_> = live::own_sessions(|k| std::env::var(k).ok()).collect();
    busy.retain(|session| !own.contains(session));
    ensure!(
        busy.is_empty(),
        "sessions are still working in {id}: {}. Wait for them with ccm session wait, answer what they ask with ccm session answer, or end them with ccm session close, then archive again",
        busy.join(", ")
    );
    Ok(())
}

struct Row<'a> {
    id: Uuid,
    work: &'a Work<'a>,
    history: Option<History>,
    running: Option<Vec<String>>,
}

fn joined(names: &[&str]) -> String {
    if names.is_empty() {
        "-".into()
    } else {
        names.join(", ")
    }
}

impl Row<'_> {
    fn last(&self) -> Option<&str> {
        self.history.as_ref()?.last.as_deref()
    }

    fn age(&self) -> String {
        let Some(ts) = self.last() else {
            return if self.history.is_none() { "?" } else { "-" }.into();
        };
        let Ok(time) = DateTime::parse_from_rfc3339(ts) else {
            return "?".into();
        };
        let seconds = (Utc::now() - time.to_utc()).num_seconds().max(0);
        match seconds {
            0..60 => format!("{seconds}s"),
            60..3600 => format!("{}m", seconds / 60),
            3600..86400 => format!("{}h", seconds / 3600),
            _ => format!("{}d", seconds / 86400),
        }
    }

    fn count(&self) -> String {
        match &self.running {
            None => "?".into(),
            Some(ids) if !ids.is_empty() => format!("{} running", ids.len()),
            _ => self
                .history
                .as_ref()
                .map_or_else(|| "?".into(), |h| h.ids.len().to_string()),
        }
    }

    fn json(&self) -> Result<Value> {
        let mut view = super::view(self.id, self.work.workspace)?;
        view["linked_repo_name"] = json!(self.work.linked_repo);
        view["repo_names"] = json!(self.work.repos);
        view["sessions"] = json!(self.history.as_ref().map(|h| &h.ids));
        view["running"] = json!(self.running);
        view["last"] = json!(self.last());
        Ok(view)
    }

    fn detail(&self) -> String {
        let w = self.work.workspace;
        let ids = |v: Option<&Vec<String>>| {
            v.map_or_else(
                || "?".into(),
                |ids| joined(&ids.iter().map(String::as_str).collect::<Vec<_>>()),
            )
        };
        format!("Name    {}\nType    {}\nSpace   {}\nID      {}\nPath    {}\nAliases {}\nLinked  {}\nRepos   {}\nStatus  {}\nSessions {}\nRunning {}\nLast    {}",
            self.work.name,w.kind,w.space,self.id,w.path.display(),ids(Some(&w.aliases)),self.work.linked_repo.unwrap_or("-"),joined(&self.work.repos),
            if w.archived_at.is_some(){"archived"}else{"active"},self.count(),ids(self.running.as_ref()),self.age())
    }
}

fn table(rows: &[Row<'_>]) -> String {
    let multiple = rows
        .iter()
        .any(|r| r.work.workspace.space != rows[0].work.workspace.space);
    let mut lines = vec![["NAME", "TYPE", "REPOS", "SESSIONS", "LAST"]
        .map(str::to_owned)
        .to_vec()];
    if multiple {
        lines[0].insert(0, "SPACE".into());
    }
    for row in rows {
        let w = row.work;
        let mut line = vec![
            w.name.clone(),
            w.workspace.kind.clone(),
            joined(&w.repos),
            row.count(),
            row.age(),
        ];
        if multiple {
            line.insert(0, w.workspace.space.clone());
        }
        lines.push(line);
    }
    let widths: Vec<_> = (0..lines[0].len())
        .map(|i| {
            lines
                .iter()
                .map(|l| l[i].chars().count())
                .max()
                .unwrap_or_default()
        })
        .collect();
    lines
        .into_iter()
        .map(|line| {
            line.into_iter()
                .zip(&widths)
                .map(|(s, width)| format!("{s:width$}"))
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Workspaces {
    pub(super) fn activity(&self, cli: &Cli, reg: &Registry, one: Option<Uuid>) -> Result<String> {
        let index = reg.session_index();
        let mut ids = if let Some(id) = one {
            vec![id]
        } else if let super::Op::Ls {
            text,
            space,
            kind,
            repo,
            archived,
        } = &self.op
        {
            let filter = WorkFilter {
                repo: repo.clone(),
                kind: kind.clone(),
                space: space.clone(),
                workspace: None,
            };
            let chosen = reg.select_work(&filter, Path::new("."), std::iter::empty())?;
            chosen
                .workspaces
                .into_iter()
                .filter(|id| {
                    let work = &index.work[id];
                    let w = work.workspace;
                    w.archived_at.is_some() == *archived
                        && text.as_deref().is_none_or(|q| {
                            w.matches(q)
                                || work
                                    .repos
                                    .iter()
                                    .chain(&work.linked_repo)
                                    .any(|r| r.to_lowercase().contains(&q.to_lowercase()))
                        })
                })
                .collect()
        } else {
            anyhow::bail!("expected a workspace listing")
        };
        let mut past = history(cli, &index).ok();
        let mut live = if cli.root_flags().is_empty() {
            running(&index, Duration::from_millis(150)).ok()
        } else {
            Some(HashMap::new())
        };
        let mut rows = ids
            .drain(..)
            .map(|id| Row {
                id,
                work: &index.work[&id],
                history: past.as_mut().map(|h| h.remove(&id).unwrap_or_default()),
                running: live.as_mut().map(|m| m.remove(&id).unwrap_or_default()),
            })
            .collect::<Vec<_>>();
        if one.is_some() {
            return if self.json {
                Ok(rows[0].json()?.to_string())
            } else {
                Ok(rows[0].detail())
            };
        }
        rows.sort_by(|a, b| {
            b.last()
                .cmp(&a.last())
                .then_with(|| {
                    b.work
                        .workspace
                        .created_at
                        .cmp(&a.work.workspace.created_at)
                })
                .then_with(|| b.id.cmp(&a.id))
        });
        if self.json {
            Ok(Value::Array(rows.iter().map(Row::json).collect::<Result<_>>()?).to_string())
        } else {
            Ok(table(&rows))
        }
    }
}
