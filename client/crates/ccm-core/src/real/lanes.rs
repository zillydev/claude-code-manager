//! The agents' lanes: the sandboxes `scripts/real-claude.sh` and `scripts/real-agy.sh` keep under
//! `<config>/claude-code-manager/agents`. `claimed` is the one fail-closed check every live run (L2's real-lane rig, L4's
//! `ccm-app --live-lanes`) passes first: no inherited variable can move a store, both lanes exist, and this checkout's
//! wrapper claimed both for a process this one descends from.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use ccm_domain::Provider;

use crate::process::parent_pid;

pub const ENV: &str = "live lanes refuse inherited CLAUDE*, AGY_*, GEMINI_*, ANTIGRAVITY_*, CCM_AGY_*, ANTHROPIC_* and GOOGLE_* \
                       variables: run through client/scripts/live-tests.sh or real-lane-tests.sh";
pub const LANE: &str =
    "live lanes need <config>/claude-code-manager/agents/claude and agents/agy-home (scripts/real-claude.sh, scripts/real-agy.sh)";
pub const HOLDER: &str = "live lanes need both lanes claimed by this checkout for an ancestor process: run make test-client-l4 or \
                          make smoke-real-core";
/// Variables that could point a CLI or the app at another store, config or account than the lane's.
pub const REFUSED_PREFIXES: [&str; 7] = ["CLAUDE", "AGY_", "GEMINI_", "ANTIGRAVITY_", "CCM_AGY_", "ANTHROPIC_", "GOOGLE_"];

/// How far `ancestors` climbs; a deeper chain is a loop or not worth trusting.
const MAX_ANCESTORS: usize = 64;

/// Both lanes, canonical: Claude's config dir, and the home agy runs under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lanes {
    pub claude: PathBuf,
    pub agy_home: PathBuf,
}

impl Lanes {
    /// agy's store under its lane.
    pub fn agy_store(&self) -> PathBuf {
        super::agy_store(&self.agy_home)
    }

    /// The lane `provider`'s CLI runs in; its sessions start only strictly inside it.
    pub fn of(&self, provider: Provider) -> &Path {
        match provider {
            Provider::Claude => &self.claude,
            Provider::Agy => &self.agy_home,
        }
    }
}

/// `$XDG_CONFIG_HOME` when absolute, else `home/.config`: where the lane scripts put `claude-code-manager`.
pub fn config_home(xdg: Option<&OsStr>, home: &Path) -> PathBuf {
    match xdg.map(Path::new) {
        Some(xdg) if xdg.is_absolute() => xdg.to_path_buf(),
        _ => home.join(".config"),
    }
}

/// Whether a live run refuses to inherit `key`: it starts with one of `REFUSED_PREFIXES`.
pub fn refused(key: &OsStr) -> bool {
    REFUSED_PREFIXES.iter().any(|p| key.as_encoded_bytes().starts_with(p.as_bytes()))
}

/// `ENV`, naming the first of `keys` that is `refused`.
pub fn inherited_refusal<K: AsRef<OsStr>>(keys: impl IntoIterator<Item = K>) -> Option<String> {
    keys.into_iter().find_map(|key| {
        let key = key.as_ref();
        refused(key).then(|| format!("{ENV} ({})", key.to_string_lossy()))
    })
}

/// Whether a holder file `lane_claim` wrote (checkout, pid, start time) names `checkout` and one of `ancestors` whose
/// `started` time matches line 3, so a stale claim whose pid an ancestor later reused does not pass.
pub fn holder_ok(text: &str, checkout: &Path, ancestors: &[i32], started: impl Fn(i32) -> Option<String>) -> bool {
    let mut lines = text.lines();
    let (Some(dir), Some(pid), Some(since)) = (lines.next(), lines.next(), lines.next()) else {
        return false;
    };
    let ours = !dir.is_empty() && fs::canonicalize(dir).is_ok_and(|dir| dir == checkout);
    let Ok(pid) = pid.parse::<i32>() else {
        return false;
    };
    let since = since.trim();
    ours && ancestors.contains(&pid) && !since.is_empty() && started(pid).is_some_and(|now| now == since)
}

/// Process `pid`'s start time as `ps -o lstart=` prints it, trimmed: the form `lane-lib.sh`'s `started` writes.
pub fn started(pid: i32) -> Option<String> {
    let out = std::process::Command::new("ps").args(["-o", "lstart=", "-p", &pid.to_string()]).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (out.status.success() && !text.is_empty()).then(|| text.to_owned())
}

