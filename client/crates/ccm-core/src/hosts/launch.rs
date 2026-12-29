//! How a host's CLI starts: the program and its environment per provider, the user's Agy and Codex settings, whether a
//! session resumes its file or starts fresh, and what an untitled Claude or Codex session asks its title with.

use std::path::{Path, PathBuf};

use ccm_domain::backend::chat::{Applied, ModelChoice, split_unlisted};
use ccm_domain::backend::settings::{AgyConfig, CodexConfig, OpenCodeConfig};
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::codex as codex_store;

use crate::agy::steps;
use crate::claude::{SKIP_PERMISSIONS_ENV, title_hint};
use crate::driver::{DriverInput, DriverSpec, Permissions, TitleAsker, TitleHint};
use crate::opencode;
use crate::real::scratch::Scratch;
use crate::session_lock::LockDir;

/// One CLI's command line and environment, before the driver's own arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cli {
    /// `claude`, `agy`, `codex`, `opencode`, or a scripted stand-in.
    pub program: PathBuf,
    /// Arguments before every other (a stand-in's script path).
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<String>,
}

/// Everything the host manager needs to start any provider's CLI for a session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub shims: Option<crate::shim::ShimConfig>,
    pub claude: Cli,
    pub agy: Cli,
    pub codex: Cli,
    pub opencode: Cli,
    /// The folder holding Claude's `projects/`: a session resumes iff `projects/*/<id>.jsonl` exists.
    pub claude_root: PathBuf,
    /// `CLAUDE_CONFIG_DIR` for the CLI, when it is not Claude's default (a sandbox).
    pub claude_config_dir: Option<PathBuf>,
    /// Settings → Sessions → Claude's bypass: a Claude host starts with `SKIP_PERMISSIONS_ENV=1` and `auto_approve`,
    /// granting the prompts bypass mode still asks over `--permission-prompt-tool stdio` (which voids the variable). Off
    /// adds nothing, so a value the app inherited stays.
    pub claude_skip_permissions: bool,
    /// The `HOME` agy reads its store from (`<home>/.gemini/antigravity-cli`): a session resumes iff
    /// `conversations/<id>.db` exists there.
    pub agy_home: PathBuf,
    /// Settings → Sessions → Antigravity.
    pub agy_config: AgyConfig,
    /// `CODEX_HOME` for the CLI: the folder discovery reads Codex's sessions from.
    pub codex_home: PathBuf,
    /// Settings → Sessions → Codex.
    pub codex_config: CodexConfig,
    /// The user's home, where a one-shot call of OpenCode's runs.
    pub home: Option<PathBuf>,
    /// OpenCode's folders: a session resumes iff its database holds it. `None` where that is kept in memory.
    pub opencode_home: Option<opencode::Home>,
    /// Settings → Sessions → OpenCode.
    pub opencode_config: OpenCodeConfig,
    /// `session-meta.json`, whose alias (a Rename) stands over a title Claude would give a Codex session.
    pub meta: Option<PathBuf>,
    /// A live test run's scratch places: a host starts only in a working folder they accept.
    pub confine: Option<Scratch>,
    /// Where a host takes its session's lock before its CLI starts (`session_lock`), so the app and the `ccm session`
    /// daemon never run two CLIs on one session; `None` takes none (a test with one manager).
    pub locks: Option<LockDir>,
}

/// The settings a session asked for before its host started, applied at the start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Wants {
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) mode: Option<String>,
    /// Claude's ultracode as last chosen or said: an explicit off overrides a CLI setting that turns it on.
    pub(super) ultracode: Option<bool>,
    /// Codex's Fast service tier as last chosen or said.
    pub(super) fast: Option<bool>,
}

