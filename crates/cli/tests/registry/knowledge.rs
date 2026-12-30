use super::*;
use std::process::Stdio;

const SCHEMA:&str="env=['cloud','local']\n[[domain]]\nname='tools'\ntitle='Tools'\n[[domain]]\nname='guides'\ntitle='Guides'";
const NOTE:&str="---\nsummary: Inspect a sample\nverified: 2020-01-10\nkeywords: [searchword, \"red, blue\"]\nenv: local\n---\n# Sample heading\nA unique phrase.\n";
const LAND: [&str; 4] = ["kb", "land", "-m", "verified notes"];

impl Sandbox {
    fn knowledge() -> Self {
        let mut s = Self::new();
        fs::write(
            s.root.join(".gitconfig"),
            "[user]\nname=test\nemail=test@example.org\n",
        )
        .unwrap();
        let long=format!("---\nsummary: Another note\nverified: 2021-02-02\n---\n# Two\n[link](../tools/sample.md#sample-heading)\nsearchword\n{}", "line\n".repeat(151));
        let remote = s.remote(
            "manual",
            "group",
            &[
                ("kb.toml", SCHEMA),
                ("tools/sample.md", NOTE),
                ("guides/two.md", &long),
            ],
        );
        s.git(Path::new(&remote), &["branch", "-m", "trunk"]);
        let config = format!("clone='owner/{{name}}'\ngithub_account='account'\nkb='{remote}'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true");
        let harness = s.remote(
            "kit",
            "owner",
            &[
                ("space.toml", &config),
                ("kinds/sample/template/AGENTS.md", "context"),
            ],
        );
        s.add("dev", &harness);
        s.new_work();
        s
    }
    fn kb_main(&self) -> PathBuf {
        self.root
            .join("dev/repos")
            .join(self.registry()["spaces"]["dev"]["kb"].as_str().unwrap())
    }
    fn kb_open(&self) -> PathBuf {
        let path = PathBuf::from(self.run(&["repo", "add", "kb"], 0));
        assert_eq!(path, self.cwd.join("worktrees/kb"));
        path
    }
}

