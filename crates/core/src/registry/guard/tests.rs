use super::shell::{actions, Action};
use std::path::{Path, PathBuf};

mod find;
mod links;
mod wrappers;

fn found(command: &str) -> Vec<Action> {
    actions(command, Path::new("/w"), Path::new("/home/test"))
}

fn launches(command: &str) -> Vec<Option<PathBuf>> {
    found(command)
        .into_iter()
        .filter_map(|a| match a {
            Action::Launch(dir) => Some(dir),
            _ => None,
        })
        .collect()
}

#[test]
fn command_positions_ignore_comments_literals_heredoc_data_and_probes() {
    for command in [
    "claude --version --verbose", "codex exec --help", "agy run -h --", "claude -p -V",
    "grep claude file","printf '%s' 'x; agy'","echo '$(codex)'","echo \"a (claude)\"","command -pv agy; which codex; type claude",
    "claude --version 2>&1 | cat; agy -h; codex --help; /bin/claude -V",
    "git -C foo commit -m 'feat(codex): unfinished","echo ok # cd sub; agy",
    "cat <<'END'\nclaude\nEND\ntrue","cat <<END\ncodex --model x\nEND","cat <<'END' | python3 -\nprint('claude')\nEND",
    "cat <<'END'\nclaude\nEND\necho \"unfinished","echo $((2 << 3))","sudo -h; xargs -I; env -C","echo ok; git commit -m 'a; claude'",
    "cd /tmp; agy usage --json; agy models; codex debug prompt-input; codex app-server generate-json-schema --out dir",
    "jq '.[] | select(.name | test(\"codex|other\"))' file; echo \"unfinished",
    "python - <<'PY'\n# docs: $(claude)\nPY",
    "opencode -v; opencode --version; opencode run --help; opencode models","opencode --log-level info --server http://h session list",
    "opencode service status; opencode auth list; opencode api GET /api/info; opencode debug paths",
    "opencode-cli --version; /Applications/OpenCode.app/Contents/Resources/opencode-cli service restart; opencode2 -v",
    "open -a OpenCode; opencode-desktop",
    "opencode --completions zsh; opencode run --completions=fish; opencode api",
    "opencode api -d post head /api/info; opencode --server http://h api --param limit=1 session.list; opencode api session.get",
    &format!("{}echo codex{}","$(".repeat(65),")".repeat(65)),
 ]{assert!(launches(command).is_empty(),"{command}");}
}

