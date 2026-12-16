use claude_code_manager_core::store::paths::{self, Roots};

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
