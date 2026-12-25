use super::*;

const LAND: [&str; 5] = ["repo", "land", "topic", "-m", "ship"];
const REMOVALS: [&[&str]; 3] = [&["workspace", "archive"], &["repo", "rm", "topic"], &LAND];
/// The first git call after a checkout and its record left the workspace, before any file is deleted.
const MOVED: &str = "status --ignore-submodules=all";

/// Every folder holding a removed checkout.
fn leftovers(s: &Sandbox) -> Vec<PathBuf> {
    let list = |dir: PathBuf| fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    list(s.root.join("dev/repos"))
        .filter(|p| p.extension().is_some_and(|e| e == "removing"))
        .flat_map(list)
        .collect()
}

fn doctor(s: &Sandbox) -> bool {
    s.error(&["space", "doctor"])
        .contains("unfinished checkout removal")
}

pub(super) fn shell(s: &Sandbox, command: &str) {
    let out = s.command("/bin/sh").args(["-c", command]).output().unwrap();
    assert!(out.status.success(), "{command}: {out:?}");
}

/// Puts git's record back where the moved checkout still points.
fn reattach(slot: &Path) {
    let pointer = fs::read_to_string(slot.join("checkout/.git")).unwrap();
    let record = Path::new(pointer.trim().strip_prefix("gitdir: ").unwrap());
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::rename(slot.join("record"), record).unwrap();
}

fn killed_removal_finishes_on_retry(state: &str) {
    for args in REMOVALS {
        let s = Sandbox::repos();
        let work = s.open("topic");
        let main = s.main("app");
        s.commit(&work, ".gitignore", "out\n");
        fs::create_dir(work.join("out")).unwrap();
        fs::write(work.join("out/built"), "build output").unwrap();
        s.interrupt(args, MOVED);
        assert!(!work.exists(), "{args:?}");
        assert!(doctor(&s));
        let slot = leftovers(&s).remove(0);
        match state {
            "partial" => {
                fs::rename(slot.join("checkout"), slot.join("trash")).unwrap();
                for file in ["file", ".gitignore", ".git"] {
                    fs::remove_file(slot.join("trash").join(file)).unwrap();
                }
            }
            "attached" => reattach(&slot),
            "emptied" => fs::remove_dir_all(slot.join("checkout")).unwrap(),
            _ => (),
        }
        fs::write(slot.parent().unwrap().join(".DS_Store"), "finder").unwrap();
        s.ok(args);
        assert!(leftovers(&s).is_empty(), "{args:?} {state}");
        assert!(!doctor(&s), "{args:?} {state}");
        assert_eq!(s.git(&main, &["worktree", "list"]).lines().count(), 1);
        let left = s.git(&main, &["branch", "--list", "*-topic"]);
        assert_eq!(left.is_empty(), args == LAND, "{args:?} {state}: {left}");
    }
}

#[test]
fn a_removal_killed_before_deleting_finishes_on_retry() {
    killed_removal_finishes_on_retry("whole");
}

#[test]
fn a_removal_killed_while_deleting_files_finishes_on_retry() {
    killed_removal_finishes_on_retry("partial");
}

#[test]
fn a_removal_killed_before_its_record_moved_finishes_on_retry() {
    killed_removal_finishes_on_retry("attached");
}

#[test]
fn a_removal_killed_before_deleting_its_record_finishes_on_retry() {
    killed_removal_finishes_on_retry("emptied");
}

#[test]
fn work_written_during_an_interrupted_removal_is_kept_without_blocking_the_repo() {
    for (name, staged) in [("new.txt", false), (".env", false), ("new.txt", true)] {
        let mut s = Sandbox::repos();
        let work = s.open("topic");
        s.commit(&work, ".gitignore", ".env\n");
        s.git(&work, &["branch", "-m", "mine"]);
        s.interrupt(REMOVALS[1], MOVED);
        let slot = leftovers(&s).remove(0);
        let new = slot.join("checkout").join(name);
        fs::write(&new, "work").unwrap();
        if staged {
            // Killed between the two moves, git still finds the record from the moved folder.
            reattach(&slot);
            s.git(&slot.join("checkout"), &["add", name]);
        }
        let warnings = s.ok(REMOVALS[1])["warnings"].to_string();
        assert!(warnings.contains(name), "{warnings}");
        let first = s.cwd.clone();
        s.ok(&["workspace", "archive"]);
        assert!(s.error(&["workspace", "archive"]).contains(name));
        // Another workspace's archive has nothing to do with these files.
        s.new_work();
        s.open("topic");
        s.ok(&["repo", "read", "app"]);
        s.ok(&["workspace", "archive"]);
        s.ok(&["workspace", "archive"]);
        assert_eq!(fs::read_to_string(&new).unwrap(), "work");
        assert!(first.is_dir() && doctor(&s));
    }
}

#[test]
fn a_record_pruned_and_reused_after_a_kill_is_left_alone() {
    let s = Sandbox::repos();
    s.open("topic");
    let main = s.main("app");
    s.interrupt(REMOVALS[1], MOVED);
    let slot = leftovers(&s).remove(0);
    fs::remove_dir_all(slot.join("record")).unwrap();
    let (other, away) = (s.root.join("mine/topic"), s.root.join("mine/away"));
    fs::create_dir(s.root.join("mine")).unwrap();
    s.git(
        &main,
        &["worktree", "add", "--detach", other.to_str().unwrap()],
    );
    fs::rename(&other, &away).unwrap();
    let warnings = s.ok(REMOVALS[1])["warnings"].to_string();
    assert!(warnings.contains("Save any files you need"), "{warnings}");
    assert!(slot.join("checkout/file").is_file());
    fs::rename(&away, &other).unwrap();
    assert_eq!(s.git(&other, &["status", "--porcelain"]), "");
}