#[test]
fn nested_commands_are_checked_in_their_own_directory() {
    for (command, dir) in [
        ("FOO=1 env -i X=a exec /bin/claude", "/w"),
        ("X=1 nohup timeout -k 1 10s command codex", "/w"),
        ("cd away && env -u SHELL sudo -D /x nice -n 1 agy", "/x"),
        ("echo a | xargs -n 1 caffeinate -t 10 claude", "/w"),
        ("timeout --signal TERM 1 codex exec -C /x hi", "/x"),
        ("codex --cd=/x", "/x"),
        ("agy --cwd sub", "/w/sub"),
        ("codex -C/x", "/x"),
        ("codex -- -C /x", "/w"),
        ("cd /x &&\n bash -lc 'env --chdir=y zsh -c \"agy\"'", "/x/y"),
        ("for f in x; do claude; done", "/w"),
        ("if true; then codex; fi", "/w"),
        ("cat <<-'EOF' | bash\n\tcd /x; claude\n\tEOF", "/x"),
        ("bash <<< 'cd /x; codex'", "/x"),
        ("cat <<EOF\n$(cd /x; agy)\nEOF", "/x"),
        ("echo \"$(cd /x && claude)\"", "/x"),
        ("out=`cd /x && agy`", "/x"),
        ("eval 'cd /x'; claude", "/x"),
        ("cd /x || agy", "/w"),
        ("cd /x || exit 1; codex", "/x"),
        ("(cd /x); agy", "/w"),
        ("cd /x | cat; claude", "/w"),
        ("cd /x && echo yes & agy", "/w"),
        ("true && \\\n codex --cd 'with space'", "/w/with space"),
        ("cd ~/projects; agy", "/home/test/projects"),
        ("cd ~//projects; agy", "/home/test/projects"),
        ("claude -- --version", "/w"),
        ("codex exec -- --help", "/w"),
        ("claude -p \"unfinished", "/w"),
        ("git status # mention\nagy", "/w"),
        ("sh -c 'cd /x && codex app-server'", "/x"),
        ("opencode", "/w"),
        ("opencode /x", "/x"),
        ("cd /y && opencode --auto -c sub", "/y/sub"),
        (
            "opencode --server http://h -s ses_1 --prompt 'go on' /x",
            "/x",
        ),
        ("opencode --session=ses_1 -- models", "/w/models"),
        ("opencode -- --version", "/w/--version"),
        ("opencode run 'fix it' /x", "/w"),
        ("opencode --standalone mini", "/w"),
        ("cd /x; opencode acp", "/x"),
        ("opencode serve --port 0", "/w"),
        (
            "/Applications/OpenCode.app/Contents/Resources/opencode-cli /x",
            "/x",
        ),
        ("cd /x; opencode-cli run hi", "/x"),
        ("opencode2 /x", "/x"),
        ("opencode /x \"unfinished", "/x"),
    ] {
        assert_eq!(
            launches(command),
            vec![Some(PathBuf::from(dir))],
            "{command}"
        );
    }
    for cmd in [
        "cd -; agy",
        "cd $DIR; claude",
        "codex -C \"$dir\"",
        "cd $(mktemp -d); agy",
        "opencode \"$DIR\"",
        "opencode api post /api/session --data '{}'",
        "opencode api --data get -H a:b POST /api/session",
        "opencode --server=http://h api session.create -d'{}'",
        "opencode api -- patch /api/session/ses_1",
    ] {
        assert_eq!(launches(cmd), [None], "{cmd}");
    }
}

#[test]
fn a_launch_nested_too_deep_to_parse_is_still_found() {
    for (command, dir) in [
        ("codex", Some("/w")),
        ("opencode /x", Some("/x")),
        ("cd /x; codex", None),
    ] {
        let deep = format!("{}{command}{}", "$(".repeat(65), ")".repeat(65));
        assert_eq!(launches(&deep), [dir.map(PathBuf::from)], "{command}");
    }
}

#[test]
fn writes_are_distinct_from_path_mentions() {
    for cmd in [
        "git -c a.b=c -C /x restore f",
        "git --no-pager -C /x checkout -- f",
        "git --git-dir /g --namespace test --config-env a.b=VAR --work-tree=/x reset",
        "git -C / --no-pager -Cx -c key=value clean",
        "git -C /x commit --no-verify -m bypass",
        "git -C /x add file",
        "git -C /x pull --ff-only",
        "git -C /x revert HEAD",
        "git -C /x am patch",
        "git -C /x stash",
        "git -C /x stash push -u",
        "git -C /x stash pop",
    ] {
        assert!(
            matches!(actions(cmd, Path::new("/w"), Path::new("/home/test")).as_slice(),
            [Action::Write(p)] if p == Path::new("/x")),
            "{cmd}"
        );
    }
    for cmd in [
        "git -C /x status",
        "git -C /x stash list",
        "git -C /x stash show -p",
    ] {
        assert!(
            actions(cmd, Path::new("/w"), Path::new("/home/test")).is_empty(),
            "{cmd}"
        );
    }
    for cmd in [
        "echo data > /x/file",
        "touch /x/file",
        "sed -i '' s/a/b/ /x/file",
        "sh -c 'tee /x/file'",
        "mv a /x/file",
        "apply_patch <<'PATCH'\n*** Add File: /x/file\nPATCH",
    ] {
        assert!(
            actions(cmd, Path::new("/w"), Path::new("/home/test"))
                .iter()
                .any(|a| matches!(a,Action::Write(p) if p==Path::new("/x/file"))),
            "{cmd}"
        );
    }
    for cmd in [
        "cd /x; rm file",
        "rm -rf a /x/file",
        "rmdir /x/file",
        "mv -f /x/file a",
    ] {
        assert!(
            actions(cmd, Path::new("/w"), Path::new("/home/test"))
                .iter()
                .any(|a| matches!(a,Action::Remove(r) if r.glob.is_none() && r.path==Path::new("/x/file"))),
            "{cmd}"
        );
    }
}

