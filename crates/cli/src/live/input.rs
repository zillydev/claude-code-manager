//! What a live verb reads besides its flags: a prompt (an argument, `--file`, or stdin for `-`), session ID lists
//! (positional args, `-`, or `--file`), spawn cwd worktree checks, a duration (`90s`, `5m`, `1h`, `500ms`, bare
//! seconds), the caller's own session (the parent of what it spawns or forks) and an answer.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use claude_code_manager_core::registry::RegistryStore;
use claude_code_manager_core::store::paths::{resolve_session_id, Roots};
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::protocol::AnswerSpec;
use claude_code_manager_orch::OrchConfig;

/// A prompt: the argument, `-` to read stdin, or `--file`.
#[derive(Args, Debug)]
pub struct PromptArgs {
    /// The prompt, or `-` to read it from stdin.
    #[arg(value_name = "PROMPT")]
    pub prompt: Option<String>,
    /// Read the prompt from this file.
    #[arg(long, value_name = "FILE", conflicts_with = "prompt")]
    pub file: Option<PathBuf>,
}

impl PromptArgs {
    pub fn read(&self) -> Result<String> {
        let text = match (&self.prompt, &self.file) {
            (Some(p), None) if p == "-" => {
                let mut text = String::new();
                std::io::stdin()
                    .read_to_string(&mut text)
                    .context("reading the prompt from stdin")?;
                text
            }
            (Some(p), None) => p.clone(),
            (None, Some(file)) => std::fs::read_to_string(file)
                .with_context(|| format!("reading the prompt from {}", file.display()))?,
            (None, None) => bail!("give a prompt: as an argument, `-` to read stdin, or --file"),
            (Some(_), Some(_)) => bail!("give the prompt once: an argument or --file"),
        };
        if text.trim().is_empty() {
            bail!("the prompt is empty");
        }
        Ok(text)
    }
}

/// Resolves session IDs for `wait` / `close` from `--file`, stdin (`-`), or positional args.
pub fn session_ids(sessions: &[String], file: Option<&Path>) -> Result<Vec<String>> {
    session_ids_with_stdin(sessions, file, || {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .context("reading session ids from stdin")?;
        Ok(text)
    })
}

fn session_ids_with_stdin(
    sessions: &[String],
    file: Option<&Path>,
    read_stdin: impl FnOnce() -> Result<String>,
) -> Result<Vec<String>> {
    let ids = if let Some(path) = file {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading session ids from {}", path.display()))?;
        parse_session_ids(&text)
    } else {
        let mut read_stdin = Some(read_stdin);
        let has_stdin = sessions.iter().any(|s| s == "-");
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for arg in sessions {
            if arg == "-" {
                let Some(reader) = read_stdin.take() else {
                    bail!("give `-` at most once");
                };
                for id in parse_session_ids(&reader()?) {
                    if seen.insert(id.clone()) {
                        out.push(id);
                    }
                }
            } else {
                // Guard unsplit zsh `$IDS` before contacting the daemon; real paths with spaces still pass through.
                if arg.chars().any(char::is_whitespace) && !Path::new(arg).exists() {
                    bail!(
                        "session argument contains whitespace (zsh does not word-split $VAR): \
                         pass separate arguments, pipe to `-`, or use `--file`"
                    );
                }
                if !has_stdin || seen.insert(arg.clone()) {
                    out.push(arg.clone());
                }
            }
        }
        out
    };
    if ids.is_empty() {
        bail!("no session ids given");
    }
    Ok(ids)
}

fn parse_session_ids(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    for line in text.lines() {
        let body = line.split('#').next().unwrap_or("");
        for token in body.split_whitespace() {
            if seen.insert(token) {
                ids.push(token.to_owned());
            }
        }
    }
    ids
}

