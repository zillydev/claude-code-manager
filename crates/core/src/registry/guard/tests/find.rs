//! What `find` and `xargs` hand to the commands they run.
use super::found;
use crate::registry::guard::{reach::Reach, shell::Action};
use std::path::Path;

fn names(reach: &Reach, path: &str) -> bool {
    reach.path == Path::new(path) && reach.folders
}

/// Whether a command may write to anything under `path`.
fn sweeps(cmd: &str, path: &str) -> bool {
    let mut all = found(cmd).into_iter();
    all.any(|a| matches!(a, Action::Sweep(r) if names(&r, path)))
}

fn removes(cmd: &str, path: &str) -> bool {
    let mut all = found(cmd).into_iter();
    all.any(|a| matches!(a, Action::Remove(r) if names(&r, path)))
}

fn failing<'a>(cmds: &[&'a str], holds: impl Fn(&str) -> bool) -> Vec<&'a str> {
    cmds.iter().copied().filter(|cmd| !holds(cmd)).collect()
}

#[test]
fn a_command_that_writes_to_a_match_writes_anywhere_below_the_folder() {
    let missed = failing(
        &[
            "find /x -exec touch {} \\;",
            "find /x -type f -exec sed -i '' s/a/b/ {} +",
            "find /x -exec perl -pi -e s/a/b/ {} +",
            "find /x -exec sudo chmod 600 {} +",
            "find /x -exec cp /tmp/a {}/b \\;",
            "find /x -exec cp /tmp/a {}.bak \\;",
            "find /x -exec mv /tmp/a {} \\;",
            "find /x -exec cp -t {} /tmp/a \\;",
            "find /x -exec git -C {} pull \\;",
            "find /x -exec sh -c 'touch {}' \\;",
            "find /x -exec sh -c 'touch \"$1\"' _ {} \\;",
            "find /x -exec sh -c 'touch \"$0\"' {} \\;",
            "find /x -exec sh -c 'echo > \"${1%.md}.txt\"' _ {} \\;",
            "find /x -exec sh -c 'touch \"$2\"' _ a {} \\;",
            "find /x -exec bash -ec 'touch \"$@\"' _ {} +",
            "find /x -exec bash -c 'touch \"$3\"' _ {} +",
            "find /x -exec sh -c 'for f; do touch \"$f\"; done' _ {} +",
            "find /x -exec sh -c 'for f in \"$@\"; do echo > $f.bak; done' _ {} +",
            "find /x -exec sh -c 'f=$1; touch \"$f\"' _ {} \\;",
            "find /x -exec sh -c 'cd \"$1\" && touch a' _ {} \\;",
            "find /x -exec sh -c 'sh -c \"touch \\\"\\$1\\\"\" _ \"$1\"' _ {} \\;",
            "find /x -execdir touch {} \\;",
            "find /x -execdir touch a \\;",
            "find /x -execdir sh -c 'echo > a' \\;",
            "find /x -okdir cp {} sub/a \\;",
            "find /x -name .git -execdir git pull \\;",
            "find /y /x -exec touch {} +",
            "cd /x && find . -exec touch {} +",
            "cd /x && find -exec touch {} +",
            "find /x -exec find {} -exec touch {} +",
            "find /tmp -exec cp {} /x/{} \\;",
        ],
        |cmd| sweeps(cmd, "/x") || sweeps(cmd, "/x//tmp"),
    );
    assert!(missed.is_empty(), "missed {missed:#?}");
    let refused = failing(
        &[
            "find /x -exec cp {} /tmp \\;",
            "find /x -exec cp -t /tmp {} +",
            "find /x -exec install -m 644 {} /tmp/a \\;",
            "find /x -exec ln -s {} /tmp/a \\;",
            "find /x -exec ln -s {} \\;",
            "find /x -exec touch -r {} /tmp/a \\;",
            "find /x -exec sed -n p {} +",
            "find /x -exec cat {} + > /tmp/a",
            "find /x -exec sh -c 'cp \"$1\" \"$2\"' _ {} /tmp/a \\;",
            "find /x -exec sh -c 'cat \"$1\" >> /tmp/a' _ {} \\;",
            "find /x -exec git -C {} status \\;",
            "find /x -execdir cp {} /tmp \\;",
            "find /x -name {} -print",
        ],
        |cmd| !found(cmd).iter().any(|a| matches!(a, Action::Sweep(_))),
    );
    assert!(refused.is_empty(), "refused {refused:#?}");
}

