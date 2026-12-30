//! `ccm`'s own flags for the folders the readers read, and the roots they and the environment name.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::{Args, CommandFactory};
use claude_code_manager_core::store::opencode;
use claude_code_manager_core::store::paths::{self, Roots};
use claude_code_manager_query::out::Commands;

use super::live::RootFlag;
use super::sessions::shell_word;
use super::Cli;

/// The flags that name a folder to read, one per CLI.
#[derive(Args, Debug)]
pub(super) struct RootArgs {
    /// Read Claude Code sessions from here instead of ~/.claude. Naming any root reads only the providers whose root
    /// is named, by flag or environment variable.
    #[arg(long, value_name = "PATH")]
    root: Option<PathBuf>,

    /// Read Antigravity CLI sessions from here instead of ~/.gemini/antigravity-cli.
    #[arg(long, value_name = "PATH")]
    agy_root: Option<PathBuf>,

    /// Read Codex CLI sessions from here instead of $CODEX_HOME or ~/.codex.
    #[arg(long, value_name = "PATH")]
    codex_root: Option<PathBuf>,

    /// Read OpenCode sessions from here instead of $OPENCODE_DB or ~/.local/share/opencode/opencode.db: the database, or
    /// the folder holding its opencode.db.
    #[arg(long, value_name = "PATH")]
    opencode_root: Option<PathBuf>,
}

impl RootArgs {
    pub(super) fn resolve(&self) -> std::io::Result<Roots> {
        let env = |var: &str| std::env::var_os(var);
        let opencode = self.opencode_root.as_deref().map(|path| opencode_at(path, env)).transpose()?;
        roots_from(Roots { claude: self.root.clone(), agy: self.agy_root.clone(), codex: self.codex_root.clone(), opencode }, env)
    }

    /// How the commands an output suggests start, with these flags as typed; only `ccm sessions` reads the cache.
    pub(super) fn commands(&self, cache_dir: Option<&Path>) -> Commands {
        let typed = |flag: &str, path: Option<&Path>| path.map(|p| format!(" {flag} {}", shell_word(&p.to_string_lossy()))).unwrap_or_default();
        let roots: String = [("--root", &self.root), ("--agy-root", &self.agy_root), ("--codex-root", &self.codex_root), ("--opencode-root", &self.opencode_root)]
            .into_iter()
            .map(|(flag, path)| typed(flag, path.as_deref()))
            .collect();
        Commands { session: format!("ccm{roots} session"), sessions: format!("ccm{roots}{} sessions", typed("--cache-dir", cache_dir)) }
    }

    /// The flags given, each with the variable that names that root for a live daemon.
    pub(super) fn given(&self) -> Vec<RootFlag> {
        [
            (&self.root, "--root", "CLAUDE_CONFIG_DIR"),
            (&self.agy_root, "--agy-root", "CCM_AGY_HOME (its store is <home>/.gemini/antigravity-cli)"),
            (&self.codex_root, "--codex-root", "CODEX_HOME"),
            (&self.opencode_root, "--opencode-root", opencode::DB_VAR),
        ]
        .into_iter()
        .filter(|(given, ..)| given.is_some())
        .map(|(_, flag, var)| RootFlag { flag, var })
        .collect()
    }
}

/// OpenCode's folders with the database `path` names: that file, or the one in that folder.
fn opencode_at(path: &Path, env: impl Fn(&str) -> Option<OsString>) -> std::io::Result<opencode::Home> {
    let path = std::path::absolute(path)?;
    let db = if path.is_dir() { path.join("opencode.db") } else { path };
    let env = |var: &str| env(var).filter(|_| var != opencode::DB_VAR);
    let home = opencode::Home::from_vars(env, env("HOME").as_deref().map(Path::new))?;
    Ok(opencode::Home { db, ..home.ok_or_else(|| std::io::Error::other("HOME is unset"))? })
}

/// The roots to read. Naming one root leaves every other provider out unless its root was named too,
/// by flag or by its environment variable: a fixture root must not pull in the user's real sessions.
fn roots_from(mut roots: Roots, env: impl Fn(&str) -> Option<OsString>) -> std::io::Result<Roots> {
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
    // XDG_DATA_HOME, which people set for every program, only moves the default.
    if roots.opencode.is_none() && [opencode::DB_VAR, opencode::HOME_VAR].iter().any(|var| env(var).is_some_and(|v| !v.is_empty())) {
        roots.opencode = opencode::Home::from_vars(&env, env("HOME").as_deref().map(Path::new))?;
    }
    Ok(roots)
}

