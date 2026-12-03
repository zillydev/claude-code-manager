//! How a host's CLI starts: the program and its environment per provider, the user's Agy settings, and whether a
//! session resumes its file or starts fresh.

use std::path::{Path, PathBuf};

use ccm_domain::backend::settings::AgyConfig;
use ccm_domain::session::{Provider, SessionId};

use crate::agy::steps;
use crate::driver::{DriverInput, DriverSpec};

/// One CLI's command line and environment, before the driver's own arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cli {
    /// `claude`, `agy`, or a scripted stand-in.
    pub program: PathBuf,
    /// Arguments before every other (a stand-in's script path).
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<String>,
}

/// Everything the host manager needs to start either CLI for a session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub claude: Cli,
    pub agy: Cli,
    /// The folder holding Claude's `projects/`: a session resumes iff `projects/*/<id>.jsonl` exists.
    pub claude_root: PathBuf,
    /// `CLAUDE_CONFIG_DIR` for the CLI, when it is not Claude's default (a sandbox).
    pub claude_config_dir: Option<PathBuf>,
    /// The `HOME` agy reads its store from (`<home>/.gemini/antigravity-cli`): a session resumes iff
    /// `conversations/<id>.db` exists there.
    pub agy_home: PathBuf,
    /// Settings → Sessions → Antigravity.
    pub agy_config: AgyConfig,
}

/// The settings a session asked for before its host started, applied at the start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Wants {
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) mode: Option<String>,
}

impl Wants {
    /// These wants with the setting `input` names chosen. An Agy model id carries its thinking level
    /// (`gemini-4-carbon-high`), so picking one drops an earlier effort that would apply over it at the next start.
    pub(super) fn with(&self, provider: Provider, input: &DriverInput) -> Wants {
        let mut next = self.clone();
        match input {
            DriverInput::SetModel { model } => {
                next.model.clone_from(model);
                if provider == Provider::Agy && model.is_some() {
                    next.effort = None;
                }
            }
            DriverInput::SetEffort { effort } => next.effort.clone_from(effort),
            DriverInput::SetMode { mode } => next.mode = Some(mode.clone()),
            _ => {}
        }
        next
    }
}

/// The `--mode` values agy takes from Settings; `default` needs no change.
const AGY_MODES: [&str; 3] = ["auto", "accept-edits", "plan"];

impl Launch {
    /// agy's store under `agy_home`.
    pub fn agy_root(&self) -> PathBuf {
        steps::root_in(&self.agy_home)
    }

    /// `session`'s Agy conversation database.
    pub fn agy_db(&self, session: &SessionId) -> PathBuf {
        steps::conversation_db(&self.agy_root(), session.as_str())
    }

    /// Whether `session` has a file to resume: Claude's `projects/*/<id>.jsonl`, Agy's `conversations/<id>.db`.
    pub fn resumes(&self, provider: Provider, session: &SessionId) -> bool {
        match provider {
            Provider::Claude => claude_file_exists(&self.claude_root, session),
            Provider::Agy => self.agy_db(session).is_file(),
        }
    }

    /// The spec a host of `session` in `cwd` starts with.
    pub(super) fn spec(&self, provider: Provider, session: &SessionId, cwd: &Path, wants: &Wants) -> DriverSpec {
        let cli = match provider {
            Provider::Claude => &self.claude,
            Provider::Agy => &self.agy,
        };
        let mut spec = DriverSpec {
            session: session.clone(),
            cwd: cwd.to_path_buf(),
            resume: self.resumes(provider, session),
            program: cli.program.clone(),
            program_args: cli.args.clone(),
            env: cli.env.clone(),
            env_remove: cli.env_remove.clone(),
            model: wants.model.clone(),
            effort: wants.effort.clone(),
            mode: wants.mode.clone(),
        };
        match provider {
            Provider::Claude => {
                if let Some(dir) = &self.claude_config_dir {
                    spec.env.push(("CLAUDE_CONFIG_DIR".into(), dir.display().to_string()));
                }
            }
            Provider::Agy => {
                spec.env.push(("HOME".into(), self.agy_home.display().to_string()));
                if self.agy_config.auto_approve {
                    spec.program_args.push("--dangerously-skip-permissions".into());
                }
                if self.agy_config.sandbox {
                    spec.program_args.push("--sandbox".into());
                }
                let mode = self.agy_config.execution_mode.as_str();
                if spec.mode.is_none() && AGY_MODES.contains(&mode) {
                    spec.mode = Some(mode.to_string());
                }
            }
        }
        spec
    }
}

fn claude_file_exists(root: &Path, session: &SessionId) -> bool {
    let name = format!("{}.jsonl", session.as_str());
    let Ok(projects) = std::fs::read_dir(root.join("projects")) else { return false };
    projects.filter_map(Result::ok).any(|project| project.path().join(&name).is_file())
}
