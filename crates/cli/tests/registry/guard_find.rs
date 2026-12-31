use super::*;

#[test]
fn a_write_to_what_find_comes_to_is_refused_in_and_above_a_main_copy_or_store() {
    let s = guarded();
    let (main, space) = (s.main_copy(), s.root.join("dev"));
    let (main, space, root) = (main.display(), space.display(), s.root.display());
    for client in CLIENTS {
        for (cmd, why) in [
            (
                format!("find {main} -name '*.md' -exec sed -i '' s/a/b/ {{}} +"),
                "ccm repo add kit",
            ),
            (format!("find {main} -exec touch {{}} \\;"), "main copy"),
            (format!("find {main} -execdir touch a \\;"), "main copy"),
            (
                format!("find {space} -exec sh -c 'touch \"$1\"' _ {{}} \\;"),
                "This would change the main copy of kit",
            ),
            (format!("find {main} | xargs chmod +x"), "ccm repo add kit"),
            (
                format!("find {space} -name '*.pyc' -print0 | xargs -0 rm"),
                "This would remove the main copy of kit",
            ),
            (
                format!("find {root}/config -type f | xargs -I% rm %"),
                "registry.json",
            ),
            (
                format!("find -f scratch -f {space} -- -delete"),
                "main copy of kit",
            ),
            (format!("find -- {space} -delete"), "main copy of kit"),
        ] {
            s.refuse(client, input(client, &s.cwd, &cmd), why);
        }
    }
    let beside = format!("{space}/repos/notes");
    fs::write(&beside, "").unwrap();
    let id = s.main_copy();
    let id = id.file_name().unwrap().to_str().unwrap();
    for cmd in [
        format!("find {beside} -execdir touch {id}/a \\;"),
        format!("find {beside} -exec touch {{}}/../{id}/a \\;"),
        format!("find {main}/space.toml -execdir touch a \\;"),
    ] {
        s.refuse("claude", input("claude", &s.cwd, &cmd), "ccm repo add kit");
    }
    for cmd in [
        format!("find {beside} -execdir touch a \\;"),
        format!("find {main} -type f -exec cp {{}} /tmp \\;"),
        format!("find {main} -type f | xargs grep -l rm"),
        format!("find {main} -exec sh -c 'cat \"$1\" >> scratch/all' _ {{}} \\;"),
        "find . -name '*.sh' -exec chmod +x {} +".into(),
        "find . -name '*.pyc' | xargs rm -f".into(),
        "find worktrees -name .git -execdir git pull \\;".into(),
    ] {
        s.allow(&cmd);
    }
}

#[test]
fn a_find_that_follows_links_is_refused_when_one_leads_to_a_main_copy_or_store() {
    let s = guarded();
    let (space, store) = (s.root.join("dev"), s.root.join("config/automations"));
    fs::create_dir_all(&store).unwrap();
    let dir = |name: &str| {
        let dir = s.cwd.join("scratch").join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    };
    symlink(s.main_copy(), dir("main/deep").join("link")).unwrap();
    symlink(&space, dir("above").join("link")).unwrap();
    symlink(&store, dir("store").join("link")).unwrap();
    symlink(dir("main"), dir("hop").join("link")).unwrap();
    symlink(dir("plain"), dir("safe").join("link")).unwrap();
    symlink(dir("safe"), dir("safe").join("loop")).unwrap();
    symlink(&space, s.cwd.join("scratch/direct")).unwrap();
    for (name, why) in [
        ("main", "ccm repo add kit"),
        ("above", "main copy of kit"),
        ("store", "ccm automation"),
        ("hop", "ccm repo add kit"),
        ("m*", "ccm repo add kit"),
        ("s*e", "ccm automation"),
        ("direct", "main copy of kit"),
    ] {
        for cmd in [
            format!("find -L scratch/{name} -name '*.md' -exec rm {{}} +"),
            format!("find -L scratch/{name} -exec touch {{}} +"),
            format!("find scratch/{name} -follow -type f | xargs rm"),
        ] {
            s.refuse("claude", input("claude", &s.cwd, &cmd), why);
        }
    }
    s.refuse(
        "claude",
        input("claude", &s.cwd, "find -H scratch/direct -delete"),
        "main copy of kit",
    );
    for cmd in [
        "find scratch/main -delete",
        "find -H scratch/main -delete",
        "find scratch/direct -delete",
        "find -L scratch/safe -exec rm {} +",
        "find -L scratch/main -type f -exec cat {} +",
    ] {
        s.allow(cmd);
    }
}
