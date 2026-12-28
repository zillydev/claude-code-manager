use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use claude_code_manager_core::registry::RegistryStore;

#[derive(Debug, Args)]
pub struct Repos {
    #[arg(long, global = true)]
    pub(super) json: bool,
    #[command(subcommand)]
    op: Op,
}

#[derive(Debug, Subcommand)]
enum Op {
    /// List catalog and registered repos, or print one main copy's path.
    Ls {
        text: Option<String>,
        #[arg(long, requires = "text")]
        path: bool,
    },
    /// Open a detached snapshot of the default branch.
    Read {
        repo: String,
    },
    /// Open a worktree, on a new branch unless one is named.
    Add {
        repo: String,
        #[arg(long = "as")]
        dir: Option<String>,
        /// Open this existing branch, local or on origin.
        #[arg(long)]
        branch: Option<String>,
    },
    /// Squash, push and fast-forward the main copy.
    Land {
        dir: String,
        #[arg(short = 'm', long)]
        message: String,
    },
    /// Remove a safe worktree.
    Rm {
        dir: String,
    },
    Archive {
        repo: String,
    },
    Unarchive {
        repo: String,
    },
}

fn warn(warnings: &[String]) {
    for warning in warnings {
        eprintln!("{warning}");
    }
}

impl Repos {
    pub(super) fn execute(&self, store: &RegistryStore) -> Result<String> {
        let cwd = std::env::current_dir()?.canonicalize()?;
        let reg = store.load()?;
        let space = reg
            .space_at(&cwd)
            .context("run ccm repo in a registered space")?;
        let workspace = reg.containing(&cwd).map(|(id, _)| id);
        let here = || workspace.context("run this command in a workspace");
        let opened = match &self.op {
            Op::Ls { text, path } => {
                let mut catalog = store.catalog(space, workspace)?;
                if !self.json {
                    if let Some(reason) = &catalog.offline {
                        eprintln!("Offline, showing registered repos: {reason}");
                    }
                }
                if *path {
                    let row = catalog.find(text.as_deref().context("specify a repo name")?)?;
                    let path = row
                        .path
                        .as_ref()
                        .context("repo has no main copy, use ccm repo add")?;
                    return if self.json {
                        Ok(serde_json::to_string(path)?)
                    } else {
                        Ok(path.display().to_string())
                    };
                }
                if let Some(q) = text {
                    catalog.repos.retain(|r| r.matches(q));
                }
                if self.json {
                    return Ok(serde_json::to_string(&catalog)?);
                }
                return Ok(catalog
                    .repos
                    .into_iter()
                    .map(|r| {
                        format!(
                            "{} {}{}",
                            if r.open { "*" } else { " " },
                            r.repo.name,
                            if r.repo.archived_at.is_some() {
                                " (archived)"
                            } else {
                                ""
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            Op::Archive { repo } | Op::Unarchive { repo } => {
                if let Some(id) = workspace {
                    let _ = store.refresh_repo_rules(id, &reg.workspaces[&id]);
                }
                let (id, r) =
                    store.archive_repo(space, repo, matches!(self.op, Op::Archive { .. }))?;
                if self.json {
                    let mut v = serde_json::to_value(r)?;
                    v["id"] = serde_json::json!(id);
                    return Ok(v.to_string());
                }
                return Ok(r.name);
            }
            Op::Read { repo } => store.read_repo(here()?, repo)?,
            Op::Add { repo, dir, branch } => match branch {
                Some(name) => store.add_repo_branch(here()?, repo, dir.as_deref(), name)?,
                None => store.add_repo_from(here()?, repo, dir.as_deref(), &cwd)?,
            },
            Op::Rm { dir } => {
                let warnings = store.remove_repo(here()?, dir)?;
                return Ok(if self.json {
                    serde_json::json!({"removed":dir, "warnings":warnings}).to_string()
                } else {
                    warn(&warnings);
                    dir.clone()
                });
            }
            Op::Land { dir, message } => {
                let landed = store.land(here()?, dir, message)?;
                return if self.json {
                    Ok(serde_json::to_string(&landed)?)
                } else {
                    warn(&landed.warnings);
                    Ok(landed.sha)
                };
            }
        };
        if self.json {
            Ok(serde_json::to_string(&opened)?)
        } else {
            warn(&opened.warnings);
            Ok(opened.path.display().to_string())
        }
    }
}