#[test]
fn xargs_runs_its_command_on_what_find_prints() {
    let missed = failing(
        &[
            "find /x -name a | xargs rm",
            "find /x -print0 | xargs -0 rm -rf",
            "find /x | xargs -n 1 sudo rm",
            "find /x | xargs --max-args 1 rm",
            "find /x | grep -v b | sort | xargs rm",
            "find /x | xargs grep -l a | xargs rm",
            "find /x | xargs -I% rm %",
            "find /x | xargs -0I % rm %",
            "find /x | xargs -i rm {}",
            "find /x | xargs --replace=F rm F",
            "find /x | xargs -I{} sh -c 'rm {}'",
            "find /x | xargs -J % mv % /tmp",
            "find /x | xargs sh -c 'rm \"$@\"' _",
            "find /x | xargs -I% find % -delete",
            "find /x | while IFS= read -r f; do rm \"$f\"; done",
            "find /tmp /x | xargs rm",
        ],
        |cmd| removes(cmd, "/x"),
    );
    assert!(missed.is_empty(), "missed {missed:#?}");
    assert!(sweeps("find /x | xargs sed -i s/a/b/", "/x"));
    assert!(sweeps("find /x | xargs -I% cp /tmp/a %", "/x"));
    assert!(removes("echo /x | xargs rm -rf", "/x"));
    let refused = failing(
        &[
            "find /x | xargs ls",
            "find /x | xargs cp -t /tmp",
            "find /x | xargs -I% cp % /tmp",
            "find /x | wc -l; rm -rf /tmp/a",
            "find /x | while read -r f; do echo \"$f\"; done; rm -rf /tmp/a",
        ],
        |cmd| !removes(cmd, "/x") && !sweeps(cmd, "/x"),
    );
    assert!(refused.is_empty(), "refused {refused:#?}");
}

#[test]
fn find_reads_its_folders_past_every_leading_option() {
    let missed = failing(
        &[
            "find -- /x -delete",
            "find -L -- /x -delete",
            "find -f /x -delete",
            "find -f /y -f /x -delete",
            "find -f/y -f/x -- -delete",
            "find -Xdf /x /y -delete",
            "find -f /y /x -delete",
            "find -f /y -- /x -delete",
            "find -O3 -D tree /x -delete",
            "find -xs /x -delete",
            "find /x \\( -name a -o -name b \\) -delete",
        ],
        |cmd| removes(cmd, "/x"),
    );
    assert!(missed.is_empty(), "missed {missed:#?}");
    for cmd in [
        "find -f /x -delete",
        "find -- /x -delete",
        "find /x -follow -delete",
        "find -O3 -D tree /x -delete",
    ] {
        assert!(!removes(cmd, "/w/."), "{cmd}");
    }
    for cmd in [
        "find -flags a -delete",
        "find -depth -delete",
        "find -delete",
    ] {
        assert!(removes(cmd, "/w/."), "{cmd}");
    }
    for file in ["-fprint", "-fprint0", "-fls", "-fprintf"] {
        let cmd = format!("find /y {file} /x '%p' -print");
        assert!(
            found(&cmd)
                .iter()
                .any(|a| matches!(a, Action::Write(p) if p == Path::new("/x"))),
            "{cmd}"
        );
    }
}

