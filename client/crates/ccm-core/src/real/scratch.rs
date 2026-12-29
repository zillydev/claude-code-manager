//! Where a live test run may read, write and start a CLI: `Scratch`. `ccm-app --live` checks every folder its
//! environment names with it, a live backend starts hosts only in a folder it accepts (`RealConfig::live`), and the
//! live tests' sandboxes check themselves with it before writing anything.

use std::path::{Path, PathBuf};

use crate::opencode;

/// The rule `Scratch::check` holds a folder to.
pub const RULE: &str = "an existing folder strictly inside the temp dir or this checkout's client/target, under none of \
                        ~/Library, ~/.claude, ~/.gemini, ~/.codex, OpenCode's folders and <config>/claude-code-manager, with no \
                        symlink in it leading out";

/// Each folder OpenCode keeps, by its XDG variable and that one's default under the home.
const OPENCODE: [(&str, &str); 4] =
    [("XDG_DATA_HOME", ".local/share"), ("XDG_STATE_HOME", ".local/state"), ("XDG_CACHE_HOME", ".cache"), ("XDG_CONFIG_HOME", ".config")];

/// Folders strictly inside one of `allowed` and under none of `users`, all canonical.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scratch {
    allowed: Vec<PathBuf>,
    users: Vec<PathBuf>,
}

impl Scratch {
    /// Scratch folders inside `allowed`, never under `home`'s Library, .claude, .gemini, .codex and OpenCode's or
    /// `config_home`'s claude-code-manager (each as spelled and, when it exists, as it resolves).
    pub fn new(allowed: impl IntoIterator<Item = PathBuf>, home: &Path, config_home: &Path) -> Scratch {
        let users = ["Library", ".claude", ".gemini", ".codex"].map(|own| home.join(own));
        let opencode = OPENCODE.map(|(_, base)| home.join(base).join("opencode"));
        let users = users.into_iter().chain(opencode).chain([config_home.join("claude-code-manager")]);
        let users = users.flat_map(|dir| [dir.canonicalize().ok(), Some(dir)]).flatten().collect();
        Scratch { allowed: allowed.into_iter().filter_map(|dir| dir.canonicalize().ok()).collect(), users }
    }

    /// This checkout's: the temp dir and `client/target`, around `$HOME` and `$XDG_CONFIG_HOME` (else `~/.config`).
    pub fn from_env() -> Result<Scratch, String> {
        let home = std::env::home_dir().filter(|h| h.is_absolute()).ok_or("a live run needs an absolute HOME")?;
        let config_home = config_home(&home);
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let mut scratch = Scratch::new([std::env::temp_dir(), target], &home, &config_home);
        // Where the user moved OpenCode's to, whatever a sandbox's own variable says besides.
        let named = |key: &str| std::env::var_os(key).map(PathBuf::from).filter(|dir| dir.is_absolute());
        let moved = OPENCODE.iter().filter_map(|(key, _)| Some(named(key)?.join("opencode"))).chain(named(opencode::CONFIG_VAR));
        scratch.users.extend(moved.flat_map(|dir| [dir.canonicalize().ok(), Some(dir)]).flatten());
        Ok(scratch)
    }

    /// Whether `dir` (canonical) is one of the user's own folders or under one.
    pub fn users_own(&self, dir: &Path) -> bool {
        self.users.iter().any(|user| dir.starts_with(user))
    }

    /// `dir`, canonical, when it holds to `RULE`; why `what` is refused otherwise.
    pub fn check(&self, what: &str, dir: &Path) -> Result<PathBuf, String> {
        let refused = |why: &str| format!("a live run refuses {what} {}: {why}; it must be {RULE}", dir.display());
        if !dir.is_absolute() {
            return Err(refused("not an absolute path"));
        }
        let canonical = dir.canonicalize().ok().filter(|d| d.is_dir()).ok_or_else(|| refused("no such folder"))?;
        if self.users_own(&canonical) {
            return Err(refused("the user's own"));
        }
        if !self.allowed.iter().any(|place| canonical != *place && canonical.starts_with(place)) {
            return Err(refused("outside the scratch places"));
        }
        match leading_out(&canonical) {
            Some(link) => Err(refused(&format!("{} leads out of it", link.display()))),
            None => Ok(canonical),
        }
    }
}

