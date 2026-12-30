use anyhow::{bail, ensure, Result};
use clap::{Args, Subcommand};
use claude_code_manager_core::registry::Registry;
use claude_code_manager_core::todos::{Query, Scope, Target};
use std::path::{Path, PathBuf};

#[derive(Debug, Subcommand)]
pub enum Op {
    /// List open or finished todos in an explicit scope.
    Ls {
        #[command(flatten)]
        list: List,
        #[arg(long)]
        wip: bool,
        #[arg(long)]
        blocked: bool,
        #[arg(long,conflicts_with_all=["blocked","wip"])]
        done: bool,
    },
    /// List unblocked todos without a live claim.
    Ready(List),
    /// Show details by ID or a unique 4–5 digit hex prefix.
    Show(Item),
    /// Print the location of todos.json.
    Path {
        #[arg(long)]
        json: bool,
    },
    /// Add a todo with --space, --repo, --workspace or --parent.
    Add(New),
    /// Update the title, body or tags.
    Edit {
        #[command(flatten)]
        item: Item,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        add_tag: Vec<String>,
        #[arg(long)]
        rm_tag: Vec<String>,
    },
    /// Attach a subtree under another todo, or detach it without changing scope.
    #[command(override_usage = "ccm todo reparent [OPTIONS] <REF> (<PARENT-REF> | --root)")]
    Reparent {
        #[command(flatten)]
        item: Item,
        #[arg(value_name = "PARENT-REF", required_unless_present = "root")]
        parent: Option<String>,
        /// Detach from the parent and keep the current scope.
        #[arg(long, visible_alias = "none", conflicts_with = "parent")]
        root: bool,
    },
    /// Move a subtree to an explicit scope, releasing incompatible claims.
    Move {
        #[command(flatten)]
        item: Item,
        #[command(flatten)]
        target: Destination,
    },
    /// Append a timestamped note.
    Note {
        #[command(flatten)]
        item: Item,
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// Require other open todos to finish first.
    Block {
        #[command(flatten)]
        item: Item,
        #[arg(required = true, value_name = "BLOCKER-REF")]
        blockers: Vec<String>,
    },
    /// Remove a blocker by ID.
    Unblock {
        #[command(flatten)]
        item: Item,
        blocker_ref: String,
    },
    /// Claim for a workspace, defaulting to the current one.
    Claim {
        #[command(flatten)]
        item: Item,
        #[arg(short='w',long,num_args=0..=1)]
        workspace: Option<Option<String>>,
        #[arg(long)]
        force: bool,
    },
    /// Release a workspace claim.
    Unclaim(Item),
    /// Copy files into managed attachment storage.
    Attach {
        #[command(flatten)]
        item: Item,
        #[arg(required = true)]
        file: Vec<PathBuf>,
    },
    /// Remove an attachment by filename, prefix or full path.
    Detach {
        #[command(flatten)]
        item: Item,
        blob: String,
    },
    /// Record completion and keep the todo and its files.
    Done {
        #[command(flatten)]
        item: Item,
        #[arg(short='w',long,num_args=0..=1)]
        workspace: Option<Option<String>>,
    },
    /// Return to Open without restoring a claim.
    Reopen(Item),
    /// Permanently delete a todo by exact six-digit ID.
    Rm(Item),
    /// Back up and convert the local v1 store.
    MigrateV2 {
        #[arg(long)]
        json: bool,
    },
    /// Clear stale claims, dangling blockers and unused attachments.
    Gc {
        #[arg(long)]
        json: bool,
    },
    /// Import legacy v1 todos from a file.
    Import {
        file: PathBuf,
        #[command(flatten)]
        target: Destination,
        #[arg(long)]
        json: bool,
    },
}

impl Op {
    pub fn json(&self) -> bool {
        match self {
            Self::Path { json } => *json,
            Self::Ls { list, .. } | Self::Ready(list) => list.json,
            Self::Add(new) => new.json,
            Self::MigrateV2 { json } | Self::Gc { json } | Self::Import { json, .. } => *json,
            Self::Show(item)
            | Self::Edit { item, .. }
            | Self::Move { item, .. }
            | Self::Reparent { item, .. }
            | Self::Note { item, .. }
            | Self::Block { item, .. }
            | Self::Unblock { item, .. }
            | Self::Claim { item, .. }
            | Self::Unclaim(item)
            | Self::Attach { item, .. }
            | Self::Detach { item, .. }
            | Self::Done { item, .. }
            | Self::Reopen(item)
            | Self::Rm(item) => item.json,
        }
    }
}

#[derive(Debug, Args)]
pub struct Item {
    #[arg(value_name = "REF")]
    pub reference: String,
    #[arg(long)]
    pub session: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct RepoSpace {
    #[arg(long)]
    repo: Option<String>,
    #[arg(long)]
    space: Option<String>,
}

impl RepoSpace {
    fn resolve(
        &self,
        reg: &Registry,
        workspace: Option<Option<&str>>,
        alternatives: &str,
    ) -> Result<Target> {
        let cwd = Path::new(".");
        if let Some(reference) = workspace {
            return Ok(Target::Workspace(reg.resolve(cwd, reference)?));
        }
        if let Some(r) = &self.repo {
            return Ok(Target::Repo(reg.resolve_repo(
                cwd,
                r,
                self.space.as_deref(),
            )?));
        }
        if let Some(s) = &self.space {
            return Ok(Target::Space(s.clone()));
        }
        bail!("specify --repo R [--space S], --space S, {alternatives}")
    }
}

#[derive(Debug, Args)]
pub struct Destination {
    #[command(flatten)]
    place: RepoSpace,
    /// Target the current workspace. Use --workspace REF to name another.
    #[arg(short = 'w', conflicts_with_all = ["repo", "space", "workspace"])]
    here: bool,
    /// Target a workspace by reference, defaulting to the current one.
    #[arg(long, num_args = 0..=1, value_name = "REF", conflicts_with_all = ["repo", "space"])]
    workspace: Option<Option<String>>,
}

impl Destination {
    pub fn specified(&self) -> bool {
        self.here
            || self.workspace.is_some()
            || self.place.repo.is_some()
            || self.place.space.is_some()
    }

