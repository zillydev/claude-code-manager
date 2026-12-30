use super::*;

#[test]
fn files_in_generated_guidance_never_fail_a_command_that_did_its_work() {
    let s = Sandbox::repos();
    s.pending_skill();
    s.ok(&["space", "sync"]);
    let skills = s.cwd.join(".agents/skills");
    fs::create_dir(skills.join("__pycache__")).unwrap();
    fs::write(skills.join("__pycache__/tool.pyc"), "bytecode").unwrap();
    fs::write(skills.join(".DS_Store"), "finder").unwrap();
    // A file of the user's own stays while the generated ones around it are kept current.
    let own = skills.join("own.md");
    fs::write(&own, "mine").unwrap();
    assert_eq!(s.ok(&["repo", "add", "app"])["warnings"], json!([]));
    let harness = s.registry()["spaces"]["dev"]["harness"].clone();
    let harness = s.root.join("dev/repos").join(harness.as_str().unwrap());
    fs::write(harness.join("rules.md"), "fresh").unwrap();
    s.ok(&["space", "sync"]);
    let rules = fs::read_to_string(s.root.join("dev/AGENTS.md")).unwrap();
    assert!(rules.contains("fresh"), "{rules}");
    assert_eq!(fs::read_to_string(&own).unwrap(), "mine");

    let edited = skills.join("example/SKILL.md");
    fs::write(&edited, "edited").unwrap();
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    for (args, warns) in [
        (&["repo", "add", "app", "--as", "topic"][..], false),
        (&["repo", "rm", "topic"], false),
        (&["repo", "read", "app"], false),
        (&["repo", "ls"], false),
        (&["repo", "archive", "app"], false),
        (&["repo", "unarchive", "app"], false),
        (&["workspace", "archive"], false),
        (&["workspace", "unarchive", id], true),
    ] {
        let done = s.ok(args);
        let told = done["warnings"].to_string();
        assert_eq!(told.contains("ccm space sync"), warns, "{args:?}: {done}");
    }
    assert_eq!(fs::read_to_string(edited).unwrap(), "edited");
}

#[test]
fn listing_reading_and_archiving_repos_do_not_generate_rules() {
    let s = Sandbox::repos();
    let work = s.open("app");
    fs::write(work.join("AGENTS.md"), "repo rules").unwrap();
    for args in [
        &["repo", "read", "app"][..],
        &["repo", "archive", "app"],
        &["repo", "unarchive", "app"],
        &["repo", "ls"],
        &["space", "sync"],
    ] {
        s.ok(args);
        assert!(!s.cwd.join(".agents/rules").exists(), "{args:?}");
    }
}

/// A repo whose `file` git writes through a filter, which `$HOME/<name>` makes misbehave once with `script`.
fn filtered(name: &str, script: &str) -> Sandbox {
    let s = Sandbox::repos();
    let config = s.root.join(".gitconfig");
    let smudge = format!(
        "[filter \"odd\"]\nrequired=true\nclean=cat\nsmudge=\"if rm $HOME/{name} 2>/dev/null; then {script}; exit 1; fi; cat\"\n"
    );
    let text = fs::read_to_string(&config).unwrap();
    fs::write(config, text + &smudge).unwrap();
    let source = s.source("alice", "app");
    s.commit(&source, ".gitattributes", "file filter=odd\n");
    let remote = s.root.join("alice/app.git");
    s.git(&source, &["push", remote.to_str().unwrap(), "main"]);
    // The first clone writes `file` too, and only a workspace's checkout is meant to misbehave.
    s.open("first");
    fs::write(s.root.join(name), "").unwrap();
    s
}