#[test]
fn searches_and_shows_only_git_blobs_with_ranked_phrases_punctuation_and_filters() {
    let s = Sandbox::knowledge();
    let main = s.kb_main();
    fs::write(main.join("tools/sample.md"), "uncommitted").unwrap();
    assert_eq!(s.run(&["kb", "show", "sample"], 0), NOTE.trim_end());
    assert_eq!(
        s.run(&["kb", "show", "tools/sample.md"], 0),
        NOTE.trim_end()
    );
    assert!(s.error(&["kb", "show", "../outside"]).contains("unknown"));
    let hits = |q: &[&str]| s.ok(q)["data"]["hits"].clone();
    let result = hits(&["kb", "search", "searchword"]);
    assert_eq!(result[0]["path"], "tools/sample.md");
    assert_eq!(result.as_array().unwrap().len(), 2);
    assert_eq!(
        hits(&["kb", "search", "searchword", "--limit", "1"])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for args in [
        &["kb", "search", "searchword", "--domain", "guides"][..],
        &["kb", "search", "searchword", "--env", "cloud"],
    ] {
        let result = hits(args);
        assert_eq!(result.as_array().unwrap().len(), 1);
        assert_eq!(result[0]["path"], "guides/two.md");
    }
    assert_eq!(
        hits(&["kb", "search", "(error: \"unique phrase\")!"])[0]["path"],
        "tools/sample.md"
    );
    assert_eq!(hits(&["kb", "search", "\"phrase unique\""]), json!([]));
    assert_eq!(
        s.ok(&["kb", "search", "unique?? missing"])["data"]["partial"],
        true
    );
    assert_eq!(hits(&["kb", "search", "uncommitted"]), json!([]));
    for args in [
        &["kb", "search", "!@#$"][..],
        &["kb", "search", "test", "--domain", "bad"],
        &["kb", "search", "a", "--env", "bad"],
        &["kb", "search", "a", "--limit", "0"],
    ] {
        s.error(args);
    }
    let remote = s.root.join("group/manual.git");
    fs::rename(&remote, s.root.join("offline")).unwrap();
    assert_eq!(s.ok(&["kb", "show", "sample"])["warnings"], json!([]));
    fs::remove_file(main.join(".git/FETCH_HEAD")).unwrap();
    let fallback = s.ok(&["kb", "search", "unique"]);
    assert!(fallback["warnings"].to_string().contains("offline"));
    assert_eq!(fallback["data"]["hits"][0]["path"], "tools/sample.md");
}

#[test]
fn pointer_read_add_audit_and_land_on_a_non_main_branch() {
    let s = Sandbox::knowledge();
    let read = s.ok(&["repo", "read", "kb"]);
    assert_eq!(read["repo"], s.registry()["spaces"]["dev"]["kb"]);
    let copy = s.kb_open();
    assert!(s
        .error(&["repo", "land", "kb", "-m", "x"])
        .contains("ccm kb land"));
    let audit = s.ok(&["kb", "audit"]);
    assert_eq!(audit["data"]["stale"].as_array().unwrap().len(), 2);
    assert_eq!(audit["data"]["oversized"].as_array().unwrap().len(), 1);
    assert_eq!(audit["data"]["unlanded"].as_array().unwrap().len(), 1);
    assert_eq!(
        s.ok(&["kb", "audit", "--days", "50000"])["data"]["stale"],
        json!([])
    );
    fs::write(
        copy.join("tools/sample.md"),
        NOTE.replace("unique", "changed"),
    )
    .unwrap();
    s.pending_skill();
    let guidance = s.guidance();
    let result = s.ok(&LAND);
    assert_eq!(
        s.guidance(),
        guidance,
        "KB land must leave generated guidance alone"
    );
    assert_eq!(result["sha"], s.head(&s.kb_main()));
    assert_eq!(result["sha"], s.head(&s.root.join("group/manual.git")));
    assert!(!copy.exists());
    let w = s.ok(&["workspace", "get"]);
    assert_eq!(
        (&w["repos"], &w["landed_repos"]),
        (&json!([]), &Value::Null)
    );
    assert!(s.run(&["kb", "show", "sample"], 0).contains("changed"));
    assert_eq!(s.ok(&["kb", "audit"])["data"]["unlanded"], json!([]));
    assert!(!s.kb_main().join("index.md").exists());
}

#[test]
fn failed_check_and_rejected_push_preserve_the_copy_then_resume_an_accepted_push() {
    let s = Sandbox::knowledge();
    let copy = s.kb_open();
    let main = s.kb_main();
    let remote = s.root.join("group/manual.git");
    let before = s.head(&main);
    let file = copy.join("tools/sample.md");
    fs::write(&file, NOTE.replace("unique", "[bad](#gone)")).unwrap();
    let status = s.git(&copy, &["status", "--porcelain"]);
    let err = s.error(&LAND);
    assert!(
        err.contains("heading") && err.contains("tools/sample.md"),
        "{err}"
    );
    assert_eq!(s.git(&copy, &["status", "--porcelain"]), status);
    assert_eq!(before, s.head(&copy));
    fs::write(&file, NOTE.replace("unique", "recovered")).unwrap();
    executable(&remote.join("hooks/pre-receive"), "exit 1");
    assert!(s.error(&LAND).contains("push failed"));
    assert_eq!(before, s.head(&main));
    assert_eq!(before, s.head(&remote));
    assert!(fs::read_to_string(&file).unwrap().contains("recovered"));
    fs::remove_file(remote.join("hooks/pre-receive")).unwrap();
    s.interrupt(&LAND, "push origin");
    let accepted = s.head(&remote);
    assert_ne!(before, accepted);
    assert_eq!(before, s.head(&main));
    assert!(file.is_file());
    assert_eq!(s.ok(&LAND)["sha"], accepted);
    assert!(!copy.exists());
    let w = s.ok(&["workspace", "get"]);
    assert_eq!(
        (&w["repos"], &w["landed_repos"]),
        (&json!([]), &Value::Null)
    );
}

#[test]
fn notes_added_after_an_accepted_push_stay_open_and_land_next() {
    let s = Sandbox::knowledge();
    let copy = s.kb_open();
    let file = copy.join("tools/sample.md");
    fs::write(&file, NOTE.replace("unique", "first")).unwrap();
    s.interrupt(&LAND, "push origin");
    let accepted = s.head(&s.root.join("group/manual.git"));
    fs::write(&file, NOTE.replace("unique", "second")).unwrap();
    let landed = s.ok(&LAND);
    assert_eq!(landed["sha"], accepted);
    assert_eq!(s.head(&s.kb_main()), accepted);
    assert!(fs::read_to_string(&file).unwrap().contains("second"));
    let w = s.ok(&["workspace", "get"]);
    assert_eq!(
        (&w["repos"][0]["dir"], &w["landed_repos"]),
        (&json!("kb"), &Value::Null)
    );
    s.ok(&LAND);
    assert!(!copy.exists());
    assert!(s.run(&["kb", "show", "sample"], 0).contains("second"));
}

#[test]
fn kb_land_relays_post_merge_output_on_stderr() {
    let s = Sandbox::knowledge();
    let copy = s.kb_open();
    s.commit(&copy, "tools/another.md", NOTE);
    executable(
        &s.kb_main().join(".git/hooks/post-merge"),
        "echo kb-install >&2; exit 1",
    );
    let out = s.cli().args(LAND).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        s.head(&s.kb_main())
    );
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("kb-install"));
}