#[test]
fn an_in_place_edit_writes_its_files_and_never_its_script_or_backup_suffix() {
    for (command, files) in [
        ("sed -i '' 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i '' 's|a|b|' /x/f g", vec!["/x/f", "/w/g"]),
        ("sed -Ei '' 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i '' -E 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i '' -e 's|a|b|' /x/f", vec!["/x/f"]),
        (
            "sed -i '' -e 's|a|b|' -e 's|c|d|' /x/f g",
            vec!["/x/f", "/w/g"],
        ),
        ("sed -i '' -f edits.sed /x/f", vec!["/x/f"]),
        ("sed -i .bak 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -I '' 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i 's|a|b|' /x/f g", vec!["/x/f", "/w/g"]),
        ("sed 's|a|b|' -i /x/f", vec!["/x/f"]),
        ("sed -ni p /x/f", vec!["/x/f"]),
        ("sed -i.bak 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i -e 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i -es/a/b/ /x/f", vec!["/x/f"]),
        ("sed -ne 's|a|b|p' -i /x/f", vec!["/x/f"]),
        ("sed -i --expression='s|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i --expression 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i --file edits.sed /x/f", vec!["/x/f"]),
        ("sed --in-place 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed --in-place=.bak 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed --in-pl -e 's|a|b|' /x/f", vec!["/x/f"]),
        ("sed -i 's|a|b|' -- /x/f", vec!["/x/f"]),
        // GNU reads the empty word as the script, and `-n` then empties the file.
        ("sed -n -i '' /x/f", vec!["/x/f"]),
        // `-l` has a value only in GNU `sed`, so it never hides the flag after it.
        ("sed -l -i -e p /x/f", vec!["/x/f"]),
        ("perl -pi -e 's|a|b|' /x/f", vec!["/x/f"]),
        ("perl -i.bak -pe 's|a|b|' /x/f g", vec!["/x/f", "/w/g"]),
        ("perl -i -e's|a|b|' /x/f", vec!["/x/f"]),
        ("perl -0777 -pi -e 's|a|b|' /x/f", vec!["/x/f"]),
        ("perl -0777pi -e 's|a|b|' /x/f", vec!["/x/f"]),
        ("perl -lpi -E 's|a|b|' /x/f", vec!["/x/f"]),
        ("perl -I lib -Mstrict -pi -e 's|a|b|' /x/f", vec!["/x/f"]),
        ("perl -pi edit.pl /x/f", vec!["/x/f"]),
        ("perl -pi -e 's|a|b|' -- /x/f", vec!["/x/f"]),
        ("sed -n 's|a|b|p' /x/f", vec![]),
        ("sed -e -i /x/f", vec![]),
        ("perl -ne 'print' /x/f", vec![]),
        ("perl -Mbigint -e 1 /x/f", vec![]),
        ("perl tool.pl -i /x/f", vec![]),
    ] {
        let files: Vec<_> = files.iter().map(|f| Action::Write(f.into())).collect();
        assert_eq!(found(command), files, "{command}");
    }
}

#[test]
fn an_empty_word_after_sed_i_is_a_script_when_a_file_follows_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (f, g) = (root.join("f"), root.join("g"));
    for file in [&f, &g] {
        std::fs::write(file, "a").unwrap();
    }
    let both = [Action::Write(f.clone()), Action::Write(g.clone())];
    let (f, g) = (f.display(), g.display());
    for command in [
        format!("sed -n -i '' {f} {g}"),
        format!("sed -i '' 's|a|b|' {f} {g}"),
    ] {
        assert_eq!(found(&command), both, "{command}");
    }
    let relative = actions("sed -n -i '' f g", &root, Path::new("/home/test"));
    assert_eq!(relative, both);
}