impl Wants {
    /// These wants with the setting `input` names chosen, `models` being what the provider lists. A model keeps the
    /// effort (agy fits it), except a listed one with no levels (Orchestrator, Haiku), which takes none, one of
    /// OpenCode's without that level, on which a start is refused, and an Agy leveled id stored before levels collapsed
    /// (`gemini-4-carbon-high`), which is its base at that level; a listed id is never split.
    pub(super) fn with(&self, provider: Provider, models: &[ModelChoice], input: &DriverInput) -> Wants {
        let mut next = self.clone();
        match input {
            DriverInput::SetModel { model } => {
                let (model, level) = match model.as_deref() {
                    Some(id) if provider == Provider::Agy => {
                        let (base, level) = split_unlisted(models, id);
                        (Some(base), level)
                    }
                    id => (id, None),
                };
                next.model = model.map(str::to_owned);
                match level {
                    Some(level) => next.effort = Some(level.to_owned()),
                    None => {
                        let takes = |m: &ModelChoice| match &next.effort {
                            Some(effort) if provider == Provider::OpenCode => m.efforts.contains(effort),
                            _ => !m.efforts.is_empty(),
                        };
                        if models.iter().any(|m| Some(m.id.as_str()) == model && !takes(m)) {
                            next.effort = None;
                        }
                    }
                }
            }
            DriverInput::SetEffort { effort } => {
                // Claude's CLI turns ultracode off when the level moves; a kept toggle follows as its own SetUltracode.
                // One never chosen stays unsaid, so a replayed level adds no override of the CLI's own setting.
                if provider == Provider::Claude && *effort != next.effort && next.ultracode == Some(true) {
                    next.ultracode = Some(false);
                }
                next.effort.clone_from(effort);
            }
            DriverInput::SetMode { mode } => next.mode = Some(mode.clone()),
            DriverInput::SetUltracode { on } if provider == Provider::Claude => next.ultracode = Some(*on),
            DriverInput::SetFast { on } if provider == Provider::Codex => next.fast = Some(*on),
            _ => {}
        }
        next
    }