#[test]
fn a_git_that_outlives_ccm_never_harms_the_retry() {
    let s = filtered("slow", "touch $HOME/started; sleep 2; touch $HOME/ended");
    let args = ["repo", "add", "app", "--as", "topic"];
    let mut first = s.cli().args(args).spawn().unwrap();
    let wait = |name: &str| {
        while !s.root.join(name).exists() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    wait("started");
    first.kill().unwrap();
    first.wait().unwrap();
    s.ok(&args);
    wait("ended");
    // The orphan now fails and cleans up what it takes for its own.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let work = s.cwd.join("worktrees/topic");
    assert_eq!(s.git(&work, &["status", "--porcelain"]), "");
    s.ok(&["repo", "rm", "topic"]);
}

#[test]
fn a_checkout_git_could_not_finish_blocks_no_retry() {
    let s = filtered("broken", "true");
    let args = ["repo", "add", "app", "--as", "topic"];
    assert!(s.error(&args).contains("opening"));
    let main = s.main("app");
    assert_eq!(s.git(&main, &["branch", "--list", "*-topic"]), "");
    s.ok(&args);
    assert!(!main.with_added_extension("opening").exists());
}

#[test]
fn a_file_added_to_the_guidance_outlives_what_the_harness_drops() {
    let s = Sandbox::repos();
    let harness = s.registry()["spaces"]["dev"]["harness"].clone();
    let harness = s.root.join("dev/repos").join(harness.as_str().unwrap());
    let skill = |name: &str| harness.join("skills").join(name);
    for name in ["kept", "dropped"] {
        fs::create_dir_all(skill(name)).unwrap();
        fs::write(skill(name).join("SKILL.md"), name).unwrap();
    }
    s.ok(&["space", "sync"]);
    let skills = s.cwd.join(".agents/skills");
    let own = skills.join("dropped/own.md");
    fs::write(&own, "mine").unwrap();
    fs::remove_dir_all(skill("dropped")).unwrap();
    s.ok(&["space", "sync"]);
    assert!(!skills.join("dropped/SKILL.md").exists());
    assert!(skills.join("kept/SKILL.md").is_file());
    assert_eq!(fs::read_to_string(&own).unwrap(), "mine");
    s.ok(&["space", "sync"]);

    // Killed between publishing and recording, with the user's file there and the harness changed again.
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    let state = s.root.join(format!("config/delivery/{id}.json"));
    let before = fs::read(&state).unwrap();
    fs::write(skill("kept").join("SKILL.md"), "second").unwrap();
    s.ok(&["space", "sync"]);
    fs::rename(&state, state.with_added_extension("pending")).unwrap();
    fs::write(&state, before).unwrap();
    fs::write(skill("kept").join("SKILL.md"), "third").unwrap();
    s.ok(&["space", "sync"]);
    let rules = fs::read_to_string(skills.join("kept/SKILL.md")).unwrap();
    assert!(rules.contains("third"), "{rules}");
    assert_eq!(fs::read_to_string(&own).unwrap(), "mine");
    fs::remove_dir_all(harness.join("skills")).unwrap();
    s.ok(&["space", "sync"]);
    assert!(!skills.join("kept/SKILL.md").exists());
    assert_eq!(fs::read_to_string(&own).unwrap(), "mine");
}

#[test]
fn a_checkout_killed_half_way_is_made_again_on_retry() {
    for case in ["add", "read", "unarchive", "unarchive-remote", "record"] {
        let s = Sandbox::repos();
        let id = s.cwd.file_name().unwrap().to_str().unwrap();
        s.ok(&["repo", "read", "app"]);
        let main = s.main("app");
        let args = match case {
            "add" | "record" => vec!["repo", "add", "app", "--as", "topic"],
            "read" => {
                let source = s.source("alice", "app");
                s.commit(&source, "file", "new");
                let remote = s.root.join("alice/app.git");
                s.git(&source, &["push", remote.to_str().unwrap(), "main"]);
                vec!["repo", "read", "app"]
            }
            _ => {
                let work = s.open("topic");
                s.git(&work, &["branch", "-m", "mine"]);
                s.commit(&work, "own", "work");
                if case == "unarchive-remote" {
                    s.git(&work, &["push", "origin", "mine"]);
                }
                s.ok(&["workspace", "archive"]);
                if case == "unarchive-remote" {
                    s.git(&main, &["branch", "-D", "mine"]);
                }
                vec!["workspace", "unarchive", id]
            }
        };
        s.interrupt_with(
            &args,
            "worktree add",
            // Git names the branch first, so a checkout cut short has it with some files and no index.
            r#"for stage in "$HOME"/dev/repos/*.opening/*/; do
    rm "$stage/file" "$(/usr/bin/git -C "$stage" rev-parse --absolute-git-dir)/index"
    if [ -n "$CCM_TEST_NO_FOLDER" ]; then rm -rf "$stage" && mkdir "$stage"; fi
done"#,
            case == "record",
        );
        s.ok(&args);
        let path = match case {
            "read" => PathBuf::from(s.run(&args, 0)),
            _ => s.cwd.join("worktrees/topic"),
        };
        assert!(path.join("file").is_file(), "{case}");
        assert_eq!(s.git(&path, &["status", "--porcelain"]), "", "{case}");
        assert!(!main.with_added_extension("opening").exists(), "{case}");
        let left = s.git(&main, &["worktree", "list", "--porcelain"]);
        assert!(
            !left.contains("prunable") && !left.contains("opening"),
            "{case}: {left}"
        );
        if case != "read" {
            s.ok(&["repo", "rm", "topic"]);
        }
        s.ok(&["workspace", "archive"]);
    }
}

#[test]
fn an_unfinished_clone_is_replaced_on_retry() {
    let s = Sandbox::repos();
    s.interrupt(&["repo", "add", "app"], "clone --quiet");
    let clones = || {
        fs::read_dir(s.root.join("dev/repos"))
            .unwrap()
            .filter(|e| {
                let name = e.as_ref().unwrap().file_name();
                name.to_string_lossy().contains(".clone")
            })
            .count()
    };
    assert_eq!(clones(), 1);
    assert!(s.open("topic").join("file").is_file());
    assert_eq!(clones(), 0);
}

const LAND: [&str; 5] = ["repo", "land", "topic", "-m", "ship"];

#[test]
fn work_added_after_an_accepted_push_is_kept_and_the_landing_finishes() {
    for commit in [true, false] {
        let s = Sandbox::repos();
        let work = s.open("topic");
        let main = s.main("app");
        s.commit(&work, "file", "landed");
        s.interrupt(&LAND, "push origin");
        let accepted = s.head(&s.root.join("alice/app.git"));
        if commit {
            s.commit(&work, "later", "new work");
        } else {
            fs::write(work.join("later"), "new work").unwrap();
        }
        let tip = s.head(&work);
        let landed = s.ok(&LAND);
        assert_eq!(landed["sha"], accepted);
        let warnings = landed["warnings"].to_string();
        assert!(
            warnings.contains(work.to_str().unwrap()) && warnings.contains("rebase --onto"),
            "{warnings}"
        );
        assert_eq!(s.head(&main), accepted);
        assert_eq!(s.head(&work), tip);
        assert_eq!(fs::read_to_string(work.join("later")).unwrap(), "new work");
        let w = s.ok(&["workspace", "get"]);
        assert_eq!(w["repos"][0]["dir"], "topic", "still open");
        assert_eq!(w["landed_repos"], json!([w["repos"][0]["repo"]]));
        s.ok(&["repo", "add", "app", "--as", "other"]);
        // The command the warning prints leaves only the new work to land.
        if !commit {
            s.git(&work, &["add", "later"]);
            s.git(&work, &["commit", "-qm", "later"]);
        }
        let text = landed["warnings"][0].as_str().unwrap();
        let command = text.split_once("run ").unwrap().1;
        let out = s.command("/bin/sh").args(["-c", command]).output().unwrap();
        assert!(out.status.success(), "{command}: {out:?}");
        s.ok(&LAND);
        assert!(!work.exists());
        let after = s.ok(&["workspace", "get"]);
        assert_eq!(after["repos"].as_array().unwrap().len(), 1, "{after}");
        assert_eq!(after["repos"][0]["dir"], "other");
        assert_eq!(after["landed_repos"], w["landed_repos"]);
        assert_eq!(
            s.git(&main, &["diff", "--name-only", "HEAD~1", "HEAD"]),
            "later"
        );
    }
}

/// The folders the workspace lists worktrees at, by name.
fn listed(s: &Sandbox) -> Vec<String> {
    let w = s.ok(&["workspace", "get"]);
    let repos = w["repos"].as_array().unwrap().iter();
    let mut dirs: Vec<String> = repos
        .map(|r| r["dir"].as_str().unwrap().to_owned())
        .collect();
    dirs.sort_unstable();
    dirs
}

/// Runs the command `warning` ends with, where it says to.
fn follow(s: &Sandbox, warning: &str) {
    let (place, command) = warning.split_once(" run ccm ").unwrap();
    assert!(
        place.ends_with(&format!("then in '{}'", s.cwd.display())),
        "{warning}"
    );
    super::removals::shell(s, &format!("ccm {command}"));
}

#[test]
fn unarchive_reopens_every_branch_it_can_and_names_the_ones_it_cannot() {
    let mut s = Sandbox::repos();
    let main;
    let first = s.cwd.clone();
    {
        let (a, b, c) = (s.open("a"), s.open("b"), s.open("c"));
        main = s.main("app");
        for (path, name) in [(&a, "topic-a"), (&b, "topic-b"), (&c, "topic-c")] {
            s.git(path, &["branch", "-m", name]);
            s.commit(path, "own", name);
        }
    }
    let id = first.file_name().unwrap().to_str().unwrap().to_owned();
    s.ok(&["workspace", "archive"]);
    s.new_work();
    let holder = s.cwd.join("worktrees/holder");
    fs::create_dir_all(holder.parent().unwrap()).unwrap();
    s.git(
        &main,
        &["worktree", "add", holder.to_str().unwrap(), "topic-a"],
    );
    let taken = first.join("worktrees/b");
    fs::create_dir_all(&taken).unwrap();
    fs::write(taken.join("stray"), "mine").unwrap();
    let restored = s.ok(&["workspace", "unarchive", &id]);
    let warnings = restored["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2, "{restored}");
    assert!(warnings[0]
        .as_str()
        .unwrap()
        .contains(holder.to_str().unwrap()));
    assert!(warnings[1]
        .as_str()
        .unwrap()
        .contains(taken.to_str().unwrap()));
    assert_eq!(fs::read_to_string(taken.join("stray")).unwrap(), "mine");
    assert_eq!(
        s.git(&first.join("worktrees/c"), &["branch", "--show-current"]),
        "topic-c"
    );
    // The commands the warnings name bring the branches back once nothing is in the way.
    s.git(&main, &["worktree", "remove", holder.to_str().unwrap()]);
    fs::remove_dir_all(&taken).unwrap();
    s.cwd = first;
    assert_eq!(
        listed(&s),
        ["c"],
        "a branch that was not reopened is not listed"
    );
    let plan = s.cwd.with_added_extension("restore.json");
    assert!(!plan.exists());
    for warning in warnings {
        follow(&s, warning.as_str().unwrap());
    }
    assert_eq!(listed(&s), ["a", "b", "c"]);
    assert!(!plan.exists());
    s.ok(&["repo", "add", "app", "--as", "later"]);
    s.ok(&["workspace", "archive"]);
}

#[test]
fn unarchive_names_what_holds_a_branch() {
    for holder in ["main", "missing", "rebase", "gone"] {
        let s = Sandbox::repos();
        let work = s.open("a");
        let main = s.main("app");
        let id = s.cwd.file_name().unwrap().to_str().unwrap();
        if holder != "gone" {
            s.git(&work, &["branch", "-m", "topic-a"]);
            s.commit(&work, "file", "topic");
        }
        s.ok(&["workspace", "archive"]);
        let other = s.root.join("other");
        let add = |rev: &str| {
            s.git(&main, &["worktree", "add", other.to_str().unwrap(), rev]);
        };
        let hint = match holder {
            "main" => {
                s.git(&main, &["switch", "topic-a"]);
                "main copy has it checked out"
            }
            "missing" => {
                add("topic-a");
                fs::remove_dir_all(&other).unwrap();
                "worktree prune"
            }
            "rebase" => {
                add("topic-a");
                let sequence = "sequence.editor=printf 'break\\n' >";
                s.git(&other, &["-c", sequence, "rebase", "-i", "HEAD~1"]);
                "rebase or bisect"
            }
            _ => {
                fs::create_dir_all(&work).unwrap();
                "away, then run ccm repo add app --as a"
            }
        };
        let restored = s.ok(&["workspace", "unarchive", id]);
        let warning = restored["warnings"][0].as_str().unwrap();
        assert!(warning.contains(hint), "{holder}: {warning}");
        s.ok(&["repo", "add", "app", "--as", "b"]);
        // Following the warning opens the branch.
        match holder {
            "main" => drop(s.git(&main, &["switch", "main"])),
            "missing" => drop(s.git(&main, &["worktree", "prune"])),
            "rebase" => {
                s.git(&other, &["rebase", "--continue"]);
                s.git(&main, &["worktree", "remove", other.to_str().unwrap()]);
            }
            _ => fs::remove_dir(&work).unwrap(),
        }
        if holder == "gone" {
            s.ok(&["repo", "add", "app", "--as", "a"]);
        } else {
            follow(&s, warning);
        }
        assert_eq!(listed(&s), ["a", "b"], "{holder}");
        assert!(work.join("file").is_file(), "{holder}");
    }
}

#[test]
fn archive_ignores_finder_metadata_and_still_refuses_other_files() {
    let s = Sandbox::repos();
    let work = s.open("topic");
    s.ok(&["repo", "read", "app"]);
    for name in ["worktrees", "read"] {
        fs::write(s.cwd.join(name).join(".DS_Store"), "finder").unwrap();
    }
    let note = s.cwd.join("worktrees/notes.txt");
    fs::write(&note, "mine").unwrap();
    assert!(s
        .error(&["workspace", "archive", "--force"])
        .contains("notes.txt"));
    fs::remove_file(note).unwrap();
    s.ok(&["workspace", "archive"]);
    assert!(!work.exists() && !s.cwd.join("read").exists());
}

#[test]
fn edits_hidden_from_status_block_removal() {
    for (flag, undo) in [
        ("--skip-worktree", "--no-skip-worktree"),
        ("--assume-unchanged", "--no-assume-unchanged"),
    ] {
        let s = Sandbox::repos();
        let work = s.open("topic");
        s.git(&work, &["update-index", flag, "file"]);
        fs::write(work.join("file"), "local only").unwrap();
        for args in [
            &["workspace", "archive", "--force"][..],
            &["repo", "rm", "topic"],
            &LAND,
        ] {
            let error = s.error(args);
            assert!(
                error.contains("file") && error.contains(undo),
                "{args:?}: {error}"
            );
            assert_eq!(fs::read_to_string(work.join("file")).unwrap(), "local only");
        }
        // Flagged files that are unchanged, a link among them, or absent hold nothing to lose.
        fs::write(work.join("file"), "base\n").unwrap();
        std::os::unix::fs::symlink("file", work.join("link")).unwrap();
        s.commit(&work, "sparse", "x");
        s.git(&work, &["add", "link"]);
        s.git(&work, &["commit", "-qm", "link"]);
        s.git(&work, &["update-index", flag, "link", "sparse"]);
        fs::remove_file(work.join("sparse")).unwrap();
        s.ok(&["workspace", "archive"]);
        assert!(!work.exists());
    }
}