#[test]
fn a_patch_names_files_only_in_its_headers() {
    for (patch, files) in [
        (
            "*** Update File: a\n*** Move to: b\n@@\n *** Add File: x\n*** Delete File: c",
            vec!["a", "b", "c"],
        ),
        // Both readers trim a header, but inside an update a leading space makes it a line of the file.
        (
            "  *** Add File:   a \n+*** Add File: x\n\t*** Delete File: b\n *** Update File: c",
            vec!["a", "b", "c"],
        ),
        (
            "*** Update File: a\n@@\n *** Add File: x\n *** Move to: y\n-b\n+B\n*** Add File: c",
            vec!["a", "c"],
        ),
    ] {
        assert_eq!(
            super::patch_paths(patch).collect::<Vec<_>>(),
            files,
            "{patch}"
        );
    }
}

#[test]
fn find_removes_its_folders_however_it_runs_the_removal() {
    let removes = |cmd: &str| {
        actions(cmd, Path::new("/w"), Path::new("/home/test"))
            .iter()
            .any(|a| matches!(a, Action::Remove(r) if r.path == Path::new("/x") && r.folders))
    };
    for run in [
        "rm -rf {}",
        "/bin/rm -rf {}",
        "mv {} /tmp",
        "rmdir {}",
        "sudo rm -rf {}",
        "sudo -nu root -- /bin/rm {}",
        "sudo --prompt x rm {}",
        "env rm {}",
        "/usr/bin/env -i -u HOME A=1 rm {}",
        "env -S 'rm -rf' {}",
        "env -iS'A=1 rm -rf' {}",
        "env --split-string='-u HOME rm' {}",
        "command rm {}",
        "nohup nice -n 5 rm {}",
        "nice -5 rm {}",
        "timeout -k 1 10s rm {}",
        "time -p caffeinate -t 5 rm {}",
        "xargs -0I % rm {}",
        "sh -c 'rm -rf {}'",
        "sudo bash -ec 'for f; do rm -rf \"$f\"; done' _ {}",
        "sh -c 'echo {} | xargs rm'",
        "find {} -delete",
    ] {
        for flag in ["-exec", "-execdir", "-ok", "-okdir"] {
            for end in ["\\;", "';'", "+"] {
                let cmd = format!("find /x -name y {flag} {run} {end}");
                // `+` ends the command only after `{}`, so elsewhere it is one more word.
                assert!(removes(&cmd), "{cmd}");
            }
        }
    }
    assert!(removes("find /x -exec echo + \\; -exec sudo rm {} +"));
    assert!(removes("find /x -exec echo {} + -delete"));
    // What a predicate takes is no action, even when it is spelled like one.
    let mut named = vec![
        "find /x ! -name -exec -delete",
        "find /x -name -exec -o -delete",
        "find /x -name -exec -exec sudo rm {} \\;",
    ];
    named.retain(|cmd| !removes(cmd));
    assert!(named.is_empty(), "missed {named:?}");
    let mut named = vec!["find /x -name -delete -print", "find /x -name -exec -print"];
    named.retain(|cmd| removes(cmd));
    assert!(named.is_empty(), "refused {named:?}");
    for run in [
        "ls {}",
        "echo rm {}",
        "grep -l rm {}",
        "sudo ls {}",
        "env A=rm cat {}",
        "command -v rm",
        "cp {} /tmp",
        "sh -c 'echo rm \"$1\"' _ {}",
        "echo -delete {}",
        "git log --grep mv {}",
    ] {
        let cmd = format!("find /x -name rm -exec {run} \\; -print");
        assert!(!removes(&cmd), "{cmd}");
    }
}

#[test]
fn a_command_find_runs_is_checked_like_any_other() {
    assert!(found("find . -exec rm -rf /x/repos \\;")
        .iter()
        .any(|a| matches!(a, Action::Remove(r) if r.path == Path::new("/x/repos"))));
    assert!(found("find . -exec cp {} /x/main \\;")
        .iter()
        .any(|a| matches!(a, Action::Write(p) if p == Path::new("/x/main"))));
    assert_eq!(launches("find . -exec env codex \\;"), [Some("/w".into())]);
    assert_eq!(launches("find . -execdir codex \\;"), [None]);
    assert_eq!(launches("env -S 'A=1 codex exec' hi"), [Some("/w".into())]);
    let deep = format!("find /x {}rm {{}}", "-exec find {} ".repeat(5000));
    assert!(found(&deep).iter().any(|a| matches!(a, Action::Remove(_))));
}

