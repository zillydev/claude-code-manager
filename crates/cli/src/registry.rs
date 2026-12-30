mod activity;
mod hook;
use hook::Hook;
mod kb;
mod repo;

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use claude_code_manager_core::{
    registry::{ArchiveOptions, ArchiveResult, Edit, Held, RegistryStore, Space, Workspace},
    store::{opencode, paths},
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};
use uuid::Uuid;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create, inspect and configure scheduled workspace scripts.
    Automation(crate::automation::Automations),
    /// Search, inspect and land knowledge base notes.
    Kb(kb::Kb),
    /// Check tool calls, provide session context and inspect refusals.
    #[command(subcommand)]
    Hook(Hook),
    /// Browse a space's catalog and work with repos.
    Repo(repo::Repos),
    /// Register or forget local spaces.
    Space(Spaces),
    /// Create, find and manage workspaces.
    Workspace(Workspaces),
}

pub(crate) fn session_registry(
    required: bool,
) -> Result<claude_code_manager_core::registry::Registry> {
    match RegistryStore::new(paths::default_config_dir()).load() {
        Ok(reg) => Ok(reg),
        Err(e) if required => Err(e.context("cannot filter sessions without a readable registry")),
        Err(e) => {
            eprintln!("Warning: cannot read registry, using folder names: {e:#}");
            Ok(Default::default())
        }
    }
}