    pub fn target(&self, reg: &Registry) -> Result<Target> {
        let workspace = self
            .workspace
            .as_ref()
            .map(|w| w.as_deref())
            .or(self.here.then_some(None));
        self.place.resolve(
            reg,
            workspace,
            "-w (current workspace) or --workspace [REF]",
        )
    }
}

#[derive(Debug, Args)]
pub struct New {
    #[arg(required = true)]
    pub title: Vec<String>,
    /// Inherit the scope of this todo.
    #[arg(long, value_name = "REF")]
    pub parent: Option<String>,
    #[command(flatten)]
    pub target: Destination,
    #[arg(long)]
    pub body: Option<String>,
    #[arg(long)]
    pub tag: Vec<String>,
    #[arg(long)]
    pub after: Vec<String>,
    #[arg(long)]
    pub attach: Vec<PathBuf>,
    #[arg(long)]
    pub claim: bool,
    #[arg(long)]
    pub session: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
pub struct List {
    #[arg(long, conflicts_with_all = ["space", "repo", "workspace"])]
    all: bool,
    #[command(flatten)]
    place: RepoSpace,
    /// List a named workspace or the current workspace when REF is omitted.
    #[arg(short = 'w', long, num_args = 0..=1, value_name = "REF", conflicts_with_all = ["repo", "space"])]
    workspace: Option<Option<String>>,
    #[arg(long, requires = "space", conflicts_with = "repo")]
    only_space: bool,
    #[arg(long, requires = "repo")]
    only_repo: bool,
    #[arg(long)]
    tag: Vec<String>,
    #[arg(long = "match")]
    text: Option<String>,
    #[arg(long)]
    pub full: bool,
    #[arg(long)]
    json: bool,
}

impl List {
    pub fn query(&self, reg: &Registry) -> Result<Query<'_>> {
        let scope = if self.all {
            Scope::All
        } else {
            let workspace = self.workspace.as_ref().map(|w| w.as_deref());
            match self
                .place
                .resolve(reg, workspace, "-w [REF], --workspace [REF] or --all")?
            {
                Target::Space(s) => {
                    ensure!(reg.spaces.contains_key(&s), "unknown space {s:?}");
                    Scope::Space(s)
                }
                Target::Workspace(w) => Scope::Workspace(w),
                Target::Repo(r) => Scope::Repo(r),
            }
        };
        Ok(Query {
            only: self.only_space || self.only_repo,
            tags: &self.tag,
            text: self.text.as_deref(),
            ..Query::new(scope)
        })
    }
}