#[test]
fn removals_name_what_a_glob_a_brace_or_find_reaches() {
    let removed = |cmd: &str| {
        actions(cmd, Path::new("/w"), Path::new("/home/test"))
            .into_iter()
            .filter_map(|a| match a {
                Action::Remove(r) => Some((r.path.display().to_string(), r.glob)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let glob = |path: &str, glob: &str| vec![(path.to_owned(), Some(glob.to_owned()))];
    let whole = |path: &str| vec![(path.to_owned(), None)];
    assert_eq!(removed("rm -rf /x/*"), glob("/x", "*"));
    assert_eq!(removed("cd /x && rm -rf r*/"), glob("/x/.", "r*"));
    assert_eq!(removed("rm /*"), glob("/", "*"));
    assert_eq!(
        removed("rm -rf /x/{a,b}"),
        [whole("/x/a"), whole("/x/b")].concat()
    );
    assert_eq!(removed("find /x -name y -delete"), whole("/x"));
    assert_eq!(removed("find -type f -exec rm {} +"), whole("/w/."));
    assert_eq!(removed("mv -t /tmp /x"), whole("/x"));
    assert_eq!(removed("mv --target-directory=/x y"), whole("/w/y"));
    assert_eq!(removed("find /x -name y"), []);
    assert_eq!(removed("find -L /x -delete"), whole("/x/"));
    assert_eq!(removed("mv -vt /tmp /x"), whole("/x"));
    assert_eq!(removed("mv /x{,.bak}"), whole("/x"));
    assert_eq!(
        removed("rm -r /{a,{b,c}}"),
        [whole("/a"), whole("/b"), whole("/c")].concat()
    );
    assert!(removed(&format!("rm {}", "{a,b}".repeat(40))).len() <= 512);
    for (glob, name, yes) in [
        ("*", "repos", true),
        ("re*s", "repos", true),
        ("*.tmp", "repos", false),
        ("re?os", "repos", true),
        ("[a-z]epos", "repos", true),
        ("repo", "repos", false),
        ("[0-9]*", "repos", false),
        ("[!r]*", "repos", false),
        ("[!0-9]*", "repos", true),
        ("[]r]epos", "repos", true),
        (
            "*[0-9a-f-]*z",
            "019b3f2a-7c41-7000-8000-000000000001",
            false,
        ),
        (&"*".repeat(40), "repos", true),
        (
            &format!("{}z", "*[0-9a-f-]".repeat(12)),
            "019b3f2a-7c41-7000-8000-000000000001",
            false,
        ),
    ] {
        assert_eq!(super::words::matches(glob, name), yes, "{glob} {name}");
    }
}

#[test]
fn tool_overrides_are_relative_to_the_event_regardless_of_launch_scope() {
    use super::{Call, Client};
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let event_dir = root.join("event");
    let launch = root.join("project");
    let event = json!({
        "cwd": event_dir,
        "workspace_cwd": "/ignored",
        "tool_name": "Bash",
        "tool_input": {"command":"pwd", "workdir":"sub"},
        "toolCall": {"name":"run_command", "args":{"CommandLine":"pwd", "Cwd":"sub"}}
    });
    for (client, scope, expected) in [
        (Client::Claude, Some(launch.as_path()), &launch),
        (Client::Claude, None, &event_dir),
        (Client::Codex, Some(launch.as_path()), &launch),
        (Client::Agy, Some(launch.as_path()), &event_dir),
        (Client::OpenCode, Some(launch.as_path()), &event_dir),
    ] {
        let call = Call::parse(client, &event, scope, &root).unwrap();
        assert_eq!(&call.session, expected);
        assert_eq!(call.cwd, event_dir.join("sub"));
    }
}