    /// What answers once a host starts on these wants: ultracode is Claude's alone, fast is Codex's alone.
    pub(super) fn applied(&self, provider: Provider) -> Applied {
        Applied {
            model: self.model.clone(),
            effort: self.effort.clone(),
            mode: self.mode.clone(),
            ultracode: (provider == Provider::Claude).then_some(self.ultracode.unwrap_or(false)),
            fast: (provider == Provider::Codex).then_some(self.fast).flatten(),
        }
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

    /// Whether `session` is there to resume: Claude's `projects/*/<id>.jsonl`, Agy's `conversations/<id>.db`, a rollout
    /// listed under Codex's `sessions/` (an archived one is no longer the user's to carry on), a row of OpenCode's database.
    pub fn resumes(&self, provider: Provider, session: &SessionId) -> bool {
        match provider {
            Provider::Claude => claude_file(&self.claude_root, session).is_some(),
            Provider::Agy => self.agy_db(session).is_file(),
            Provider::Codex => codex_store::index(&self.codex_home).get(session.as_str()).is_some(),
            Provider::OpenCode => self
                .opencode_home
                .as_ref()
                .is_some_and(|home| opencode::Locator { db: home.db.clone(), id: session.as_str().to_owned() }.exists()),
        }
    }

    /// The spec a host of `session` in `cwd` starts with. `minted`: the session is one this client made, which its CLI
    /// may not have written yet; a listed Agy or Codex session whose file went starts none, since `session/new` or
    /// `thread/start` would carry it on under a new id.
    pub(super) fn spec(
        &self,
        provider: Provider,
        session: &SessionId,
        cwd: &Path,
        wants: &Wants,
        minted: bool,
    ) -> Result<DriverSpec, String> {
        let (resume, title) = match provider {
            Provider::Claude => match claude_file(&self.claude_root, session) {
                Some(file) => (true, title_hint(&file)),
                None => (false, Some(TitleHint::default())),
            },
            // Each titles its own sessions.
            Provider::Agy | Provider::OpenCode => (self.resumes(provider, session), None),
            Provider::Codex => {
                let resume = self.resumes(provider, session);
                (resume, self.codex_title(session, resume))
            }
        };
        if let Some(why) = gone(provider).filter(|_| !resume && !minted) {
            return Err(why.into());
        }
        let mut spec = DriverSpec {
            resume,
            title,
            model: wants.model.clone(),
            effort: wants.effort.clone(),
            mode: wants.mode.clone(),
            ultracode: wants.ultracode.filter(|_| provider == Provider::Claude),
            fast: wants.fast.filter(|_| provider == Provider::Codex),
            ..self.base(provider, session, cwd)?
        };
        spec.permissions = match provider {
            Provider::Claude => Permissions { auto_approve: self.claude_skip_permissions, sandbox: false },
            Provider::Agy => Permissions { auto_approve: self.agy_config.auto_approve, sandbox: self.agy_config.sandbox },
            Provider::Codex => Permissions { auto_approve: self.codex_config.auto_approve, sandbox: self.codex_config.sandbox },
            Provider::OpenCode => Permissions { auto_approve: self.opencode_config.auto_approve, sandbox: false },
        };
        if provider == Provider::Claude && spec.permissions.auto_approve {
            spec.env.push((SKIP_PERMISSIONS_ENV.to_owned(), "1".to_owned()));
        }
        if provider == Provider::Agy {
            if spec.permissions.auto_approve {
                spec.program_args.push("--dangerously-skip-permissions".into());
            }
            if spec.permissions.sandbox {
                spec.program_args.push("--sandbox".into());
            }
            let mode = self.agy_config.execution_mode.as_str();
            if spec.mode.is_none() && AGY_MODES.contains(&mode) {
                spec.mode = Some(mode.to_string());
            }
        }
        Ok(spec)
    }

    /// An untitled Codex session's ask for a title, which Claude makes on Codex's behalf (`codex::untitled`).
    fn codex_title(&self, session: &SessionId, resume: bool) -> Option<TitleHint> {
        if !crate::codex::untitled(&self.codex_home, session, resume) {
            return None;
        }
        let claude = self.one_shot_spec(Provider::Claude, session).ok()?;
        Some(TitleHint {
            first_prompt: None,
            asker: Some(Box::new(TitleAsker { claude, meta: self.meta.clone(), codex_home: Some(self.codex_home.clone()) })),
        })
    }

    /// The spec a probe or a one-shot call of `provider`'s CLI runs with: its program and environment as a host's, none
    /// of a host's flags, in the provider's own folder or the user's home (never a session's, which may be any project).
    pub(super) fn one_shot_spec(&self, provider: Provider, session: &SessionId) -> Result<DriverSpec, String> {
        let folder = match provider {
            Provider::Claude => &self.claude_root,
            Provider::Agy => &self.agy_home,
            Provider::Codex => &self.codex_home,
            // Its own folders are missing until it first runs.
            Provider::OpenCode => {
                self.opencode_home.as_ref().ok_or(opencode::NO_HOME)?;
                self.home.as_ref().ok_or("no home folder (HOME is unset) to run opencode in")?
            }
        };
        self.base(provider, session, folder)
    }

    /// `provider`'s program and environment in `cwd`: Claude on `claude_config_dir`, agy under `agy_home`, Codex on
    /// `codex_home`. OpenCode's folders are set once its login variables are known (`RealFactory`).
    fn base(&self, provider: Provider, session: &SessionId, cwd: &Path) -> Result<DriverSpec, String> {
        let (cli, env) = match provider {
            Provider::Claude => {
                let dir = self.claude_config_dir.iter().map(|dir| ("CLAUDE_CONFIG_DIR".to_owned(), dir.display().to_string()));
                (&self.claude, self.claude.env.iter().cloned().chain(dir).collect())
            }
            Provider::Agy => {
                let home = ("HOME".to_owned(), self.agy_home.display().to_string());
                (&self.agy, self.agy.env.iter().cloned().chain([home]).collect())
            }
            Provider::Codex => {
                let home = (crate::codex::HOME_ENV.to_owned(), self.codex_home.display().to_string());
                (&self.codex, self.codex.env.iter().cloned().chain([home]).collect())
            }
            Provider::OpenCode => (&self.opencode, self.opencode.env.clone()),
        };
        Ok(DriverSpec {
            session: session.clone(),
            cwd: cwd.to_path_buf(),
            resume: false,
            moved: false,
            program: cli.program.clone(),
            program_args: cli.args.clone(),
            env,
            env_remove: cli.env_remove.clone(),
            model: None,
            effort: None,
            mode: None,
            ultracode: None,
            fast: None,
            title: None,
            permissions: Permissions::default(),
            start_service: false,
            returned: Vec::new(),
        })
    }
}

/// Why a listed session of `provider` whose file went takes no prompt; none for Claude, which starts it under its id.
fn gone(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Claude => None,
        Provider::Agy => Some(crate::agy::GONE),
        Provider::Codex => Some(crate::codex::GONE),
        Provider::OpenCode => Some(opencode::GONE),
    }
}

