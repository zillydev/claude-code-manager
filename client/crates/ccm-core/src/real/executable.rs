use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use claude_code_manager_core::store::opencode::BUNDLED;

const OPENCODE: &str = "opencode";

/// A CLI to run and the PATH to give it (`None` keeps the inherited one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Found {
    pub(super) program: PathBuf,
    pub(super) path: Option<String>,
}

/// The program that a start of the CLI `name` runs in a shell with this `path`, or what to do about having none.
pub fn installed(name: &str, home: Option<&Path>, path: Option<&str>) -> Result<PathBuf, String> {
    Search::CLI.find(name, "", home, path, is_runnable).map(|found| found.program)
}

#[derive(Clone, Copy)]
pub(super) enum Search {
    MacApp,
    MacCli,
    Unix,
}

impl Search {
    pub(super) const APP: Self = if cfg!(target_os = "macos") { Self::MacApp } else { Self::Unix };
    pub(super) const CLI: Self = if cfg!(target_os = "macos") { Self::MacCli } else { Self::Unix };

    /// Install folders searched after PATH (`~` is the user's home). OpenCode's installer has its own, which it adds to the
    /// PATH in files a login shell alone does not read.
    fn dirs(self, name: &str) -> impl Iterator<Item = &'static str> + Clone + use<> {
        let shared: &[&str] = match self {
            Self::MacApp | Self::MacCli => &["~/.local/bin", "/opt/homebrew/bin", "/usr/local/bin"],
            Self::Unix => &["~/.local/bin", "/usr/local/bin"],
        };
        (name == OPENCODE).then_some("~/.opencode/bin").into_iter().chain(shared.iter().copied())
    }

    /// The folders a Mac keeps apps in, for the one whose desktop app carries its program.
    fn apps(self, name: &str) -> &'static [&'static str] {
        if name == OPENCODE && !matches!(self, Self::Unix) { &["~/Applications", "/Applications"] } else { &[] }
    }

    fn configurable(self, name: &str) -> bool {
        matches!(self, Self::MacApp) && matches!(name, "agy" | "codex" | OPENCODE)
    }

    fn missing(self, name: &str, has_path: bool, dirs: &[&str]) -> String {
        let path = match (self, has_path) {
            (_, false) => "",
            (Self::MacApp, true) => "on your login-shell PATH and ",
            (_, true) => "on PATH and ",
        };
        let app = if self.apps(name).is_empty() { "" } else { " and OpenCode.app" };
        let advice = match self {
            Self::MacApp if self.configurable(name) => {
                "Add its folder to PATH in your login profile (~/.zprofile for zsh), or set its path in Settings → Sessions."
            }
            Self::MacApp => "Add its folder to PATH in your login profile (~/.zprofile for zsh).",
            Self::MacCli => "Add its folder to PATH in your shell profile before starting ccm.",
            Self::Unix => "Add its folder to PATH in your shell profile (for example, ~/.profile) before starting ccm.",
        };
        let get = match self {
            _ if name != OPENCODE => "",
            Self::Unix => {
                " If you have none, install OpenCode's command line, or its desktop app from the .deb or .rpm package (ccm can't \
                 reach the one inside an AppImage): https://opencode.ai/download."
            }
            _ => " If you have none, install OpenCode's desktop app, which carries one, or its command line: https://opencode.ai/download.",
        };
        let daemon = match self {
            Self::MacApp => "",
            Self::MacCli | Self::Unix => {
                " The ccm daemon keeps its startup PATH until it goes a minute without live sessions or spawn attempts."
            }
        };
        format!("couldn't find the `{name}` executable: looked {path}in {}{app}. {advice}{get}{daemon}", dirs.join(", "))
    }

    /// Finds `name`: `explicit` (with `~/` expanded) when set, which must be runnable; else the first runnable `name` on
    /// `path`; else in `dirs`, whose folder then leads the PATH so what it shells out to resolves too; else in a desktop app.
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
        let dirs = self.dirs(name).filter(|d| home.is_some() || !d.starts_with("~/"));
        let on_path = path.into_iter().flat_map(|p| p.split(':')).filter(|d| !d.is_empty()).map(|d| (PathBuf::from(d), false));
        let mut packaged = None;
        for (dir, leads) in on_path.chain(dirs.clone().map(|d| (expand_home(d, home), true))) {
            let program = dir.join(name);
            if !runnable(&program) {
                continue;
            }
            if name == OPENCODE
                && let Some(own) = beside_window(&program).filter(|own| runnable(own))
            {
                packaged.get_or_insert(own);
                continue;
            }
            let led = leads.then(|| format!("{}:{}", dir.display(), path.unwrap_or("/usr/bin:/bin")));
            return Ok(Found { program, path: led.or_else(|| path.map(str::to_owned)) });
        }
        let mut apps = self.apps(name).iter().map(|dir| expand_home(dir, home).join("OpenCode.app/Contents/Resources").join(BUNDLED));
        if let Some(program) = packaged.or_else(|| apps.find(|p| runnable(p))) {
            return Ok(Found { program, path: path.map(str::to_owned) });
        }
        Err(self.missing(name, path.is_some(), &dirs.collect::<Vec<_>>()))
    }
}

