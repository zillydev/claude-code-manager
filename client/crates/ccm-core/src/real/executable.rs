use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A CLI to run and the PATH to give it (`None` keeps the inherited one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub program: PathBuf,
    pub path: Option<String>,
}

/// Finds `name`: `explicit` (with `~/` expanded) when set, which must be runnable; else the first runnable `name` on
/// `path`; else in `FALLBACK_DIRS`, whose folder then leads the PATH so what it shells out to resolves too.
pub fn find_program(
    name: &str,
    explicit: &str,
    home: Option<&Path>,
    path: Option<&str>,
    runnable: impl Fn(&Path) -> bool,
) -> Result<Found, String> {
    Search::CLI.find(name, explicit, home, path, runnable)
}

/// Install folders searched after PATH (`~` is the user's home).
pub const FALLBACK_DIRS: &[&str] = Search::CLI.dirs();

#[derive(Clone, Copy)]
pub(super) enum Search {
    MacApp,
    MacCli,
    Unix,
}

impl Search {
    pub(super) const APP: Self = if cfg!(target_os = "macos") { Self::MacApp } else { Self::Unix };
    pub(super) const CLI: Self = if cfg!(target_os = "macos") { Self::MacCli } else { Self::Unix };

    const fn dirs(self) -> &'static [&'static str] {
        match self {
            Self::MacApp | Self::MacCli => &["~/.local/bin", "/opt/homebrew/bin", "/usr/local/bin"],
            Self::Unix => &["~/.local/bin", "/usr/local/bin"],
        }
    }

    fn configurable(self, name: &str) -> bool {
        matches!(self, Self::MacApp) && matches!(name, "agy" | "codex")
    }

    fn missing(self, name: &str, has_path: bool, dirs: &[&str]) -> String {
        let path = match (self, has_path) {
            (_, false) => "",
            (Self::MacApp, true) => "on your login-shell PATH and ",
            (_, true) => "on PATH and ",
        };
        let advice = match self {
            Self::MacApp if self.configurable(name) => {
                "Add its folder to PATH in your login profile (~/.zprofile for zsh), or set its path in Settings → Sessions."
            }
            Self::MacApp => "Add its folder to PATH in your login profile (~/.zprofile for zsh).",
            Self::MacCli => "Add its folder to PATH in your shell profile before starting ccm.",
            Self::Unix => "Add its folder to PATH in your shell profile (for example, ~/.profile) before starting ccm.",
        };
        let daemon = match self {
            Self::MacApp => "",
            Self::MacCli | Self::Unix => {
                " The ccm daemon keeps its startup PATH until it goes a minute without live sessions or spawn attempts."
            }
        };
        format!("couldn't find the `{name}` executable: looked {path}in {}. {advice}{daemon}", dirs.join(", "))
    }

    pub(super) fn find(
        self,
        name: &str,
        explicit: &str,
        home: Option<&Path>,
        path: Option<&str>,
        mut runnable: impl FnMut(&Path) -> bool,
    ) -> Result<Found, String> {
        let explicit = explicit.trim();
        if !explicit.is_empty() {
            let program = expand_home(explicit, home);
            if !runnable(&program) {
                let fix = if self.configurable(name) {
                    "Fix it under Settings → Sessions."
                } else {
                    "Check the configured binary path and its permissions."
                };
                return Err(format!("{} is not an executable file. {fix}", program.display()));
            }
            return Ok(Found { program, path: path.map(str::to_owned) });
        }
        let path = path.filter(|p| !p.trim_matches(':').is_empty());
        if let Some(path) = path
            && let Some(program) = path.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|p| runnable(p))
        {
            return Ok(Found { program, path: Some(path.to_owned()) });
        }
        let dirs = self.dirs().iter().copied().filter(|d| home.is_some() || !d.starts_with("~/"));
        for dir in dirs.clone().map(|d| expand_home(d, home)) {
            let program = dir.join(name);
            if runnable(&program) {
                let base = path.unwrap_or("/usr/bin:/bin");
                return Ok(Found { program, path: Some(format!("{}:{base}", dir.display())) });
            }
        }
        Err(self.missing(name, path.is_some(), &dirs.collect::<Vec<_>>()))
    }
}

