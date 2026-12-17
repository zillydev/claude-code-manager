//! Batch ergonomics: `wait`/`close` reading IDs from `-` or `--file`, zsh whitespace guard, and `spawn` refusing a
//! linked git worktree unless `--allow-worktree` is passed.

use std::process::{Command, Stdio};

use claude_code_manager_orch::protocol::{Response, Wake};

use crate::{stderr, stdout, Env};

fn git(dir: &std::path::Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {} failed: {}",
        dir.display(),
        stderr(&out)
    );
}

fn spawn_one(env: &Env, prompt: &str) -> String {
    let out = env.run(&["session", "spawn", "--provider", "claude", prompt]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    stdout(&out).trim().to_owned()
}

#[test]
fn wait_and_close_read_ids_from_file_and_stdin_with_comments_and_dedup() {
    let env = Env::sandboxed();
    let a = spawn_one(&env, "one");
    let b = spawn_one(&env, "two");

    let ids_file = env.path("active.ids");
    std::fs::write(
        &ids_file,
        format!("# wave 1\n\n{a} # worker A\n{b}\t{a} # duplicate A\n"),
    )
    .unwrap();
    let file_arg = ids_file.display().to_string();

    let (code, waited) = env.json(&["session", "wait", "--all", "--file", &file_arg]);
    let Response::Waited(report) = waited else {
        panic!("expected waited: {waited:?}");
    };
    let ids: Vec<&str> = report.sessions.iter().map(|s| s.session.as_str()).collect();
    assert_eq!((code, ids), (0, vec![a.as_str(), b.as_str()]));
    assert!(report.sessions.iter().all(|s| s.wake == Wake::Done));

    // Stdin (`-`) on `wait` accepts space- and newline-separated IDs.
    let via_stdin = env.run_with_stdin(
        &["session", "wait", "-", "--json"],
        &format!("{b} {a} # order preserved\n"),
    );
    assert_eq!(via_stdin.status.code(), Some(0), "{}", stderr(&via_stdin));
    let Response::Waited(report) = serde_json::from_slice(&via_stdin.stdout).unwrap() else {
        panic!("expected waited: {}", stdout(&via_stdin));
    };
    let ids: Vec<&str> = report.sessions.iter().map(|s| s.session.as_str()).collect();
    assert_eq!(ids, vec![b.as_str(), a.as_str()]);

    // `close --file` closes every listed session, and `close -` handles already-cold sessions cleanly.
    let (code, closed) = env.json(&["session", "close", "--file", &file_arg]);
    assert_eq!(
        (code, closed),
        (
            0,
            Response::Closed {
                sessions: vec![a.clone(), b.clone()]
            }
        )
    );
    let closed_stdin = env.run_with_stdin(&["session", "close", "-", "--json"], &format!("{a}\n"));
    assert_eq!(
        closed_stdin.status.code(),
        Some(0),
        "{}",
        stderr(&closed_stdin)
    );
    let parsed: Response = serde_json::from_slice(&closed_stdin.stdout).unwrap();
    assert_eq!(parsed, Response::Closed { sessions: vec![a] });
}

#[test]
fn wait_and_close_reject_empty_missing_conflicting_and_unsplit_ids_before_daemon() {
    let env = Env::sandboxed();
    let empty_file = env.path("empty.ids");
    std::fs::write(&empty_file, "  \n# just a comment\n").unwrap();
    let empty_arg = empty_file.display().to_string();
    let missing_arg = env.path("no-such.ids").display().to_string();

    // Usage conflicts and missing required inputs exit 64.
    for args in [
        &["session", "wait"][..],
        &["session", "wait", "--file", &empty_arg, "id1"],
        &["session", "close"],
        &["session", "close", "--all", "--file", &empty_arg],
        &["session", "close", "--file", &empty_arg, "id1"],
    ] {
        let out = env.run(args);
        assert_eq!(out.status.code(), Some(64), "{args:?}: {}", stderr(&out));
    }

    // Empty/comments-only file, empty stdin, missing file, and unsplit zsh `$IDS` exit 1 with JSON error.
    for (args, needle) in [
        (
            &["session", "wait", "--file", &empty_arg][..],
            "no session ids given",
        ),
        (
            &["session", "close", "--file", &empty_arg],
            "no session ids given",
        ),
        (
            &["session", "wait", "--file", &missing_arg],
            "reading session ids from",
        ),
        (&["session", "wait", "id1 id2"], "zsh does not word-split"),
        (&["session", "close", "id1\nid2"], "zsh does not word-split"),
    ] {
        let human = env.run(args);
        assert_eq!(human.status.code(), Some(1), "{args:?}: {}", stderr(&human));
        assert!(
            stderr(&human).contains(needle),
            "{args:?}: {}",
            stderr(&human)
        );
        assert!(stdout(&human).is_empty(), "{args:?}");

        let (code, err) = env.json(args);
        assert!(
            code == 1
                && matches!(&err, Response::Error { message, code: 1 } if message.contains(needle)),
            "{args:?}: {err:?}"
        );
    }

    let empty_stdin = env.run_with_stdin(&["session", "wait", "-", "--json"], "# only comments\n");
    assert_eq!(empty_stdin.status.code(), Some(1));
    let err: Response = serde_json::from_slice(&empty_stdin.stdout).unwrap();
    assert!(
        matches!(&err, Response::Error { message, code: 1 } if message.contains("no session ids given")),
        "{err:?}"
    );
    assert!(
        !env.path("run/daemon.sock").exists(),
        "client-side refusals never start a daemon"
    );
}

#[test]
fn spawn_refuses_linked_git_worktrees_until_allow_worktree_is_passed() {
    let env = Env::sandboxed();
    let repo = env.path("repo");
    let repo_sub = repo.join("crates/app");
    std::fs::create_dir_all(&repo_sub).unwrap();
    git(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "hi\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-m", "init"]);

    let wt = repo.join("worktrees/feat-x");
    git(
        &repo,
        &["worktree", "add", "-b", "feat-x", wt.to_str().unwrap()],
    );
    let wt_sub = wt.join("crates/app");
    std::fs::create_dir_all(&wt_sub).unwrap();

    let repo_canon = repo.canonicalize().unwrap().display().to_string();
    let wt_canon = wt.canonicalize().unwrap().display().to_string();
    let wt_sub_canon = wt_sub.canonicalize().unwrap().display().to_string();

    // Linked worktree (explicit --cwd at root and subdir, plus inherited cwd) is refused before starting daemon.
    for (dir_label, args, run_dir) in [
        (
            "wt root --cwd",
            vec![
                "session",
                "spawn",
                "--provider",
                "claude",
                "--cwd",
                &wt_canon,
                "hi",
            ],
            env.path("work"),
        ),
        (
            "wt subdir --cwd",
            vec![
                "session",
                "spawn",
                "--provider",
                "claude",
                "--cwd",
                &wt_sub_canon,
                "hi",
            ],
            env.path("work"),
        ),
        (
            "wt inherited cwd",
            vec!["session", "spawn", "--provider", "claude", "hi"],
            wt_sub.clone(),
        ),
    ] {
        let out = env
            .ccm(&args)
            .current_dir(&run_dir)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let err = stderr(&out);
        assert_eq!(out.status.code(), Some(1), "{dir_label}: {err}");
        assert!(stdout(&out).is_empty(), "{dir_label}");
        assert!(
            err.contains("linked git worktree")
                && err.contains(&format!("--cwd {repo_canon}"))
                && err.contains("--allow-worktree"),
            "{dir_label}: {err}"
        );

        let mut json_args = args.clone();
        json_args.push("--json");
        let jout = env
            .ccm(&json_args)
            .current_dir(&run_dir)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(jout.status.code(), Some(1), "{dir_label}");
        let parsed: Response = serde_json::from_slice(&jout.stdout).unwrap();
        assert!(
            matches!(&parsed, Response::Error { message, code: 1 }
                if message.contains(&format!("--cwd {repo_canon}")) && message.contains("--allow-worktree")),
            "{dir_label}: {parsed:?}"
        );
    }
    assert!(
        !env.path("run/daemon.sock").exists(),
        "worktree refusal runs client-side before starting a daemon"
    );

    // Explicit --allow-worktree lets the spawn succeed (human and --json).
    let allowed = env.run(&[
        "session",
        "spawn",
        "--provider",
        "claude",
        "--cwd",
        &wt_canon,
        "--allow-worktree",
        "hi",
    ]);
    assert_eq!(allowed.status.code(), Some(0), "{}", stderr(&allowed));
    assert_eq!(stdout(&allowed).trim().len(), 36);

    let (code, spawned) = env.json(&[
        "session",
        "spawn",
        "--provider",
        "claude",
        "--cwd",
        &wt_sub_canon,
        "--allow-worktree",
        "hi",
    ]);
    assert!(
        code == 0 && matches!(spawned, Response::Spawned { .. }),
        "{spawned:?}"
    );

    // Main checkout root, subdir, git submodule, and non-git dir all succeed without --allow-worktree.
    let submod = repo.join("vendor/sub");
    std::fs::create_dir_all(&submod).unwrap();
    std::fs::create_dir_all(repo.join(".git/modules/vendor/sub")).unwrap();
    std::fs::write(
        submod.join(".git"),
        "gitdir: ../../.git/modules/vendor/sub\n",
    )
    .unwrap();

    for dir in [&repo, &repo_sub, &submod, &env.path("work")] {
        let dir_str = dir.display().to_string();
        let out = env.run(&[
            "session",
            "spawn",
            "--provider",
            "claude",
            "--cwd",
            &dir_str,
            "hi",
        ]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}: {}",
            dir.display(),
            stderr(&out)
        );
    }

    // Bare repo linked worktree is refused without --allow-worktree and succeeds with it.
    let bare = env.path("proj.git");
    git(
        &env.path("work"),
        &[
            "clone",
            "--bare",
            repo.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    let bare_wt = env.path("bare-wt");
    git(
        &bare,
        &[
            "worktree",
            "add",
            "-b",
            "bare-branch",
            bare_wt.to_str().unwrap(),
        ],
    );
    let bare_wt_str = bare_wt.display().to_string();
    let refused = env.run(&[
        "session",
        "spawn",
        "--provider",
        "claude",
        "--cwd",
        &bare_wt_str,
        "hi",
    ]);
    assert_eq!(refused.status.code(), Some(1), "{}", stderr(&refused));
    assert!(
        stderr(&refused).contains("--allow-worktree"),
        "{}",
        stderr(&refused)
    );
    let ok = env.run(&[
        "session",
        "spawn",
        "--provider",
        "claude",
        "--cwd",
        &bare_wt_str,
        "--allow-worktree",
        "hi",
    ]);
    assert_eq!(ok.status.code(), Some(0), "{}", stderr(&ok));
}