/// If `cwd` is inside a linked git worktree, returns `Some(main_checkout_root)` (or `Some(None)` for a bare repo).
/// Main checkouts, non-git folders and git submodules (whose gitdir lacks `commondir`) return `None`.
pub fn linked_worktree(cwd: &Path) -> Option<Option<PathBuf>> {
    let dot_git = cwd
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|p| p.exists())?;
    if dot_git.is_dir() {
        return None;
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let target = text.lines().next()?.trim().strip_prefix("gitdir:")?.trim();
    if target.is_empty() {
        return None;
    }
    let raw_git_dir = dot_git.parent()?.join(target);
    let commondir_rel = std::fs::read_to_string(raw_git_dir.join("commondir")).ok()?;
    let commondir_rel = commondir_rel.trim();
    if commondir_rel.is_empty() {
        return None;
    }
    let git_dir = raw_git_dir.canonicalize().ok()?;
    let common_dir = git_dir.join(commondir_rel).canonicalize().ok()?;
    if common_dir == git_dir {
        return None;
    }
    let main_root = (common_dir.file_name() == Some(OsStr::new(".git")))
        .then(|| common_dir.parent().map(Path::to_path_buf))
        .flatten();
    Some(main_root)
}

/// Check the canonical cwd before reading a prompt or contacting the daemon.
pub fn check_spawn_cwd(
    cwd: &Path,
    config_dir: &Path,
    allow_worktree: bool,
    allow_unregistered: bool,
) -> Result<()> {
    let store = RegistryStore::new(config_dir);
    let (registry, _) = store.admit_session(cwd)?;
    if !registry.spaces.is_empty() {
        if let Some((_, w)) = registry.containing(cwd) {
            if w.path != cwd {
                bail!(
                    "{} is a workspace subdirectory. Use --cwd {}",
                    cwd.display(),
                    w.path.display()
                );
            }
            return Ok(());
        }
        if let Some(space) = registry.space_at(cwd) {
            bail!(
                "{} is inside space {space}. Use --cwd with an active workspace root or run ccm workspace create --space {space}",
                cwd.display()
            );
        }
        if !allow_unregistered {
            bail!(
                "{} is unregistered. Use a registered workspace or pass --allow-unregistered",
                cwd.display()
            );
        }
    }
    if allow_worktree {
        return Ok(());
    }
    let Some(main_root) = linked_worktree(cwd) else {
        return Ok(());
    };
    match main_root {
        Some(root) => bail!(
            "{} is inside a linked git worktree (main checkout: {}); pass --cwd {} so repo rules and hooks load \
             from the repo root, or pass --allow-worktree to spawn in the worktree anyway",
            cwd.display(),
            root.display(),
            root.display(),
        ),
        None => bail!(
            "{} is inside a linked git worktree; pass --cwd <repo-root> or pass --allow-worktree to spawn in the \
             worktree anyway",
            cwd.display(),
        ),
    }
}

/// `500ms`, `90s`, `5m`, `1h`, or bare seconds, as milliseconds.
pub fn duration_ms(s: &str) -> Result<u64> {
    let t = s.trim();
    let bad = || anyhow!("'{s}' is not a duration: write 500ms, 90s, 5m or 1h");
    let (digits, scale) = if let Some(d) = t.strip_suffix("ms") {
        (d, 1)
    } else if let Some(d) = t.strip_suffix('s') {
        (d, 1000)
    } else if let Some(d) = t.strip_suffix('m') {
        (d, 60_000)
    } else if let Some(d) = t.strip_suffix('h') {
        (d, 3_600_000)
    } else {
        (t, 1000)
    };
    let n: u64 = digits.trim().parse().map_err(|_| bad())?;
    n.checked_mul(scale).ok_or_else(bad)
}

/// OpenCode's first: its service sets it on every command, while the session keeps the `CCM_SESSION_ID` of whichever
/// client gave it an environment last.
const OWN_SESSION_VARS: [&str; 5] = [
    "OPENCODE_SESSION_ID",
    "CCM_SESSION_ID",
    "CLAUDE_CODE_SESSION_ID",
    "ANTIGRAVITY_CONVERSATION_ID",
    "CODEX_THREAD_ID",
];