/// `session`'s `projects/*/<id>.jsonl` under `root`, when it has one.
fn claude_file(root: &Path, session: &SessionId) -> Option<PathBuf> {
    let name = format!("{}.jsonl", session.as_str());
    let projects = std::fs::read_dir(root.join("projects")).ok()?;
    projects.filter_map(Result::ok).map(|project| project.path().join(&name)).find(|file| file.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::real::{RealConfig, host_kit};
    use ccm_domain::backend::settings::Config;

    const MARKERS: &[&str] =
        &["ANTIGRAVITY_TRAJECTORY_ID", "CODEX_THREAD_ID", "OPENCODE_SESSION_ID", "CCM_WRITE_SNAPS", "CCM_PARENT_SESSION_ID"];

    #[test]
    fn hosted_clis_scrub_inherited_markers_and_keep_resolved_sandbox_settings() -> Result<(), Box<dyn std::error::Error>> {
        check_hosted_clis(Some("sandbox"))
    }

    #[test]
    fn only_agy_inherits_file_token_storage_when_home_is_the_sandbox() -> Result<(), Box<dyn std::error::Error>> {
        check_hosted_clis(None)
    }

    fn check_hosted_clis(agy_home: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
        // Isolate the caller's cwd and process environment from parallel tests.
        const CHILD: &str = "CCM_TEST_HOSTED_ROOTS";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir()?;
            for explicit in [false, true] {
                let mut test = std::process::Command::new(std::env::current_exe()?);
                test.args(["--exact", std::thread::current().name().ok_or("unnamed test")?])
                    .current_dir(dir.path())
                    .env_clear()
                    .env(CHILD, "1")
                    .envs(MARKERS.iter().map(|key| (key, "leak")))
                    .env(crate::agy::FORCE_FILE_TOKEN_STORAGE_ENV, if agy_home.is_some() { "0" } else { "1" })
                    .env("AGY_CLI_DISABLE_AUTO_UPDATE", "1")
                    .env("CLAUDE_CODE_OAUTH_TOKEN", "test-token")
                    .env("HOME", dir.path().canonicalize()?.join("home"))
                    .env("CODEX_HOME", "codex")
                    .env("CCM_OPENCODE_HOME", "opencode")
                    .env("CLAUDE_CONFIG_DIR", "");
                if let Some(home) = agy_home {
                    test.env("CCM_AGY_HOME", home);
                    if explicit {
                        test.env("CCM_AGY_ROOT", "store");
                    }
                }
                if explicit {
                    test.env("CLAUDE_CONFIG_DIR", "claude");
                }
                let output = test.output()?;
                assert!(output.status.success(), "{output:?}");
            }
            return Ok(());
        }

        let caller = std::env::current_dir()?;
        let cfg = RealConfig::from_env()?;
        let launch = host_kit(&cfg, &Config::default(), "test").launch;
        let session = SessionId::new("test")?;
        let explicit = std::env::var("CLAUDE_CONFIG_DIR").is_ok_and(|dir| !dir.is_empty());
        let home = caller.join(agy_home.unwrap_or("home"));
        assert_eq!(launch.agy_home, home);
        assert_eq!(launch.one_shot_spec(Provider::OpenCode, &session)?.cwd, caller.join("home"));
        for provider in [Provider::Agy, Provider::Claude, Provider::Codex, Provider::OpenCode] {
            let mut spec = launch.spec(provider, &session, &caller.join("project"), &Wants::default(), true)?;
            std::fs::create_dir_all(&spec.cwd)?;
            spec.program = "/usr/bin/env".into();
            spec.program_args.clear();
            let output = spec.command(&[], &[]).output()?;
            assert!(output.status.success(), "{output:?}");
            let text = String::from_utf8(output.stdout)?;
            let env: std::collections::BTreeMap<_, _> = text.lines().filter_map(|line| line.split_once('=')).collect();
            for key in MARKERS {
                assert!(!env.contains_key(key), "{provider:?} must drop inherited {key}");
            }
            assert_eq!(env.get("CLAUDE_CODE_OAUTH_TOKEN"), Some(&"test-token"));
            assert_eq!(
                env.get(crate::agy::FORCE_FILE_TOKEN_STORAGE_ENV).copied(),
                (provider == Provider::Agy).then_some("1"),
                "Agy needs file token storage even when HOME itself points to the sandbox"
            );
            assert_eq!(env.get("AGY_CLI_DISABLE_AUTO_UPDATE").copied(), (provider == Provider::Agy).then_some("1"));
            let path = |key: &str| spec.env.iter().rev().find(|(k, _)| k == key).map(|(_, v)| PathBuf::from(v));
            assert_eq!(path("CCM_AGY_HOME"), agy_home.map(|dir| caller.join(dir)), "{provider:?}");
            assert_eq!(path("CODEX_HOME"), Some(caller.join("codex")), "{provider:?}");
            assert_eq!(path("CCM_OPENCODE_HOME"), Some(caller.join("opencode")), "{provider:?}");
            assert_eq!(path("CCM_AGY_ROOT"), (explicit && agy_home.is_some()).then(|| caller.join("store")), "{provider:?}");
            assert_eq!(path("CLAUDE_CONFIG_DIR"), explicit.then(|| caller.join("claude")), "{provider:?}");
            if provider == Provider::Agy {
                assert_eq!(env.get("HOME").copied(), home.to_str());
            }
        }
        Ok(())
    }
}