#[test]
fn kb_land_keeps_notes_in_a_merge_of_the_default_branch() {
    let s = Sandbox::knowledge();
    let work = s.kb_open();
    let source = s.source("group", "manual");
    let remote = s.root.join("group/manual.git");
    s.commit(&work, "guides/local.md", NOTE);
    s.commit(&source, "tools/upstream.md", NOTE);
    s.git(&source, &["push", remote.to_str().unwrap(), "HEAD:trunk"]);
    let base = s.head(&remote);
    s.git(&work, &["fetch", "origin"]);
    s.git(&work, &["merge", "--no-ff", "--no-commit", "origin/trunk"]);
    s.commit(&work, "tools/in-merge.md", NOTE);
    let tip = s.head(&work);
    let branch = s.git(&work, &["branch", "--show-current"]);
    let error = s.error(&LAND);
    assert!(error.contains("drop a merge"), "{error}");
    assert!(error.contains(&format!("git -C {} rebase origin/trunk", work.display())));
    assert_eq!(s.head(&remote), base);
    assert_eq!(s.head(&work), tip);
    assert_eq!(s.git(&work, &["branch", "--show-current"]), branch);
    assert_eq!(
        fs::read_to_string(work.join("tools/in-merge.md")).unwrap(),
        NOTE
    );
}

#[test]
fn two_lands_of_one_note_refuse_the_clash_and_keep_the_losing_copy() {
    let mut s = Sandbox::knowledge();
    let first = s.cwd.clone();
    let one = s.kb_open();
    s.new_work();
    let two = s.kb_open();
    for (work, edit) in [(&one, "one"), (&two, "two")] {
        fs::write(work.join("tools/sample.md"), NOTE.replace("unique", edit)).unwrap();
    }
    let results = race(&s, &first, &s.cwd, &LAND);
    assert_eq!(
        results.iter().filter(|o| o.status.success()).count(),
        1,
        "{results:?}"
    );
    let lost = usize::from(results[0].status.success());
    let msg = String::from_utf8_lossy(&results[lost].stdout);
    assert!(
        msg.contains("conflict") && msg.contains("tools/sample.md"),
        "{msg}"
    );
    assert!(msg.contains(&format!(
        "git -C {} rebase origin/trunk",
        [&one, &two][lost].display()
    )));
    assert!([&one, &two][lost].is_dir());
    assert_eq!(
        s.head(&s.kb_main()),
        s.head(&s.root.join("group/manual.git"))
    );
    assert!(!s.kb_main().with_added_extension("land").exists());
}

