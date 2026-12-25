use clap::{Args, Subcommand};
use claude_code_manager_core::todos::{Kind, Query, Scope, Target};
use std::path::PathBuf;

#[derive(Debug, Subcommand)]
pub enum Op {
    /// List open todos in the current scope.
    #[command(visible_alias = "list")]
    Ls {
        #[command(flatten)]
        list: List,
        #[arg(long)]
        wip: bool,
        #[arg(long)]
        blocked: bool,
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
    /// Add a bug to the selected scope.
    Bug(New),
    /// Add a feature to the selected scope.
    Feature(New),
    /// Update the title, body, kind or tags.
    Edit {
        #[command(flatten)]
        item: Item,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        kind: Option<Kind>,
        #[arg(long)]
        add_tag: Vec<String>,
        #[arg(long)]
        rm_tag: Vec<String>,
    },
    /// Change scope without clearing a claim.
    #[command(group(clap::ArgGroup::new("destination").required(true).args(["repo", "space", "workspace", "here"])))]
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
        workspace_ref: Option<String>,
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
    /// Remove a todo and its links from all dependents.
    Done(Item),
    /// Clear stale claims, dangling blockers and unused attachments.
    Gc {
        #[arg(long)]
        json: bool,
    },
    /// Import legacy v1 todos from a file.
    #[command(group(clap::ArgGroup::new("destination").required(true).args(["repo", "space", "workspace", "here"])))]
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
            Self::Bug(new) | Self::Feature(new) => new.json,
            Self::Gc { json } | Self::Import { json, .. } => *json,
            Self::Show(item)
            | Self::Edit { item, .. }
            | Self::Move { item, .. }
            | Self::Note { item, .. }
            | Self::Block { item, .. }
            | Self::Unblock { item, .. }
            | Self::Claim { item, .. }
            | Self::Unclaim(item)
            | Self::Attach { item, .. }
            | Self::Detach { item, .. }
            | Self::Done(item) => item.json,
        }
    }
}

#[derive(Debug, Args)]
pub struct Item {
    #[arg(value_name = "REF")]
    pub reference: String,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
#[group(multiple = false)]
pub struct Destination {
    #[arg(long)]
    repo: Option<String>,
    #[arg(long)]
    space: Option<String>,
    /// Target the workspace containing the current directory.
    #[arg(short = 'w')]
    here: bool,
    /// Target a workspace by reference, defaulting to the current one.
    #[arg(long, num_args = 0..=1, value_name = "REF")]
    workspace: Option<Option<String>>,
}

impl Destination {
    pub fn target(&self) -> Target<'_> {
        if let Some(s) = &self.space {
            Target::Space(s)
        } else if let Some(r) = &self.repo {
            Target::Repo(r)
        } else if self.here {
            Target::Workspace(None)
        } else if let Some(r) = &self.workspace {
            Target::Workspace(r.as_deref())
        } else {
            Target::Auto
        }
    }
}

#[derive(Debug, Args)]
pub struct New {
    #[arg(required = true)]
    pub title: Vec<String>,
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
    json: bool,
}

#[derive(Debug, Args)]
pub struct List {
    #[arg(long, conflicts_with_all = ["space", "repo", "only_space", "only_repo", "workspace"])]
    all: bool,
    #[arg(long)]
    space: Option<String>,
    #[arg(long)]
    repo: Option<String>,
    #[arg(long, conflicts_with_all = ["repo", "only_repo"])]
    only_space: bool,
    #[arg(long)]
    only_repo: bool,
    #[arg(short = 'w', long, num_args = 0..=1, value_name = "REF", conflicts_with_all = ["repo", "space", "only_space", "only_repo"])]
    workspace: Option<Option<String>>,
    #[arg(long)]
    bug: bool,
    #[arg(long)]
    feature: bool,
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
    pub fn query(&self) -> Query<'_> {
        Query {
            scope: Scope {
                all: self.all,
                space: self.space.as_deref(),
                repo: self.repo.as_deref(),
                only_space: self.only_space,
                only_repo: self.only_repo,
                workspace: self.workspace.as_ref().map(|r| r.as_deref()),
            },
            kind: match (self.bug, self.feature) {
                (true, false) => Some(Kind::Bug),
                (false, true) => Some(Kind::Feature),
                _ => None,
            },
            tags: &self.tag,
            text: self.text.as_deref(),
            ..Query::default()
        }
    }
}