/// The IDs the caller's own session goes by, the likeliest first.
pub fn own_sessions(var: impl Fn(&str) -> Option<String>) -> impl Iterator<Item = String> {
    OWN_SESSION_VARS
        .iter()
        .filter_map(move |k| var(k))
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// What a spawn or a fork nests under: the full id of the session `--parent` names, else the caller's own session from the first
/// nonblank variable.
pub fn spawn_parent(
    explicit: Option<&str>,
    cfg: &OrchConfig,
    var: impl Fn(&str) -> Option<String>,
) -> Result<Option<String>> {
    let mut own = own_sessions(var);
    let Some(named) = explicit else {
        return Ok(own.next());
    };
    let roots = Roots {
        claude: Some(cfg.claude_root.clone()),
        agy: Some(cfg.agy_root.clone()),
        codex: Some(cfg.codex_root.clone()),
        opencode: cfg.opencode.clone(),
    };
    // A worker is journaled before its CLI writes a file, and a renamed one still answers to its first id.
    let journaled = Journal::new(&cfg.state_dir).load().into_iter();
    let mut known: Vec<(String, String)> = journaled
        .flat_map(|s| {
            let names = s.aliases.into_iter().chain([s.session.clone()]);
            names
                .map(|name| (s.session.clone(), name))
                .collect::<Vec<_>>()
        })
        .collect();
    for id in own {
        let journaled = known.iter().find(|(_, name)| *name == id);
        let session = journaled.map_or_else(|| id.clone(), |(session, _)| session.clone());
        known.push((session, id));
    }
    resolve_session_id(&roots, known, named.trim())
        .map(Some)
        .map_err(|e| anyhow!("--parent: {e}"))
}

/// How `ccm session answer` was told to answer.
pub struct AnswerFlags<'a> {
    pub picks: &'a [String],
    pub text: Option<&'a str>,
    pub answers: Option<&'a str>,
    pub allow: bool,
    pub deny: bool,
    pub reason: Option<&'a str>,
    pub dismiss: bool,
    pub stdin: bool,
}