/// Where the command line is if `program` is what OpenCode's Linux package puts on the PATH as `opencode`: its window.
fn beside_window(program: &Path) -> Option<PathBuf> {
    let real = program.canonicalize().ok();
    let prefix = real.as_deref().unwrap_or(program).parent()?.parent()?;
    Some(prefix.join("share/opencode").join(BUNDLED))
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
        Search::CLI.find(name, explicit, Some(Path::new("/home/u")), login, |p| present.iter().any(|q| Path::new(q) == p))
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
    fn an_installed_opencode_wins_over_the_one_in_its_desktop_app() {
        const OWN: &str = "/home/u/Applications/OpenCode.app/Contents/Resources/opencode-cli";
        const APP: &str = "/Applications/OpenCode.app/Contents/Resources/opencode-cli";
        let find = |search: Search, present: &[&str]| {
            search.find("opencode", "", Some(Path::new("/home/u")), Some("/x:/y"), |p| present.iter().any(|q| Path::new(q) == p))
        };
        let is = |program: &str, path: &str| Ok(Found { program: program.into(), path: Some(path.into()) });
        for search in [Search::MacApp, Search::MacCli] {
            assert_eq!(find(search, &[OWN, APP, "/y/opencode"]), is("/y/opencode", "/x:/y"));
            // Its installer's folder, which only the files of an interactive shell put on the PATH.
            let installed = is("/home/u/.opencode/bin/opencode", "/home/u/.opencode/bin:/x:/y");
            assert_eq!(find(search, &[APP, "/opt/homebrew/bin/opencode", "/home/u/.opencode/bin/opencode"]), installed);
            assert_eq!(find(search, &[OWN, APP]), is(OWN, "/x:/y"), "the user's own folder first");
            assert_eq!(find(search, &[APP]), is(APP, "/x:/y"), "what lies beside it is no command of the user's");
        }
        assert!(find(Search::Unix, &[OWN, APP]).is_err());
        assert!(found("codex", "", Some("/x"), &[APP, "/home/u/.opencode/bin/codex"]).is_err());
        assert_eq!(found("opencode", APP, Some("/y"), &[APP, "/y/opencode"]), is(APP, "/y"), "unless Settings names it");
    }

    /// It would open in place of starting a service.
    #[test]
    fn the_window_of_a_packaged_desktop_app_is_not_taken_for_its_program() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let program = |path: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        program("usr/bin/opencode");
        let own = program("usr/share/opencode/opencode-cli");
        std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
        let path = ["bin", "usr/bin", "local/bin"].map(|dir| root.join(dir).display().to_string()).join(":");
        let find = || Search::Unix.find("opencode", "", None, Some(&path), is_runnable).map(|found| found.program);
        assert_eq!(find(), Ok(own));
        let installed = program("local/bin/opencode");
        assert_eq!(find(), Ok(installed), "an installed one further on wins");
    }

    #[test]
    fn a_missing_opencode_is_told_about_both_ways_to_get_it() {
        for search in [Search::MacApp, Search::MacCli, Search::Unix] {
            let missing = |name: &str| search.find(name, "", None, Some("/bin"), |_| false).unwrap_err();
            let err = missing("opencode");
            assert!(err.contains("desktop app") && err.contains("command line") && err.contains("opencode.ai/download"), "{err}");
            let linux = matches!(search, Search::Unix);
            assert_eq!(err.contains("OpenCode.app"), !linux, "{err}");
            assert_eq!(err.contains(".deb or .rpm") && err.contains("AppImage"), linux, "{err}");
            assert!(!missing("codex").contains("OpenCode"));
        }
        let err = Search::MacCli.find("opencode", "", Some(Path::new("/home/u")), None, |_| false).unwrap_err();
        assert!(err.contains("looked in ~/.opencode/bin, ~/.local/bin, /opt/homebrew/bin, /usr/local/bin and OpenCode.app."), "{err}");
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
        for name in ["claude", "agy", "codex", "opencode"] {
            let err = Search::MacApp.find(name, "", None, Some("/bin"), |_| false).unwrap_err();
            assert!(err.contains("login-shell PATH") && err.contains("~/.zprofile") && err.contains("/opt/homebrew/bin"), "{err}");
            assert_eq!(err.contains("Settings"), name != "claude", "{err}");
            assert!(!err.contains("daemon"), "{err}");
        }
        let invalid = Search::MacApp.find("agy", "/bad", None, None, |_| false).unwrap_err();
        assert!(invalid.contains("Settings → Sessions"), "{invalid}");
    }
}