/// A command line from its command on, past `ccm`'s own flags and their values: what clap could not parse still says
/// which command it was for.
pub(super) fn command_words(line: impl Iterator<Item = OsString>) -> Vec<String> {
    let ccm = Cli::command();
    let takes_value = |flag: &str| ccm.get_arguments().any(|a| a.get_long() == Some(flag) && a.get_action().takes_values());
    let mut words = line.skip(1).map(|word| word.to_string_lossy().into_owned());
    while let Some(word) = words.next() {
        if !word.starts_with('-') {
            return std::iter::once(word).chain(words).collect();
        }
        if word.strip_prefix("--").is_some_and(takes_value) {
            words.next();
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use super::*;

    #[test]
    fn a_command_is_found_past_every_flag_of_ccms_own() {
        let words = |line: &str| command_words(line.split(' ').map(OsString::from));
        let roots = "ccm --root a --agy-root b --codex-root c --opencode-root e --cache-dir d";
        assert_eq!(words(&format!("{roots} session wait --all")), ["session", "wait", "--all"]);
        assert_eq!(words("ccm --root=a --bogus automation runs --json"), ["automation", "runs", "--json"]);
        assert!(words("ccm --codex-root session").is_empty(), "a flag's value is no command");
        assert!(words("ccm").is_empty());
    }

    #[test]
    fn relative_env_roots_alongside_a_flag_use_the_callers_directory() -> Result<()> {
        let cwd = std::env::current_dir()?;
        let env = |key: &str| match key {
            "CLAUDE_CONFIG_DIR" => Some("claude".into()),
            "CCM_AGY_HOME" => Some("sandbox".into()),
            "CODEX_HOME" => Some("codex".into()),
            _ => None,
        };
        let flag = Roots { claude: Some("/fx".into()), ..Roots::default() };
        let roots = roots_from(flag, env)?;
        assert_eq!(roots.claude, Some("/fx".into()));
        assert_eq!(roots.agy, Some(paths::agy_store(&cwd.join("sandbox"))));
        assert_eq!(roots.codex, Some(cwd.join("codex")));
        let flag = Roots { codex: Some("/fx".into()), ..Roots::default() };
        assert_eq!(roots_from(flag, env)?.claude, Some(cwd.join("claude")));
        Ok(())
    }

    #[test]
    fn naming_one_root_leaves_the_other_providers_out() -> Result<()> {
        let none = |_: &str| None;
        let all_set = |var: &str| match var {
            "CLAUDE_CONFIG_DIR" => Some("/env/claude".into()),
            "CCM_AGY_ROOT" => Some("/env/agy".into()),
            "CODEX_HOME" => Some("/env/codex".into()),
            _ => None,
        };
        let r = |c: Option<&str>, a: Option<&str>, x: Option<&str>| {
            Roots { claude: c.map(PathBuf::from), agy: a.map(PathBuf::from), codex: x.map(PathBuf::from), opencode: None }
        };
        assert_eq!(roots_from(r(Some("/fx"), None, None), none)?, r(Some("/fx"), None, None));
        assert_eq!(roots_from(r(None, Some("/fx"), None), none)?, r(None, Some("/fx"), None));
        assert_eq!(roots_from(r(None, None, Some("/fx")), none)?, r(None, None, Some("/fx")));
        assert_eq!(roots_from(r(Some("/c"), Some("/a"), Some("/x")), all_set)?, r(Some("/c"), Some("/a"), Some("/x")), "a flag outranks the variable");
        // Another root named by its variable is a root someone chose, so it is read.
        assert_eq!(roots_from(r(Some("/fx"), None, None), all_set)?, r(Some("/fx"), Some("/env/agy"), Some("/env/codex")));
        assert_eq!(roots_from(r(None, None, Some("/fx")), all_set)?, r(Some("/env/claude"), Some("/env/agy"), Some("/fx")));
        let empty = |_: &str| Some("".into());
        assert_eq!(roots_from(r(None, None, Some("/fx")), empty)?, r(None, None, Some("/fx")));
        Ok(())
    }

    #[test]
    fn only_opencodes_own_variables_name_its_root_beside_another() -> Result<()> {
        let read = |set: &'static [(&str, &str)]| {
            let env = |var: &str| set.iter().chain(&[("HOME", "/h")]).find(|(key, _)| *key == var).map(|(_, value)| value.into());
            let db = |home: opencode::Home| home.db.display().to_string();
            Ok::<_, std::io::Error>(roots_from(Roots { claude: Some("/fx".into()), ..Roots::default() }, env)?.opencode.map(db))
        };
        assert_eq!(read(&[])?, None);
        assert_eq!(read(&[("XDG_DATA_HOME", "/x"), ("OPENCODE_DB", "")])?, None, "a fixture must not pull in the user's sessions");
        assert_eq!(read(&[("OPENCODE_DB", "/x/my.db")])?.as_deref(), Some("/x/my.db"));
        assert_eq!(read(&[("OPENCODE_DB", "my.db"), ("XDG_DATA_HOME", "/x")])?.as_deref(), Some("/x/opencode/my.db"));
        assert_eq!(read(&[("CCM_OPENCODE_HOME", "/t")])?.as_deref(), Some("/t/data/opencode/opencode.db"));
        Ok(())
    }

    #[test]
    fn the_opencode_flag_takes_its_database_or_the_folder_holding_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let env = |var: &str| match var {
            "OPENCODE_DB" => Some(":memory:".into()),
            "HOME" => Some("/h".into()),
            _ => None,
        };
        let at = |path: &Path| opencode_at(path, env).map(|home| (home.db, home.data));
        let data = PathBuf::from("/h/.local/share/opencode");
        assert_eq!(at(dir.path())?, (dir.path().join("opencode.db"), data.clone()));
        assert_eq!(at(&dir.path().join("other.db"))?, (dir.path().join("other.db"), data), "the flag outranks the variable");
        Ok(())
    }
}