impl AnswerFlags<'_> {
    pub fn spec(&self) -> Result<AnswerSpec> {
        let given = [
            !self.picks.is_empty(),
            self.text.is_some(),
            self.answers.is_some(),
            self.allow,
            self.deny,
            self.dismiss,
            self.stdin,
        ];
        if given.iter().filter(|g| **g).count() != 1 {
            bail!("answer one way: option picks, --text, --stdin, --answers, --allow, --deny or --dismiss");
        }
        if self.stdin {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .context("reading the answer from stdin")?;
            return Ok(AnswerSpec::Text {
                text: text.trim_end_matches(['\n', '\r']).to_owned(),
            });
        }
        if let Some(text) = self.text {
            return Ok(AnswerSpec::Text {
                text: text.to_owned(),
            });
        }
        if let Some(json) = self.answers {
            let value = serde_json::from_str(json).context("--answers takes JSON")?;
            return Ok(AnswerSpec::Json { value });
        }
        if self.allow {
            return Ok(AnswerSpec::Allow);
        }
        if self.deny {
            return Ok(AnswerSpec::Deny {
                reason: self.reason.map(str::to_owned),
            });
        }
        if self.dismiss {
            return Ok(AnswerSpec::Dismiss);
        }
        Ok(AnswerSpec::Choose {
            picks: self.picks.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_code_manager_orch::{machine::Entry, Provider};

    #[test]
    fn a_duration_takes_a_unit_or_is_seconds() {
        assert_eq!(duration_ms("500ms").unwrap(), 500);
        assert_eq!(duration_ms("90s").unwrap(), 90_000);
        assert_eq!(duration_ms("5m").unwrap(), 300_000);
        assert_eq!(duration_ms("2h").unwrap(), 7_200_000);
        assert_eq!(duration_ms("30").unwrap(), 30_000);
        assert!(duration_ms("soon").is_err());
        assert!(duration_ms("-5s").is_err());
    }

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn each_harness_names_the_callers_own_session() {
        for k in OWN_SESSION_VARS {
            let var = |n: &str| (n == k).then(|| format!("{k}-id"));
            assert_eq!(own_sessions(var).next(), Some(format!("{k}-id")), "{k}");
        }
    }

    #[test]
    fn the_callers_own_session_takes_the_first_set_in_order() {
        let all = [
            ("OPENCODE_SESSION_ID", "opencode"),
            ("CCM_SESSION_ID", "worker"),
            ("CLAUDE_CODE_SESSION_ID", "claude"),
            ("ANTIGRAVITY_CONVERSATION_ID", "agy"),
            ("CODEX_THREAD_ID", "codex"),
        ];
        for (at, (_, first)) in all.iter().enumerate() {
            let set = |key: &str| {
                let var = all[at..].iter().find(|(name, _)| *name == key);
                var.map(|(_, id)| (*id).to_owned())
            };
            assert_eq!(own_sessions(set).next().as_deref(), Some(*first));
        }
    }

    #[test]
    fn a_blank_variable_is_skipped_for_the_next() {
        let blanks = env(&[
            ("OPENCODE_SESSION_ID", " "),
            ("CCM_SESSION_ID", ""),
            ("CLAUDE_CODE_SESSION_ID", "  "),
            ("ANTIGRAVITY_CONVERSATION_ID", "\t\n"),
            ("CODEX_THREAD_ID", " codex "),
        ]);
        assert_eq!(own_sessions(blanks).next().as_deref(), Some("codex"));
        assert_eq!(own_sessions(|_| Some(" ".to_owned())).next(), None);
        assert_eq!(own_sessions(|_| None).next(), None);
    }

    const PARENTS: [&str; 3] = [
        "aaaaaaaa-1111-0000-0000-000000000000",
        "aaaaaaaa-2222-0000-0000-000000000000",
        "bbbbbbbb-3333-0000-0000-000000000000",
    ];

    /// Sessions stored under `dir`, one more only in the journal, and one there that was renamed.
    fn sessions(dir: &Path) -> OrchConfig {
        let cfg = OrchConfig::in_dir(dir);
        let project = cfg.claude_root.join("projects/-work");
        std::fs::create_dir_all(&project).unwrap();
        for id in PARENTS {
            std::fs::write(project.join(format!("{id}.jsonl")), "").unwrap();
        }
        std::fs::create_dir(&cfg.state_dir).unwrap();
        let journal = Journal::new(&cfg.state_dir);
        for id in ["cccccccc-worker", "dddddddd-minted"] {
            let known = Entry::Known {
                provider: Provider::Codex,
                cwd: "/w".into(),
            };
            journal.append(id, 0, known).unwrap();
        }
        journal
            .rekey("dddddddd-minted", "eeeeeeee-native", 1)
            .unwrap();
        cfg
    }

    #[test]
    fn an_explicit_parent_is_a_full_id_whatever_named_it_and_wins_over_every_variable() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = sessions(dir.path());
        let all = env(&[("CCM_SESSION_ID", "worker"), ("CODEX_THREAD_ID", "codex")]);
        let file = cfg
            .claude_root
            .join(format!("projects/-work/{}.jsonl", PARENTS[2]));
        for (typed, id) in [
            (PARENTS[0], PARENTS[0]),
            ("aaaaaaaa-1", PARENTS[0]),
            ("BBBB", PARENTS[2]),
            (" bbbbbbbb ", PARENTS[2]),
            (file.to_str().unwrap(), PARENTS[2]),
            ("cccc", "cccccccc-worker"),
            ("dddddddd-minted", "eeeeeeee-native"),
            ("dddd", "eeeeeeee-native"),
            ("eeee", "eeeeeeee-native"),
            ("codex", "codex"),
        ] {
            let parent = spawn_parent(Some(typed), &cfg, &all).unwrap();
            assert_eq!(parent.as_deref(), Some(id), "{typed}");
        }
        assert_eq!(
            spawn_parent(None, &cfg, &all).unwrap().as_deref(),
            Some("worker"),
            "the caller's own session needs no file"
        );
        let renamed = env(&[
            ("CCM_SESSION_ID", "dddddddd-minted"),
            ("CODEX_THREAD_ID", "eeeeeeee-native"),
        ]);
        for typed in ["dddd", "dddddddd-minted", "eeee"] {
            let parent = spawn_parent(Some(typed), &cfg, &renamed).unwrap();
            assert_eq!(parent.as_deref(), Some("eeeeeeee-native"), "{typed}");
        }
    }

    #[test]
    fn a_parent_that_names_no_single_session_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = sessions(dir.path());
        for (typed, why) in [
            ("aaaaaaaa", "matches 2 sessions"),
            ("ffffffff", "session 'ffffffff' not found"),
            ("1234567é", "session '1234567é' not found"),
            ("bbb", "too short"),
            ("", "too short"),
        ] {
            let error = spawn_parent(Some(typed), &cfg, |_| None)
                .unwrap_err()
                .to_string();
            assert!(
                error.starts_with("--parent: ") && error.contains(why),
                "{typed}: {error}"
            );
        }
    }

    #[test]
    fn a_parent_named_by_its_file_is_the_session_that_file_holds_listed_or_not() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = sessions(dir.path());
        let archived = cfg.codex_root.join("archived_sessions");
        std::fs::create_dir_all(&archived).unwrap();
        let thread = |id: &str, first_line: &str| {
            let path = archived.join(format!("rollout-2026-12-06T21-13-00-{id}.jsonl"));
            std::fs::write(&path, first_line).unwrap();
            path
        };
        let plain = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, "").unwrap();
            path
        };
        let own = "01a24c05-d534-7320-9a90-502c272b95e4";
        let moved = "99999999-3333-0000-0000-000000000000";
        for (file, id) in [
            (thread(own, ""), own),
            (plain(&format!("{moved}.jsonl")), moved),
        ] {
            let parent = spawn_parent(file.to_str(), &cfg, |_| None).unwrap();
            assert_eq!(parent.as_deref(), Some(id), "{}", file.display());
        }

        let agent = r#"{"type":"session_meta","payload":{"id":"x","thread_source":"subagent","parent_thread_id":"y"}}"#;
        for file in [
            plain("bbbbbbbb.jsonl"),
            plain("bbbbbbbb-3333.txt"),
            plain("notes.txt"),
            thread("01a24d63-6aaa-70e1-bf18-58f3b284b54e", agent),
        ] {
            let error = spawn_parent(file.to_str(), &cfg, |_| None).unwrap_err();
            let want = format!("--parent: '{}' is not a session's own file", file.display());
            assert!(error.to_string().starts_with(&want), "{error}");
        }
        let gone = dir.path().join("bbbbbbbb-gone.jsonl");
        let error = spawn_parent(gone.to_str(), &cfg, |_| None).unwrap_err();
        assert!(error.to_string().contains("not an existing path"), "{error}");
    }

    #[test]
    fn session_ids_parse_comments_whitespace_and_deduplicate_in_order() {
        let raw = "# header\n\nid1 # builder-1\nid2\tid3\r\nid1  id4 # dupe id1\n   # trailing\n";
        let got = session_ids_with_stdin(&["-".into()], None, || Ok(raw.into())).unwrap();
        assert_eq!(got, vec!["id1", "id2", "id3", "id4"]);

        let err =
            session_ids_with_stdin(&["-".into()], None, || Ok("  \n# only comments\n".into()))
                .unwrap_err()
                .to_string();
        assert!(err.contains("no session ids given"), "{err}");

        let dup = session_ids_with_stdin(&["-".into(), "-".into()], None, || Ok("id1\n".into()))
            .unwrap_err()
            .to_string();
        assert!(dup.contains("at most once"), "{dup}");
    }

    #[test]
    fn session_ids_reads_file_and_guards_unsplit_whitespace_args() {
        let dir = tempfile::tempdir().unwrap();
        let ids_file = dir.path().join("active.ids");
        std::fs::write(&ids_file, "a # one\nb c\na\n").unwrap();
        let got = session_ids_with_stdin(&[], Some(&ids_file), || unreachable!()).unwrap();
        assert_eq!(got, vec!["a", "b", "c"]);

        let err = session_ids_with_stdin(&["id1 id2".into()], None, || unreachable!())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("zsh does not word-split") && err.contains("--file"),
            "{err}"
        );

        let spaced = dir.path().join("my session.jsonl");
        std::fs::write(&spaced, "{}\n").unwrap();
        let path_str = spaced.display().to_string();
        let got = session_ids_with_stdin(std::slice::from_ref(&path_str), None, || unreachable!())
            .unwrap();
        assert_eq!(got, vec![path_str]);
    }

    #[test]
    fn linked_worktree_distinguishes_main_submodules_bare_and_linked_worktrees() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();

        let plain = root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(linked_worktree(&plain), None);
        assert!(check_spawn_cwd(&plain, &root, false, false).is_ok());

        let repo = root.join("repo");
        let sub = repo.join("crates/cli");
        std::fs::create_dir_all(repo.join(".git/worktrees/feat")).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(linked_worktree(&repo), None);
        assert_eq!(linked_worktree(&sub), None);

        // Linked worktree (relative gitdir + commondir pointing at repo/.git).
        let wt = repo.join("worktrees/feat");
        let wt_sub = wt.join("crates");
        std::fs::create_dir_all(&wt_sub).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: ../../.git/worktrees/feat\n").unwrap();
        std::fs::write(repo.join(".git/worktrees/feat/commondir"), "../..\n").unwrap();
        assert_eq!(linked_worktree(&wt), Some(Some(repo.clone())));
        assert_eq!(linked_worktree(&wt_sub), Some(Some(repo.clone())));

        let err = check_spawn_cwd(&wt_sub, &root, false, false)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(&wt_sub.display().to_string())
                && err.contains(&format!("--cwd {}", repo.display()))
                && err.contains("--allow-worktree"),
            "{err}"
        );
        assert!(check_spawn_cwd(&wt_sub, &root, true, false).is_ok());

        // Submodule (.git file without commondir) must not be refused.
        let submod = repo.join("vendor/sub");
        std::fs::create_dir_all(&submod).unwrap();
        std::fs::create_dir_all(repo.join(".git/modules/vendor/sub")).unwrap();
        std::fs::write(
            submod.join(".git"),
            "gitdir: ../../.git/modules/vendor/sub\n",
        )
        .unwrap();
        assert_eq!(linked_worktree(&submod), None);
        assert!(check_spawn_cwd(&submod, &root, false, false).is_ok());

        // Bare repo linked worktree has no non-bare main checkout root.
        let bare = root.join("proj.git");
        let bare_wt = root.join("bare-wt");
        std::fs::create_dir_all(bare.join("worktrees/w1")).unwrap();
        std::fs::create_dir_all(&bare_wt).unwrap();
        std::fs::write(
            bare_wt.join(".git"),
            format!("gitdir: {}\n", bare.join("worktrees/w1").display()),
        )
        .unwrap();
        std::fs::write(bare.join("worktrees/w1/commondir"), "../..\n").unwrap();
        assert_eq!(linked_worktree(&bare_wt), Some(None));
        let err = check_spawn_cwd(&bare_wt, &root, false, false)
            .unwrap_err()
            .to_string();
        assert!(err.contains("--allow-worktree"), "{err}");
        assert!(check_spawn_cwd(&bare_wt, &root, true, false).is_ok());
    }
}