fn store() -> RegistryStore {
    let store = RegistryStore::new(paths::default_config_dir());
    let folder = |key| {
        std::env::var_os(key)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let Some(home) = folder("HOME") else {
        return store;
    };
    store.with_client_homes(
        folder("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
        folder("CCM_AGY_HOME")
            .as_ref()
            .unwrap_or(&home)
            .join(".gemini/config"),
        folder("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
    )
}

pub(super) fn restore_hooks(command: Option<&crate::Command>) {
    use crate::Command as Cli;
    let ordinary = match command {
        Some(Cli::Registry(Command::Hook(_))) => false,
        Some(Cli::Registry(Command::Space(args))) => matches!(args.op, SpaceOp::Ls),
        Some(
            Cli::Registry(_)
            | Cli::Todo(_)
            | Cli::Session { .. }
            | Cli::Sessions { .. }
            | Cli::Daemon { .. }
            | Cli::Machine { .. },
        ) => true,
        _ => false,
    };
    if ordinary {
        if let Err(e) = store().restore_hooks() {
            eprintln!("Warning: cannot restore global hooks: {e:#}");
        }
    }
}

impl Command {
    pub(super) fn run(&self, cli: &crate::Cli) -> Result<ExitCode> {
        let store = store();
        let (result, json) = match self {
            Self::Automation(args) => (args.execute(&store), args.json()),
            Self::Kb(args) => (args.execute(&store), args.json),
            Self::Hook(op) => return op.run(&store),
            Self::Space(args) => {
                let result = args.execute(&store);
                if matches!(args.op, SpaceOp::Add { .. } | SpaceOp::Sync { .. }) && result.is_ok() {
                    if let Some(notice) = store.codex_notice() {
                        eprintln!("{notice}");
                    }
                }
                (result, args.json)
            }
            Self::Workspace(args) => (args.execute(&store, cli), args.json),
            Self::Repo(args) => (args.execute(&store), args.json),
        };
        crate::output::print(result, json)
    }
}

#[derive(Debug, Args)]
pub struct Spaces {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    op: SpaceOp,
}

#[derive(Debug, Subcommand)]
enum SpaceOp {
    /// Clone the harness and its optional knowledge base.
    Add {
        space: String,
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        harness: String,
    },
    Ls,
    /// Refresh generated files for one space or all registered spaces.
    Sync {
        space: Option<String>,
    },
    /// Check registered folders, guidance, hooks and knowledge base without syncing.
    Doctor {
        space: Option<String>,
    },
    /// Forget a space, leaving all folders in place.
    Rm {
        space: String,
        /// Also forget its archived workspaces, which cannot be restored afterwards.
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Args)]
pub struct Workspaces {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    op: Op,
}

#[derive(Debug, Subcommand)]
enum Op {
    /// Create from the space's template and print the path.
    Create {
        /// Its type. Without one, the space's default, or with --repo (other than kb) the type grouped by repo.
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        space: Option<String>,
        #[arg(long, default_value = "")]
        name: String,
        #[arg(long)]
        alias: Vec<String>,
        /// Open and link this repo in a workspace of the type grouped by repo. The kb opens in worktrees/kb, never linked.
        #[arg(long)]
        repo: Option<String>,
    },
    Ls {
        #[arg(long)]
        repo: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        text: Option<String>,
        #[arg(long)]
        space: Option<String>,
        #[arg(long)]
        archived: bool,
    },
    Get {
        reference: Option<String>,
        #[arg(long)]
        path: bool,
    },
    /// Switch templates in place and print the new rules path, if present.
    SetKind {
        kind: String,
        reference: Option<String>,
    },
    /// List it under a repo, whatever worktrees it has open.
    Link {
        repo: String,
        reference: Option<String>,
    },
    /// List it on its own, leaving its worktrees open.
    Unlink {
        reference: Option<String>,
    },
    Rename {
        reference: String,
        name: String,
    },
    #[command(subcommand)]
    Alias(Alias),
    Archive {
        reference: Option<String>,
        #[arg(long)]
        force: bool,
    },
    Unarchive {
        reference: String,
    },
}

#[derive(Debug, Subcommand)]
enum Alias {
    Add(Names),
    Rm(Names),
}

#[derive(Debug, Args)]
struct Names {
    reference: String,
    #[arg(required = true)]
    alias: Vec<String>,
}

fn rows(items: impl Iterator<Item = Result<String>>, json: bool) -> Result<String> {
    let items = items.collect::<Result<Vec<_>>>()?;
    Ok(if json {
        format!("[{}]", items.join(","))
    } else {
        items.join("\n")
    })
}

/// The workspaces of `space`, or of all, in which a running OpenCode has no guard: it skips a plugin that fails to load
/// without a word, which no file shows.
fn unguarded(store: &RegistryStore, space: Option<&str>) -> Vec<String> {
    let var = |key: &str| std::env::var_os(key);
    let home = var("HOME").map(PathBuf::from);
    let Ok(Some(home)) = opencode::Home::from_vars(var, home.as_deref()) else {
        return Vec::new();
    };
    let reg = store.load().unwrap_or_default();
    let open = reg
        .workspaces
        .values()
        .filter(|w| w.archived_at.is_none() && space.is_none_or(|space| space == w.space));
    let open: Vec<PathBuf> = open.map(|w| w.path.clone()).collect();
    let found = claude_code_manager_orch::unguarded(&home, &open).into_iter();
    found
        .map(|(workspace, why)| format!("{}: {why}", workspace.display()))
        .collect()
}

impl Spaces {
    fn execute(&self, store: &RegistryStore) -> Result<String> {
        if !matches!(self.op, SpaceOp::Ls) && std::env::var_os("HOME").is_none_or(|s| s.is_empty())
        {
            bail!("Set HOME so ccm can locate global client hooks");
        }
        let row = |name: &str, s: &Space| -> Result<String> {
            if self.json {
                let mut view = serde_json::to_value(s)?;
                view["name"] = Value::String(name.into());
                Ok(view.to_string())
            } else {
                Ok(format!("{name}\t{}", s.root.display()))
            }
        };
        match &self.op {
            SpaceOp::Add {
                space,
                root,
                harness,
            } => row(space, &store.add_space(space, root, harness)?),
            SpaceOp::Doctor { space } => {
                let report = store.doctor(space.as_deref());
                let unguarded = unguarded(store, space.as_deref());
                if !unguarded.is_empty() {
                    let known = report.err().map(|e| format!("{e:#}"));
                    let issues: Vec<String> = known.into_iter().chain(unguarded).collect();
                    bail!("{}", issues.join("\n"));
                }
                let report = report?;
                if self.json {
                    Ok(serde_json::to_string(&report)?)
                } else {
                    Ok(report.join("\n"))
                }
            }
            SpaceOp::Sync { space } => {
                let count = store.sync(space.as_deref())?;
                Ok(if self.json {
                    serde_json::json!({"synced":count}).to_string()
                } else {
                    format!("Synced {count} workspaces")
                })
            }
            SpaceOp::Rm { space, force } => row(space, &store.remove_space(space, *force)?),
            SpaceOp::Ls => rows(
                store.load()?.spaces.iter().map(|(name, s)| row(name, s)),
                self.json,
            ),
        }
    }
}

/// The workspace as `--json` prints it, `linked_repo` null when it has none.
fn view(id: Uuid, w: &Workspace) -> Result<Value> {
    let mut view = serde_json::to_value(w)?;
    view["id"] = serde_json::json!(id);
    view["linked_repo"] = serde_json::json!(w.linked_repo);
    Ok(view)
}

fn row(id: Uuid, w: &Workspace, json: bool) -> Result<String> {
    if json {
        return Ok(view(id, w)?.to_string());
    }
    let status = if w.archived_at.is_some() {
        "archived"
    } else {
        "active"
    };
    Ok(format!(
        "{id}\t{}\t{status}\t{}\t{}\t{}\t{}",
        w.space,
        w.kind,
        w.name,
        w.aliases.join(", "),
        w.path.display()
    ))
}

impl Workspaces {
    fn execute(&self, store: &RegistryStore, cli: &crate::Cli) -> Result<String> {
        let reg = store.load()?;
        let resolve = |r: Option<&str>| reg.resolve(Path::new("."), r);
        let json = self.json;
        let edit = |r: &str, edit: Edit<'_>| {
            let id = resolve(Some(r))?;
            row(id, &store.edit(id, edit)?, json)
        };
        match &self.op {
            Op::Create {
                space,
                name,
                alias,
                kind,
                repo,
            } => {
                let space = match space {
                    Some(s) => s,
                    None => reg
                        .space_at(&std::env::current_dir()?.canonicalize()?)
                        .context("outside every space, specify --space <space>")?,
                };
                let kind = kind.as_deref();
                let (id, w) = match repo {
                    Some(repo) => store.create_named_with_repo(space, repo, name, alias, kind)?,
                    None => store.create_kind(space, name, alias, kind)?,
                };
                if json {
                    row(id, &w, true)
                } else {
                    Ok(w.path.display().to_string())
                }
            }
            Op::Ls { .. } => self.activity(cli, &reg, None),
            Op::Get { reference, path } => {
                let id = resolve(reference.as_deref())?;
                let w = &reg.workspaces[&id];
                if !path {
                    return self.activity(cli, &reg, Some(id));
                }
                if json {
                    Ok(serde_json::to_string(&w.path)?)
                } else {
                    Ok(w.path.display().to_string())
                }
            }
            Op::SetKind { kind, reference } => {
                let id = resolve(reference.as_deref())?;
                let (w, rules) = store.set_kind(id, kind)?;
                if json {
                    let mut view = view(id, &w)?;
                    view["rules"] = serde_json::json!(rules);
                    Ok(view.to_string())
                } else {
                    Ok(rules.map(|p| p.display().to_string()).unwrap_or_default())
                }
            }
            Op::Link { repo, reference } => {
                let id = resolve(reference.as_deref())?;
                row(id, &store.link_repo(id, repo)?, json)
            }
            Op::Unlink { reference } => {
                let id = resolve(reference.as_deref())?;
                row(id, &store.unlink_repo(id)?, json)
            }
            Op::Rename { reference, name } => edit(reference, Edit::Rename(name)),
            Op::Alias(Alias::Add(a)) => edit(&a.reference, Edit::AddAliases(&a.alias)),
            Op::Alias(Alias::Rm(a)) => edit(&a.reference, Edit::RemoveAliases(&a.alias)),
            Op::Archive { reference, force } => {
                let id = resolve(reference.as_deref())?;
                let lease = store.lease_archive(id)?;
                let _reservation = activity::reserve(id)?;
                let options = ArchiveOptions {
                    force: *force,
                    pause: *force,
                };
                match store.archive_with(&lease, options)? {
                    ArchiveResult::Enabled => {
                        bail!("automation {id} is enabled. Use --force to pause and archive")
                    }
                    ArchiveResult::Archived(_, w) => row(id, &w, json),
                    ArchiveResult::Unsafe(blockers) => {
                        let lines = blockers
                            .into_iter()
                            .map(|b| format!("{} ({}): {}", b.repo, b.folder.display(), b.reason))
                            .collect::<Vec<_>>();
                        bail!(
                            "unsafe checkouts prevent archiving {id}:\n{}",
                            lines.join("\n")
                        )
                    }
                    ArchiveResult::Blocked(todos) => {
                        let mut lines = vec![];
                        for (scoped, label) in [
                            (true, "IN THIS WORKSPACE"),
                            (false, "CLAIMED FROM ELSEWHERE"),
                        ] {
                            let group = todos
                                .iter()
                                .filter(|t| matches!(t.held, Held::Scoped) == scoped)
                                .collect::<Vec<_>>();
                            if !group.is_empty() {
                                lines.push(label.to_owned());
                            }
                            for t in group {
                                let mut line = format!("[{}] {}", t.id, t.title);
                                if let Held::Claimed { repo, session } = &t.held {
                                    for detail in [repo, session].into_iter().flatten() {
                                        line.push_str(&format!(" · {detail}"));
                                    }
                                }
                                lines.push(line);
                            }
                        }
                        bail!("open todos prevent archiving {id}. Use ccm todo move, ccm todo unclaim or ccm todo done. --force releases claims and leaves scoped todos open.\n{}",lines.join("\n"))
                    }
                }
            }
            Op::Unarchive { reference } => {
                let id = resolve(Some(reference))?;
                let restored = store.unarchive(id)?;
                let output = row(id, &restored.workspace, json)?;
                if restored.warnings.is_empty() {
                    return Ok(output);
                }
                if json {
                    let mut value: Value = serde_json::from_str(&output)?;
                    value["warnings"] = serde_json::to_value(restored.warnings)?;
                    Ok(value.to_string())
                } else {
                    eprintln!("{}", restored.warnings.join("\n"));
                    Ok(output)
                }
            }
        }
    }
}