fn expand_home(path: &str, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// A regular file someone may execute.
pub fn is_runnable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, explicit: &str, login: Option<&str>, present: &[&str]) -> Result<Found, String> {
        find_program(name, explicit, Some(Path::new("/home/u")), login, |p| present.iter().any(|q| Path::new(q) == p))
    }

    #[test]
    fn an_explicit_binary_wins_and_must_run() {
        let got = found("agy", "~/bin/agy", Some("/a:/b"), &["/home/u/bin/agy", "/a/agy"]);
        assert_eq!(got, Ok(Found { program: "/home/u/bin/agy".into(), path: Some("/a:/b".into()) }));
        assert!(found("agy", "/nope/agy", Some("/a"), &["/a/agy"]).is_err_and(|e| e.contains("/nope/agy is not an executable")));
    }

    #[test]
    fn the_login_path_comes_before_the_install_folders() {
        let got = found("claude", "", Some("/x::/y"), &["/y/claude", "/opt/homebrew/bin/claude"]);
        assert_eq!(got, Ok(Found { program: "/y/claude".into(), path: Some("/x::/y".into()) }));
        let got = found("claude", "", Some("/x"), &["/opt/homebrew/bin/claude", "/home/u/.local/bin/claude"]);
        assert_eq!(got, Ok(Found { program: "/home/u/.local/bin/claude".into(), path: Some("/home/u/.local/bin:/x".into()) }));
        let got = found("claude", "", None, &["/usr/local/bin/claude"]);
        assert_eq!(got, Ok(Found { program: "/usr/local/bin/claude".into(), path: Some("/usr/local/bin:/usr/bin:/bin".into()) }));
        assert!(found("claude", "", None, &[]).is_err_and(|e| e.contains("couldn't find the `claude` executable")));
    }

    #[test]
    fn standalone_search_reports_only_the_paths_it_checks() {
        for (search, dirs) in
            [(Search::Unix, "~/.local/bin, /usr/local/bin"), (Search::MacCli, "~/.local/bin, /opt/homebrew/bin, /usr/local/bin")]
        {
            let mut checked = Vec::new();
            let err = search
                .find("claude", "", Some(Path::new("/home/u")), Some("/bin"), |p| {
                    checked.push(p.parent().unwrap().display().to_string());
                    false
                })
                .unwrap_err();
            assert_eq!(checked.join(", "), format!("/bin, {}", dirs.replace('~', "/home/u")));
            assert!(err.contains(&format!("looked on PATH and in {dirs}.")), "{err}");
            assert!(err.contains("shell profile"), "{err}");
            assert!(err.contains("ccm daemon keeps its startup PATH"), "{err}");
            assert!(err.contains("a minute without live sessions or spawn attempts"), "{err}");
            for wrong in ["login-shell", "Settings", ".zprofile"] {
                assert!(!err.contains(wrong), "{err}");
            }
            let invalid = search.find("codex", "/bad", None, None, |_| false).unwrap_err();
            assert!(!invalid.contains("Settings"), "{invalid}");
        }
        let err = Search::Unix.find("claude", "", None, None, |_| false).unwrap_err();
        assert!(err.contains("~/.profile") && err.contains("looked in /usr/local/bin.") && !err.contains("homebrew"), "{err}");
    }

    #[test]
    fn mac_app_names_settings_only_for_configurable_providers() {
        for name in ["claude", "agy", "codex"] {
            let err = Search::MacApp.find(name, "", None, Some("/bin"), |_| false).unwrap_err();
            assert!(err.contains("login-shell PATH") && err.contains("~/.zprofile") && err.contains("/opt/homebrew/bin"), "{err}");
            assert_eq!(err.contains("Settings"), name != "claude", "{err}");
            assert!(!err.contains("daemon"), "{err}");
        }
        let invalid = Search::MacApp.find("agy", "/bad", None, None, |_| false).unwrap_err();
        assert!(invalid.contains("Settings → Sessions"), "{invalid}");
    }
}