#[test]
fn only_a_find_that_follows_links_reaches_through_them() {
    let through = |cmd: &str| {
        let mut all = found(cmd).into_iter();
        all.any(|a| matches!(a, Action::Remove(r) | Action::Sweep(r) if r.links))
    };
    for cmd in [
        "find -L /x -delete",
        "find -HL /x -exec touch {} +",
        "find /x -follow -delete",
        "find -L /x | xargs rm",
        "find -H /x/* -delete",
    ] {
        assert!(through(cmd), "{cmd}");
    }
    for cmd in [
        "find /x -delete",
        "find -LP /x -delete",
        "find -H /x -delete",
        "find /x -name -follow -delete",
        "rm -rf /x",
    ] {
        assert!(!through(cmd), "{cmd}");
    }
}

#[test]
fn chained_finds_stay_within_the_time_the_guard_has() {
    let chain = "| xargs -I% find a% b% -exec touch % \\; ".repeat(40);
    assert!(!found(&format!("find /x /y {chain}")).is_empty());
}

#[test]
fn a_path_relative_to_a_match_reaches_above_where_find_starts() {
    let writes = |cmd: &str| {
        let paths = found(cmd).into_iter().filter_map(|a| match a {
            Action::Write(path) => Some(path.display().to_string()),
            _ => None,
        });
        paths.collect::<Vec<_>>()
    };
    for (cmd, start, above) in [
        (
            "find /x/input -execdir touch marker \\;",
            "/x/input",
            vec!["/x/marker"],
        ),
        (
            "find /x/input -okdir sh -c 'echo > marker' \\;",
            "/x/input",
            vec!["/x/marker"],
        ),
        (
            "find /x/sub -execdir touch ../marker \\;",
            "/x/sub",
            vec!["/x/marker", "/marker"],
        ),
        (
            "find /x/sub -exec touch {}/../marker \\;",
            "/x/sub",
            vec!["/x/marker"],
        ),
        (
            "find /x/sub -exec touch {}/a/../../b/../marker \\;",
            "/x/sub",
            vec!["/x/marker"],
        ),
        (
            "find /x/sub -exec sh -c 'cd \"$1\" && touch ../marker' _ {} \\;",
            "/x/sub",
            vec!["/x/marker"],
        ),
        ("find /x -execdir touch {} \\;", "/x", vec![]),
        ("find /x -exec touch {}/a/../b \\;", "/x", vec![]),
    ] {
        assert_eq!(writes(cmd), above, "{cmd}");
        assert!(sweeps(cmd, start), "{cmd}");
    }
    // The matches of a glob lie right in its folder.
    assert_eq!(writes("find /x/* -execdir touch marker \\;"), ["/x/marker"]);
    assert_eq!(
        found("find /x -execdir cp {} /tmp \\;"),
        [Action::Write("/tmp".into())]
    );
    let cmd = "find /x/sub -execdir rm -rf ../a \\;";
    for path in ["/x/sub", "/x/a", "/a"] {
        assert!(removes(cmd, path), "{path}");
    }
    let above = |a: &Action| matches!(a, Action::Remove(r) if r.path == Path::new("/x") && r.glob.as_deref() == Some("*"));
    assert!(found("find /x/sub -execdir rm -rf ./* \\;")
        .iter()
        .any(above));
}

#[test]
fn a_find_with_more_folders_than_it_keeps_reaches_the_whole_disk() {
    let many: String = (0..256).map(|n| format!("/y/{n} ")).collect();
    for run in ["-exec touch {} +", "-delete", "| xargs rm"] {
        let cmd = format!("find {many} /x {run}");
        assert!(sweeps(&cmd, "/") || removes(&cmd, "/"), "{run}");
        let cmd = format!("find {many} {run}");
        assert!(!sweeps(&cmd, "/") && !removes(&cmd, "/"), "{run}");
    }
    assert_eq!(found(&format!("find {many} /x -print")), []);
}