/// The worktree this crate was built in, canonical.
pub fn checkout() -> Option<PathBuf> {
    fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).ok()
}

/// This process's parent, grandparent and so on, up to but not including launchd/init.
pub fn ancestors() -> Vec<i32> {
    let mut chain = Vec::new();
    let Ok(mut pid) = i32::try_from(std::process::id()) else {
        return chain;
    };
    while chain.len() < MAX_ANCESTORS {
        match parent_pid(pid) {
            Some(parent) if parent > 1 => {
                chain.push(parent);
                pid = parent;
            }
            _ => break,
        }
    }
    chain
}

/// Whether `dir` is strictly inside `lane`, both with symlinks and `..` resolved; false when either cannot be.
pub fn inside(lane: &Path, dir: &Path) -> bool {
    match (fs::canonicalize(lane), fs::canonicalize(dir)) {
        (Ok(lane), Ok(dir)) => dir != lane && dir.starts_with(&lane),
        _ => false,
    }
}

/// Both lanes under `config_home`, canonical, when both are folders that are not themselves symlinks and neither is
/// `home` or inside its .claude or .gemini; `LANE` otherwise.
pub fn resolve(config_home: &Path, home: &Path) -> Result<Lanes, &'static str> {
    let agents = fs::canonicalize(agents_dir(config_home)).map_err(|_| LANE)?;
    // A symlinked lane would hand the CLIs wherever it points, so each lane must canonicalize to its own spelling.
    let lane = |name: &str| fs::canonicalize(agents.join(name)).ok().filter(|p| p.is_dir() && *p == agents.join(name));
    let (Some(claude), Some(agy_home)) = (lane("claude"), lane("agy-home")) else {
        return Err(LANE);
    };
    let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let users = [home.join(".claude"), home.join(".gemini")];
    let theirs = |lane: &Path| lane == home || users.iter().any(|dir| lane.starts_with(dir));
    if theirs(&claude) || theirs(&agy_home) { Err(LANE) } else { Ok(Lanes { claude, agy_home }) }
}

/// The lanes, once this process may run live on them: `ENV`, `LANE` or `HOLDER` otherwise, checked in that order.
pub fn claimed() -> Result<Lanes, String> {
    if let Some(refusal) = inherited_refusal(std::env::vars_os().map(|(key, _)| key)) {
        return Err(refusal);
    }
    let home = std::env::home_dir().unwrap_or_default();
    let config = config_home(std::env::var_os("XDG_CONFIG_HOME").as_deref(), &home);
    // An unset or relative HOME would resolve the lanes against the working directory.
    if !config.is_absolute() {
        return Err(LANE.to_owned());
    }
    let lanes = resolve(&config, &home).map_err(str::to_owned)?;
    let checkout = checkout().ok_or(HOLDER)?;
    let ancestors = ancestors();
    // The scripts write the holders beside the lanes they name, so read them from the same uncanonicalized folder.
    let agents = agents_dir(&config);
    let held = |name: &str| holder_ok(&fs::read_to_string(agents.join(name)).unwrap_or_default(), &checkout, &ancestors, started);
    if held("holder") && held("agy-holder") { Ok(lanes) } else { Err(HOLDER.to_owned()) }
}