/// `$XDG_CONFIG_HOME` when absolute, else `home/.config`: where `<config>/claude-code-manager` lies.
pub fn config_home(home: &Path) -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(xdg) if xdg.is_absolute() => xdg,
        _ => home.join(".config"),
    }
}

/// The first symlink under `dir` (canonical) that does not resolve to a path inside it; symlinks are never followed.
fn leading_out(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else { continue };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_symlink() => {
                    if !path.canonicalize().is_ok_and(|to| to.starts_with(dir)) {
                        return Some(path);
                    }
                }
                Ok(kind) if kind.is_dir() => stack.push(path),
                _ => {}
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn mkdir(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn a_scratch_folder_lies_inside_an_allowed_place_and_outside_the_users_stores() {
        let temp = tempfile::tempdir().unwrap();
        let temp = temp.path().canonicalize().unwrap();
        let (home, cfg, places) = (temp.join("home"), temp.join("cfg"), mkdir(&temp.join("places")));
        let scratch = Scratch::new([places.clone()], &home, &cfg);
        let ok = mkdir(&places.join("ok"));
        assert_eq!(scratch.check("X", &ok), Ok(ok.clone()));
        let refused = |dir: &Path| scratch.check("X", dir).unwrap_err();

        let library = mkdir(&home.join("Library/x"));
        let opencode = [".local/share/opencode/x", ".local/state/opencode/x", ".cache/opencode/x", ".config/opencode/x"];
        let stores = [".claude/x", ".gemini/x", ".codex/x"].into_iter().chain(opencode).map(|own| mkdir(&home.join(own)));
        for dir in [library.clone(), mkdir(&cfg.join("claude-code-manager/a"))].into_iter().chain(stores) {
            assert!(refused(&dir).contains("the user's own"), "{}", dir.display());
        }
        symlink(&library, places.join("link")).unwrap();
        assert!(refused(&places.join("link")).contains("the user's own"), "a symlink to the user's own");
        std::fs::write(places.join("file"), "").unwrap();
        assert!(refused(&places.join("file")).contains("no such folder"));
        assert!(refused(&places.join("missing")).contains("no such folder"));
        assert!(refused(&places).contains("outside the scratch places"), "the place itself");
        assert!(refused(&mkdir(&temp.join("elsewhere"))).contains("outside the scratch places"));
        assert!(refused(Path::new("places/ok")).contains("not an absolute path"));
    }

    #[test]
    fn a_scratch_place_under_the_users_stores_accepts_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap().join("home");
        // A TMPDIR pointed into ~/Library makes the temp dir an allowed place; the user's own still wins.
        let scratch = Scratch::new([mkdir(&home.join("Library/tmp"))], &home, &home.join(".config"));
        assert!(scratch.check("X", &mkdir(&home.join("Library/tmp/run"))).unwrap_err().contains("the user's own"));
    }

    #[test]
    fn a_symlink_inside_a_scratch_folder_may_only_point_inside_it() {
        let temp = tempfile::tempdir().unwrap();
        let temp = temp.path().canonicalize().unwrap();
        let scratch = Scratch::new([temp.clone()], &temp.join("home"), &temp.join("cfg"));
        let dir = mkdir(&temp.join("root"));
        mkdir(&dir.join("log"));
        std::fs::write(dir.join("log/cli.log"), "").unwrap();
        symlink("log/cli.log", dir.join("cli.log")).unwrap();
        assert_eq!(scratch.check("X", &dir), Ok(dir.clone()), "agy's own cli.log link");
        let library = mkdir(&temp.join("home/Library"));
        symlink(&library, mkdir(&dir.join("deep/er")).join("config")).unwrap();
        assert!(scratch.check("X", &dir).unwrap_err().contains("deep/er/config leads out"));
        std::fs::remove_file(dir.join("deep/er/config")).unwrap();
        symlink(dir.join("gone"), dir.join("dangling")).unwrap();
        assert!(scratch.check("X", &dir).unwrap_err().contains("dangling leads out"), "a dangling link resolves nowhere");
    }
}
