//! Programs that run another one, and how each reads its own flags.
use super::{found, launches};
use crate::registry::guard::shell::Action;
use std::path::{Path, PathBuf};

/// The one path a command removes.
fn removed(cmd: &str) -> Option<PathBuf> {
    match found(cmd).as_slice() {
        [Action::Remove(r)] => Some(r.path.clone()),
        _ => None,
    }
}

#[test]
fn a_flag_cluster_changes_folder_like_the_flag_alone() {
    for (cmd, dir) in [
        ("env -iC /x claude", "/x"),
        ("env -iC/x claude", "/x"),
        ("env -i0vC sub claude", "/w/sub"),
        ("env -iu HOME -C /x claude", "/x"),
        ("env --chd /x claude", "/x"),
        ("sudo -nD /x claude", "/x"),
        ("sudo -nD/x claude", "/x"),
        ("sudo -nu root -D /x claude", "/x"),
        // Here the letter is another flag's value.
        ("env -uC claude", "/w"),
        ("sudo -uD claude", "/w"),
        ("exec -cla name claude", "/w"),
    ] {
        assert_eq!(launches(cmd), [Some(dir.into())], "{cmd}");
    }
}

#[test]
fn a_lone_dash_is_a_flag_of_env() {
    for cmd in [
        "env - rm /x",
        "env - A=1 rm /x",
        "env -i - -u HOME rm /x",
        "env -S '- rm' /x",
    ] {
        assert_eq!(removed(cmd).as_deref(), Some(Path::new("/x")), "{cmd}");
    }
}

#[test]
fn every_xargs_flag_leaves_the_command_it_runs() {
    for flags in [
        "--max-args 1",
        "--max-args=1",
        "--max-procs 4 --max-chars 900",
        "--delimiter , --arg-file list",
        "--process-slot-var SLOT",
        "--max-a 1",
        "--null --no-run-if-empty --verbose",
        "--replace --max-lines --eof",
        "--replace=% -0rt",
        "-0n 1 -P4",
        "-i% -l1 -eEND",
        "-ifoon -L 1",
    ] {
        let cmd = format!("xargs {flags} rm /x");
        assert_eq!(removed(&cmd).as_deref(), Some(Path::new("/x")), "{cmd}");
    }
}

#[test]
fn env_splits_a_string_by_its_own_rules() {
    for cmd in [
        r"env -S 'rm\_-rf\_/x'",
        r"env -vS'rm\_-rf' /x",
        r"env '--split-string=A=1\_rm' /x",
        r"env -S 'rm /x # not /y'",
        r"env -S 'rm /x\c /y'",
        r#"env -S '"rm" /x'"#,
        r#"env -S "r'm' /x""#,
    ] {
        assert_eq!(removed(cmd).as_deref(), Some(Path::new("/x")), "{cmd}");
    }
    for (cmd, path) in [
        (r#"env -S 'rm "/x\_y"'"#, "/x y"),
        ("env -S 'rm /x;y'", "/x;y"),
        (r"env -S 'rm /x\#y'", "/x#y"),
    ] {
        assert_eq!(removed(cmd).as_deref(), Some(Path::new(path)), "{cmd}");
    }
}

#[test]
fn wrappers_nested_past_the_limit_are_still_read_for_an_agent() {
    let strings = "-S ".repeat(200_000);
    assert_eq!(launches(&format!("env {strings} claude")), [None]);
    assert_eq!(launches(&format!("env {strings} ls")), []);
    let cmd = format!("find /x -exec env {strings} rm {{}} +");
    assert!(found(&cmd)
        .iter()
        .any(|a| matches!(a, Action::Remove(r) if r.path == Path::new("/x"))));
    // One count covers the shells and the wrappers inside them.
    let inside = |shells: usize, wrappers: usize| {
        let (open, close) = ("$(".repeat(shells), ")".repeat(shells));
        launches(&format!(
            "{open}env {} codex{close}",
            "-S ".repeat(wrappers)
        ))
    };
    assert_eq!(inside(20, 3), [Some("/w".into())]);
    assert_eq!(inside(3, 20), [Some("/w".into())]);
    assert_eq!(inside(15, 15), [None]);
}

#[test]
fn a_command_past_the_wrapper_limit_is_reported_unread() {
    let nested = |levels: usize, run: &str| found(&format!("env {} {run}", "-S ".repeat(levels)));
    for run in ["rm -rf /x", "sed -i s/a/b/ /x/f"] {
        assert_eq!(nested(30, run), [Action::Unread], "{run}");
    }
    assert_eq!(nested(30, "codex"), [Action::Launch(None), Action::Unread]);
    assert!(matches!(
        nested(22, "rm -rf /x").as_slice(),
        [Action::Remove(r)] if r.path == Path::new("/x")
    ));
}