fn agents_dir(config_home: &Path) -> PathBuf {
    config_home.join("claude-code-manager").join("agents")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;

    /// A fresh folder for one test, removed when it ends.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Temp {
            let dir = std::env::temp_dir().join(format!("ccm-lanes-{}-{name}", std::process::id()));
            fs::remove_dir_all(&dir).ok();
            mkdir(&dir);
            Temp(dir)
        }

        fn canonical(&self) -> PathBuf {
            fs::canonicalize(&self.0).unwrap_or_else(|e| panic!("canonicalize {}: {e}", self.0.display()))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn mkdir(dir: &Path) {
        fs::create_dir_all(dir).unwrap_or_else(|e| panic!("mkdir {}: {e}", dir.display()));
    }

    fn symlink(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap_or_else(|e| panic!("symlink {}: {e}", link.display()));
    }

    fn here() -> PathBuf {
        checkout().unwrap_or_else(|| panic!("this crate's checkout does not resolve"))
    }

    const SINCE: &str = "Thu Dec  5 10:00:00 2026";

    fn holder(dir: &Path, pid: &str, since: &str) -> String {
        format!("{}\n{pid}\n{since}\n", dir.display())
    }

    #[test]
    fn holder_ok_needs_this_checkout_and_an_ancestor_pid_started_when_recorded() {
        let parent = ancestors().first().copied().unwrap_or_else(|| panic!("no ancestors"));
        let (here, pid) = (here(), parent.to_string());
        let other = Temp::new("other-checkout");
        let at = |_: i32| Some(SINCE.to_owned());
        assert!(holder_ok(&holder(&here, &pid, SINCE), &here, &[parent], at));
        assert!(holder_ok(&holder(&here.join("client").join(".."), &pid, SINCE), &here, &[parent], at), "a `..` detour");
        assert!(!holder_ok(&holder(&other.0, &pid, SINCE), &here, &[parent], at), "another checkout");
        assert!(!holder_ok(&holder(&here, "12ab", SINCE), &here, &[parent], at), "a non-numeric pid");
        assert!(!holder_ok(&format!("{}\n", here.display()), &here, &[parent], at), "no line 2");
        assert!(!holder_ok("", &here, &[parent], at), "empty");
        assert!(!holder_ok(&holder(&here, "1", SINCE), &here, &[parent], at), "pid 1 is not an ancestor");
        let reused = holder(&here, &pid, "Mon Jan  1 00:00:00 2024");
        assert!(!holder_ok(&reused, &here, &[parent], at), "an ancestor that reused the claimer's pid");
        assert!(!holder_ok(&format!("{}\n{pid}\n", here.display()), &here, &[parent], at), "no line 3");
        assert!(!holder_ok(&holder(&here, &pid, ""), &here, &[parent], |_| Some(String::new())), "an empty line 3");
        assert!(!holder_ok(&holder(&here, &pid, SINCE), &here, &[parent], |_| None), "a start time ps will not give");
    }

    #[test]
    fn started_reads_what_lane_claim_records() {
        let parent = ancestors().first().copied().unwrap_or_else(|| panic!("no ancestors"));
        let since = started(parent).unwrap_or_else(|| panic!("ps gives no start time for {parent}"));
        assert!(holder_ok(&holder(&here(), &parent.to_string(), &since), &here(), &[parent], started));
        assert_eq!(started(-1), None);
    }

    #[test]
    fn inherited_refusal_names_each_refused_prefix() {
        let refused = REFUSED_PREFIXES
            .iter()
            .map(|p| format!("{p}X"))
            .chain(["CLAUDE_CODE_MANAGER_CONFIG_DIR", "CLAUDECODE", "ANTHROPIC_API_KEY", "GOOGLE_API_KEY"].map(str::to_owned));
        for key in refused {
            assert_eq!(inherited_refusal(["HOME", key.as_str()]), Some(format!("{ENV} ({key})")));
        }
        assert_eq!(inherited_refusal(["HOME", "PATH", "XDG_CONFIG_HOME", "CCM_REAL_RUN"]), None);
    }

    #[test]
    fn lanes_sh_scrubs_exactly_the_refused_prefixes() {
        let script = include_str!("../../../../scripts/lanes.sh");
        let alternation = script
            .lines()
            .find_map(|line| line.split_once("=~ ^(").and_then(|(_, rest)| rest.split_once(')')).map(|(alt, _)| alt))
            .unwrap_or_else(|| panic!("client/scripts/lanes.sh has no `=~ ^(...)` scrub regex"));
        let mut scrubbed: Vec<&str> = alternation.split('|').collect();
        let mut prefixes = REFUSED_PREFIXES.to_vec();
        scrubbed.sort_unstable();
        prefixes.sort_unstable();
        assert_eq!(scrubbed, prefixes, "lanes_scrub_env's regex in client/scripts/lanes.sh must list REFUSED_PREFIXES");
    }

    #[test]
    fn config_home_ignores_a_relative_xdg() {
        let home = Path::new("/Users/someone");
        assert_eq!(config_home(Some(OsStr::new("rel/config")), home), home.join(".config"));
        assert_eq!(config_home(Some(OsStr::new("")), home), home.join(".config"));
        assert_eq!(config_home(None, home), home.join(".config"));
        assert_eq!(config_home(Some(OsStr::new("/x/config")), home), PathBuf::from("/x/config"));
    }

    #[test]
    fn resolve_needs_both_lanes_as_folders() {
        let temp = Temp::new("resolve");
        let (agents, home) = (temp.0.join("config/claude-code-manager/agents"), temp.0.join("home"));
        mkdir(&agents.join("claude"));
        assert_eq!(resolve(&temp.0.join("config"), &home), Err(LANE), "no agy-home");
        fs::write(agents.join("agy-home"), "").unwrap_or_else(|e| panic!("write: {e}"));
        assert_eq!(resolve(&temp.0.join("config"), &home), Err(LANE), "a file for agy-home");
        fs::remove_file(agents.join("agy-home")).unwrap_or_else(|e| panic!("rm: {e}"));
        mkdir(&agents.join("agy-home"));
        symlink(&temp.0.join("config"), &temp.0.join("linked"));
        let lanes = resolve(&temp.0.join("linked"), &home).unwrap_or_else(|e| panic!("resolve: {e}"));
        let canonical = temp.canonical().join("config/claude-code-manager/agents");
        assert_eq!(lanes, Lanes { claude: canonical.join("claude"), agy_home: canonical.join("agy-home") });
        assert_eq!(lanes.of(Provider::Agy), canonical.join("agy-home"));
        assert_eq!(lanes.agy_store(), canonical.join("agy-home/.gemini/antigravity-cli"));
    }

    #[test]
    fn resolve_refuses_a_symlinked_lane() {
        let temp = Temp::new("resolve-symlinked");
        let (agents, home) = (temp.0.join("config/claude-code-manager/agents"), temp.0.join("home"));
        mkdir(&agents.join("agy-home"));
        mkdir(&home.join(".claude"));
        mkdir(&temp.0.join("elsewhere"));
        symlink(&temp.0.join("elsewhere"), &agents.join("claude"));
        assert_eq!(resolve(&temp.0.join("config"), &home), Err(LANE), "a lane symlinked out of agents/");
        fs::remove_file(agents.join("claude")).unwrap_or_else(|e| panic!("rm: {e}"));
        symlink(&home.join(".claude"), &agents.join("claude"));
        assert_eq!(resolve(&temp.0.join("config"), &home), Err(LANE), "claude symlinked to the user's store");
        fs::remove_file(agents.join("claude")).unwrap_or_else(|e| panic!("rm: {e}"));
        mkdir(&agents.join("claude"));
        fs::remove_dir(agents.join("agy-home")).unwrap_or_else(|e| panic!("rmdir: {e}"));
        symlink(&home, &agents.join("agy-home"));
        assert_eq!(resolve(&temp.0.join("config"), &home), Err(LANE), "agy-home symlinked to home");
    }

    #[test]
    fn resolve_refuses_lanes_that_are_the_users_own() {
        let temp = Temp::new("resolve-users");
        let home = temp.0.join("home");
        let agents = home.join(".claude/claude-code-manager/agents");
        mkdir(&agents.join("claude"));
        mkdir(&agents.join("agy-home"));
        assert_eq!(resolve(&home.join(".claude"), &home), Err(LANE), "lanes inside the user's ~/.claude");
        let agents = temp.0.join("config/claude-code-manager/agents");
        mkdir(&agents.join("claude"));
        mkdir(&agents.join("agy-home"));
        assert_eq!(resolve(&temp.0.join("config"), &agents.join("agy-home")), Err(LANE), "agy-home is home");
    }

    #[test]
    fn inside_means_strictly_within_the_lane_once_resolved() {
        let temp = Temp::new("inside");
        let (lane, sibling, outside) = (temp.0.join("lane"), temp.0.join("sibling"), temp.0.join("outside"));
        for dir in [lane.join("child"), sibling.clone(), outside.clone()] {
            mkdir(&dir);
        }
        symlink(&outside, &lane.join("escape"));
        assert!(inside(&lane, &lane.join("child")));
        assert!(!inside(&lane, &lane), "the lane itself");
        assert!(!inside(&lane, &sibling), "a sibling");
        assert!(!inside(&lane, &lane.join("../sibling")), "a `..` escape");
        assert!(!inside(&lane, &lane.join("escape")), "a symlink out of the lane");
        assert!(!inside(&lane, &lane.join("missing")), "a folder that does not exist");
    }

    #[test]
    fn ancestors_start_at_this_process_parent() {
        // SAFETY: getppid(2) takes no arguments and cannot fail.
        let parent = unsafe { libc::getppid() };
        assert_eq!(ancestors().first(), Some(&parent));
    }
}