#[test]
fn finishing_a_removal_never_touches_a_later_checkout_of_the_same_name() {
    let s = Sandbox::repos();
    s.open("topic");
    let main = s.main("app");
    s.interrupt(REMOVALS[1], MOVED);
    let (other, away) = (s.root.join("mine/topic"), s.root.join("mine/away"));
    fs::create_dir(s.root.join("mine")).unwrap();
    s.git(
        &main,
        &["worktree", "add", "--detach", other.to_str().unwrap()],
    );
    fs::write(other.join("staged"), "x").unwrap();
    s.git(&other, &["add", "staged"]);
    // While its folder is away, git's record of it looks as stale as the removed checkout's.
    fs::rename(&other, &away).unwrap();
    s.ok(REMOVALS[1]);
    assert!(leftovers(&s).is_empty());
    fs::rename(&away, &other).unwrap();
    assert_eq!(s.git(&other, &["status", "--porcelain"]), "A  staged");
}

/// macOS lets an immutable file's folder move but not be deleted, as with files another user owns.
#[cfg(target_os = "macos")]
#[test]
fn files_that_cannot_be_deleted_are_reported_and_block_nothing() {
    for args in REMOVALS {
        let mut s = Sandbox::repos();
        let work = s.open("topic");
        s.commit(&work, "file", "landed");
        let flag = |s: &Sandbox, flag: &str, path: &Path| {
            shell(
                s,
                &format!("/usr/bin/chflags -R {flag} '{}'", path.display()),
            );
        };
        flag(&s, "uchg", &work.join("file"));
        let told = if args == REMOVALS[0] {
            s.error(args)
        } else {
            s.ok(args)["warnings"].to_string()
        };
        assert!(told.contains("could not delete"), "{args:?}: {told}");
        assert!(!work.exists() && doctor(&s));
        s.new_work();
        let next = s.open("topic");
        s.ok(&["repo", "read", "app"]);
        s.commit(&next, "next", "work");
        s.ok(&LAND);
        for slot in leftovers(&s) {
            flag(&s, "nouchg", &slot);
        }
        s.open("last");
        assert_eq!(leftovers(&s), Vec::<PathBuf>::new(), "{args:?}");
    }
}

#[test]
fn a_locked_checkout_is_kept_with_the_command_that_unlocks_it() {
    let s = Sandbox::repos();
    let work = s.open("topic");
    s.git(&work, &["worktree", "lock", "."]);
    let error = s.error(&["repo", "rm", "topic"]);
    assert!(work.join("file").is_file());
    shell(&s, error.split_once("Run ").unwrap().1.trim_end());
    s.ok(&["repo", "rm", "topic"]);
    assert!(!work.exists());
}

#[test]
fn a_landing_killed_while_squashing_can_be_retried() {
    for folder in [true, false] {
        let s = Sandbox::repos();
        let work = s.open("topic");
        let main = s.main("app");
        s.commit(&work, "file", "landed");
        s.interrupt(&LAND, "commit -m ship");
        let opening = main.with_added_extension("opening");
        let mut inside = fs::read_dir(&opening).unwrap().map(|e| e.unwrap().path());
        let scratch = inside.find(|p| p.is_dir()).unwrap();
        if !folder {
            fs::remove_dir_all(&scratch).unwrap();
        }
        s.ok(&LAND);
        assert!(!opening.exists() && !work.exists());
        assert_eq!(s.git(&main, &["worktree", "list"]).lines().count(), 1);
    }
}

#[test]
fn a_landed_branch_that_moved_or_is_open_elsewhere_is_kept() {
    for moved in [true, false] {
        let s = Sandbox::repos();
        let work = s.open("topic");
        let main = s.main("app");
        s.commit(&work, "file", "landed");
        s.interrupt(&LAND, "push origin");
        if moved {
            s.commit(&work, "later", "new work");
        }
        let branch = s.git(&work, &["branch", "--show-current"]);
        let tip = s.head(&work);
        s.git(&main, &["worktree", "remove", work.to_str().unwrap()]);
        if !moved {
            let other = s.root.join("elsewhere");
            s.git(
                &main,
                &["worktree", "add", other.to_str().unwrap(), &branch],
            );
        }
        let warnings = s.ok(&LAND)["warnings"].to_string();
        assert!(warnings.contains("kept branch"), "{warnings}");
        assert_eq!(s.git(&main, &["rev-parse", &branch]), tip);
        s.open("other");
    }
}

#[test]
fn an_env_file_added_after_the_push_is_never_advised_to_be_committed() {
    let s = Sandbox::repos();
    let work = s.open("topic");
    s.commit(&work, ".gitignore", ".env\n");
    s.interrupt(&LAND, "push origin");
    fs::write(work.join(".env"), "SECRET=1").unwrap();
    let warnings = s.ok(&LAND)["warnings"].to_string();
    assert!(
        warnings.contains(".env")
            && warnings.contains("ccm repo rm 'topic'")
            && !warnings.contains("commit"),
        "{warnings}"
    );
    fs::remove_file(work.join(".env")).unwrap();
    s.ok(REMOVALS[1]);
    let command = warnings.split_once("'topic' and ").unwrap().1;
    shell(&s, command.split_once('"').unwrap().0);
    s.open("topic");
}