#[test]
fn readers_see_a_single_commit_during_rebased_land() {
    let mut s = Sandbox::knowledge();
    let one = s.kb_open();
    fs::write(
        one.join("tools/extra.md"),
        NOTE.replace("unique", "additional"),
    )
    .unwrap();
    let first = s.cwd.clone();
    s.new_work();
    let two = s.kb_open();
    fs::write(
        two.join("tools/sample.md"),
        NOTE.replace("unique", "replaced"),
    )
    .unwrap();
    let out = s.cli().current_dir(first).args(LAND).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let before = s.head(&s.kb_main());
    let run = |args: &[&str]| {
        s.cli()
            .args(args)
            .arg("--json")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let children = [
        run(&LAND),
        run(&["kb", "search", "phrase"]),
        run(&["kb", "show", "sample"]),
    ];
    let [land, search, show] = children.map(|c| {
        let out = c.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    });
    let after = land["sha"].as_str().unwrap();
    assert_eq!(s.git(&s.kb_main(), &["rev-parse", "HEAD^"]), before);
    assert_eq!(search["data"]["hits"].as_array().unwrap().len(), 2);
    for result in [search, show] {
        assert!(result["commit"] == before || result["commit"] == after);
        assert!(
            result["data"]
                .to_string()
                .contains(if result["commit"] == before {
                    "unique"
                } else {
                    "replaced"
                }),
            "{result}"
        );
    }
}

#[test]
fn stale_fetch_reads_the_new_remote_commit_without_touching_main_files() {
    let s = Sandbox::knowledge();
    let main = s.kb_main();
    let remote = s.root.join("group/manual.git");
    let source = s.source("group", "manual");
    assert!(s.run(&["kb", "show", "sample"], 0).contains("unique"));
    s.commit(
        &source,
        "tools/sample.md",
        &NOTE.replace("unique", "newest"),
    );
    s.git(&source, &["push", remote.to_str().unwrap(), "main:trunk"]);
    assert!(s.run(&["kb", "show", "sample"], 0).contains("unique"));
    let stale = std::time::SystemTime::now() - std::time::Duration::from_secs(601);
    fs::File::options()
        .write(true)
        .open(main.join(".git/FETCH_HEAD"))
        .unwrap()
        .set_modified(stale)
        .unwrap();
    assert!(s.run(&["kb", "show", "sample"], 0).contains("newest"));
    assert!(fs::read_to_string(main.join("tools/sample.md"))
        .unwrap()
        .contains("unique"));
}

#[test]
fn custom_kb_dir_keeps_staged_work_and_rejects_a_different_repo() {
    let s = Sandbox::knowledge();
    let copy = PathBuf::from(s.run(&["repo", "add", "kb", "--as", "writing"], 0));
    let file = copy.join("tools/sample.md");
    fs::write(&file, NOTE.replace("unique", "staged")).unwrap();
    s.git(&copy, &["add", "."]);
    fs::write(&file, NOTE.replace("unique", "separate")).unwrap();
    let land = ["kb", "land", "writing", "-m", "change"];
    assert!(s.error(&land).contains("staged"));
    assert!(s
        .git(&copy, &["show", ":tools/sample.md"])
        .contains("staged"));
    s.git(&copy, &["add", "."]);
    s.ok(&land);
    assert!(!copy.exists());
    s.ok(&["repo", "add", "kit"]);
    assert!(s
        .error(&["kb", "land", "kit", "-m", "wrong"])
        .contains("not the space's kb"));
}

impl Sandbox {
    fn legacy_book() -> Self {
        let mut s = Self::new();
        fs::write(
            s.root.join(".gitconfig"),
            "[user]\nname=test\nemail=test@example.org\n",
        )
        .unwrap();
        let schema = SCHEMA.split_once('\n').unwrap().1;
        let remote = s.remote("library", "group", &[
            ("kb.toml",schema),
            ("tools/target.md",NOTE),
            ("tools/no-header.md","# Lantern\nAmber quartz\n[still valid](target.md#sample-heading)\n[already broken](missing.md)\n"),
            ("tools/old-date.md","---\nsummary: Old guidance\nverified: yesterday\n---\n# Lighthouse\nAmber stone\n"),
            ("tools/unfinished.md","---\nunknown: true\n# Beacon\nAmber shell\n"),
            ("guides/old-format.md","---\nsummary: Old title\n---\n# Harbor\nAmber waves\n"),
            ("guides/bad-link.md",&format!("{NOTE}\n[outdated](invalid.md#gone)\n")),
            ("index.md","# Lantern\nAmber hiddenroot\n[ignored](tools/target.md#sample-heading)"),
            ("other/target.md","# Harbor\nAmber hiddenfolder"),
            ("misc.txt","hiddenroot"),
        ]);
        let config = format!("clone='owner/{{name}}'\ngithub_account='account'\nkb='{remote}'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true");
        let harness = s.remote(
            "kit",
            "owner",
            &[
                ("space.toml", &config),
                ("rules.md", "guidance"),
                ("kinds/sample/template/AGENTS.md", "context"),
            ],
        );
        s.add("dev", &harness);
        s.new_work();
        s
    }
}

#[test]
fn legacy_book_keeps_every_domain_note_searchable_and_lists_problems() {
    let s = Sandbox::legacy_book();
    for (title, word, path) in [
        ("Lantern", "quartz", "tools/no-header.md"),
        ("Lighthouse", "stone", "tools/old-date.md"),
        ("Beacon", "shell", "tools/unfinished.md"),
        ("Harbor", "waves", "guides/old-format.md"),
    ] {
        for q in [title, word] {
            let result = s.ok(&["kb", "search", q]);
            assert_eq!(result["data"]["hits"][0]["path"], path, "{result}");
        }
        assert!(s.run(&["kb", "show", path], 0).contains(word));
    }
    assert_eq!(
        s.ok(&["kb", "search", "amber"])["data"]["hits"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    for q in ["hiddenroot", "hiddenfolder"] {
        assert_eq!(s.ok(&["kb", "search", q])["data"]["hits"], json!([]));
    }
    for path in ["index", "other/target.md"] {
        s.error(&["kb", "show", path]);
    }
    assert_eq!(s.run(&["kb", "show", "target"], 0), NOTE.trim_end());
    let report = s.error(&["kb", "audit"]);
    let doctor = s.run(&["space", "doctor", "dev"], 0);
    for output in [report, doctor] {
        for path in [
            "no-header.md",
            "old-date.md",
            "unfinished.md",
            "old-format.md",
            "bad-link.md",
        ] {
            assert!(output.contains(path), "{output}");
        }
        assert!(
            !output.contains("index.md") && !output.contains("other/target.md"),
            "{output}"
        );
    }
}

#[test]
fn legacy_book_allows_free_text_and_unrelated_changes_but_validates_modified_notes() {
    let s = Sandbox::legacy_book();
    let copy = s.kb_open();
    let new = copy.join("guides/new.md");
    fs::write(&new, NOTE.replace("env: local", "env: desktop preview")).unwrap();
    fs::write(copy.join("index.md"), "unrelated, not a note").unwrap();
    fs::write(copy.join("misc.bin"), [0xff, 0]).unwrap();
    s.ok(&LAND);
    let result = s.ok(&["kb", "search", "sample", "--env", "desktop preview"]);
    assert!(result["data"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["path"] == "guides/new.md" && h["env"] == "desktop preview"));
    let copy = s.kb_open();
    let before = s.head(&s.kb_main());
    s.commit(&copy, "tools/old-date.md", "# Changed but invalid\n");
    let err = s.error(&LAND);
    assert!(
        err.contains("old-date.md") && !err.contains("no-header.md"),
        "{err}"
    );
    assert_eq!(s.head(&s.kb_main()), before);
    fs::write(copy.join("tools/old-date.md"), NOTE).unwrap();
    s.ok(&LAND);
}

#[test]
fn legacy_book_blocks_newly_broken_links_even_in_malformed_untouched_notes() {
    let s = Sandbox::legacy_book();
    let copy = s.kb_open();
    let target = copy.join("tools/target.md");
    for replacement in [Some(NOTE.replace("Sample heading", "Renamed")), None] {
        match replacement {
            Some(text) => fs::write(&target, text).unwrap(),
            None => fs::remove_file(&target).unwrap(),
        }
        let error = s.error(&LAND);
        assert!(
            error.contains("no-header.md") && error.contains("target.md#sample-heading"),
            "{error}"
        );
        assert!(
            !error.contains("missing.md")
                && !error.contains("bad-link.md")
                && !error.contains("index.md"),
            "{error}"
        );
    }
    fs::write(copy.join("tools/no-header.md"), NOTE).unwrap();
    s.ok(&LAND);
}

#[test]
fn rebase_checks_incoming_links_added_on_origin_after_the_checkout() {
    let mut s = Sandbox::legacy_book();
    let first = s.cwd.clone();
    let copy = s.kb_open();
    fs::write(
        copy.join("tools/target.md"),
        format!("{NOTE}\n## Temporary\n"),
    )
    .unwrap();
    s.ok(&LAND);
    let copy = s.kb_open();
    fs::write(copy.join("tools/target.md"), NOTE).unwrap();
    s.new_work();
    let second = s.kb_open();
    fs::write(
        second.join("guides/arrival.md"),
        format!("{NOTE}\n[see](../tools/target.md#temporary)"),
    )
    .unwrap();
    s.ok(&LAND);
    let main = s.head(&s.kb_main());
    s.cwd = first;
    let error = s.error(&LAND);
    assert!(
        error.contains("arrival.md") && error.contains("#temporary"),
        "{error}"
    );
    assert_eq!(s.head(&s.kb_main()), main);
    assert!(copy.exists());
}
