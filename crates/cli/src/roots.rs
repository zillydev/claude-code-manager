use claude_code_manager_core::store::paths::{self, Roots};

use super::live::RootFlag;
use super::Cli;

/// The roots to read. Naming one root leaves every other provider out unless its root was named too,
/// by flag or by its environment variable: a fixture root must not pull in the user's real sessions.
pub(super) fn roots_from(
    mut roots: Roots,
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> std::io::Result<Roots> {
    if roots.is_empty() {
        return Roots::from_env();
    }
    if roots.claude.is_none() {
        roots.claude = paths::claude_root_from(env("CLAUDE_CONFIG_DIR"), None)?;
    }
    if roots.agy.is_none() {
        roots.agy = paths::AgyOverrides::from_env(&env)?.store(None);
    }
    if roots.codex.is_none() {
        roots.codex = paths::codex_root_from(env("CODEX_HOME"), None)?;
    }
    Ok(roots)
}

impl Cli {
    pub(super) fn session_roots(&self) -> std::io::Result<Roots> {
        roots_from(Roots { claude: self.root.clone(), agy: self.agy_root.clone(), codex: self.codex_root.clone() }, |var| std::env::var_os(var))
    }

    /// The reader's root flags given, each with the variable that names that root for a live daemon.
    pub(super) fn root_flags(&self) -> Vec<RootFlag> {
        [
            (&self.root, "--root", "CLAUDE_CONFIG_DIR"),
            (&self.agy_root, "--agy-root", "CCM_AGY_HOME (its store is <home>/.gemini/antigravity-cli)"),
            (&self.codex_root, "--codex-root", "CODEX_HOME"),
        ]
        .into_iter()
        .filter(|(given, ..)| given.is_some())
        .map(|(_, flag, var)| RootFlag { flag, var })
        .collect()
    }
}
