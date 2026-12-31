use super::*;

#[test]
fn cd_reads_dot_dot_from_the_path_it_came_by() {
    let s = guarded();
    let main = s.main_copy();
    fs::create_dir_all(main.join("docs/deep")).unwrap();
    fs::create_dir_all(s.cwd.join("scratch/a")).unwrap();
    symlink(main.join("docs"), s.cwd.join("scratch/docs")).unwrap();
    symlink(s.cwd.join("scratch"), main.join("docs/out")).unwrap();
    let main = main.display();
    let docs = s.cwd.join("scratch/docs");
    let docs = docs.display();
    for cmd in [
        "cd scratch/docs && cd .. && touch a".to_owned(),
        "cd scratch/docs/deep && cd ../.. && touch a".into(),
        "cd scratch/docs/.. && touch a".into(),
        "pushd scratch/docs; cd ..; touch a".into(),
        "cd scratch/docs && sh -c 'cd .. && touch a'".into(),
        "cd scratch/docs; cd ../a; touch b".into(),
        "cd scratch/docs; cd .; cd ..; touch a".into(),
        // What another scope does to its own folder changes nothing here.
        "cd scratch/docs && (cd -P .) && cd .. && touch a".into(),
        "cd scratch/docs; x=$(cd -P . && pwd); cd ..; touch a".into(),
        "cd scratch/docs; cd -P . | cat; cd ..; touch a".into(),
        "cd scratch/docs; sh -c 'cd -P .'; cd ..; touch a".into(),
        "cd scratch/docs; echo 'cd -P .' | sh; cd ..; touch a".into(),
        "cd scratch/docs; find . -exec sh -c 'cd -P .' \\; ; cd ..; touch a".into(),
        "cd scratch/docs; cd -P . & cd ..; touch a".into(),
        "cd scratch/docs; cd gone || cd ..; touch a".into(),
        "cd scratch/docs; eval 'cd .'; cd ..; touch a".into(),
        format!("cd {main}/docs/out && cd -P .. && touch notes"),
    ] {
        s.allow(&cmd);
    }
    for cmd in [
        format!("cd {main}/docs/out && cd .. && touch a"),
        format!("cd {main}/docs/out && cd ../.. && git add a"),
        format!("cd {main}/docs/out/.. && touch a"),
        "cd scratch/docs && touch ../a".into(),
        "touch scratch/docs/../a".into(),
        "cd -P scratch/docs && cd .. && touch a".into(),
        "cd scratch && cd -P docs && cd .. && touch a".into(),
        "cd scratch/docs && cd -P .. && touch a".into(),
        "env -C scratch/docs sh -c 'cd .. && touch a'".into(),
        "cd scratch/docs/../docs && touch a".into(),
        "cd scratch/docs; eval 'cd -P .'; cd ..; touch a".into(),
        // `env -C` leaves no path to go back by, even to a folder `cd` was in before.
        "cd scratch/docs; cd ../..; env -C scratch/docs sh -c 'cd .. && touch a'".into(),
        "(cd scratch/docs); env -C scratch/docs sh -c 'cd .. && touch a'".into(),
        format!("cd scratch/docs; cd \"$X\"; env -C {docs} sh -c 'cd .. && touch a'"),
        // Only the folder on the disk has this one, which the shell falls back to.
        "cd scratch/docs/../docs/../.git && touch a".into(),
    ] {
        s.refuse("claude", input("claude", &s.cwd, &cmd), "ccm repo add kit");
    }
    // A tool starts in the folder itself, whatever link named it.
    let event = input("claude", &s.cwd.join("scratch/docs"), "cd .. && touch a");
    s.refuse("claude", event, "ccm repo add kit");
    let event = input(
        "claude",
        &s.cwd.join("scratch/docs"),
        "cd deep; cd ../..; touch a",
    );
    s.refuse("claude", event, "ccm repo add kit");
}

#[test]
fn every_link_on_the_way_to_the_config_folder_is_protected() {
    let s = guarded();
    let at = |name: &str| s.root.join(name);
    for dir in ["one", "two", "real", "farm"] {
        fs::create_dir(at(dir)).unwrap();
    }
    fs::rename(at("config"), at("real/config")).unwrap();
    symlink("../real", at("two/real")).unwrap();
    symlink(at("two/real/config"), at("one/hop")).unwrap();
    symlink("one/hop", at("config")).unwrap();
    fs::rename(at("real/config/registry.json"), at("farm/registry")).unwrap();
    symlink(at("farm/registry"), at("two/registry")).unwrap();
    symlink(at("two/registry"), at("real/config/registry.json")).unwrap();
    fs::create_dir(at("real/config/automations")).unwrap();
    for path in [
        "config",
        "one",
        "one/hop",
        "o*",
        "two",
        "two/real",
        "two/registry",
        "real",
        "real/config",
        "farm",
    ] {
        for cmd in [
            format!("rm -rf {}/{path}", s.root.display()),
            format!("mv {}/{path} /tmp/away", s.root.display()),
            format!("find {}/{path} -delete", s.root.display()),
        ] {
            s.refuse("claude", input("claude", &s.cwd, &cmd), "registry.json");
        }
    }
    s.allow(&format!("rm -rf {}/one/other", s.root.display()));
}

#[test]
fn a_relative_config_folder_is_protected_before_it_holds_an_automation() {
    let s = guarded();
    let (work, root) = (s.root.join("work"), s.root.display());
    fs::create_dir_all(work.join("here")).unwrap();
    fs::create_dir(s.root.join("links")).unwrap();
    symlink("../config", s.root.join("links/config")).unwrap();
    symlink("../links", work.join("links")).unwrap();
    for (from, dir) in [
        (&s.root, "config"),
        (&s.root, "./config/"),
        (&s.root, "links/config"),
        (&work, "../config"),
        (&work, "links/config"),
        (&work, "here/../../config"),
        (&s.root.join("config"), "."),
    ] {
        let call = |event: &Value| {
            let mut cmd = s.cli();
            cmd.current_dir(from).env(CONFIG_DIR_VAR, dir);
            cmd.env("CLAUDE_PROJECT_DIR", &s.cwd);
            check(
                cmd.args(["hook", "pre-tool-use", "claude", "--json"]),
                event,
            )
        };
        for (event, why) in [
            (
                edit(
                    "claude",
                    &s.cwd,
                    &s.root.join("config/automations/a/automation.toml"),
                ),
                "ccm automation",
            ),
            (
                edit("claude", &s.cwd, &s.root.join("config/todos.json")),
                "ccm todo",
            ),
            (
                input(
                    "claude",
                    &s.cwd,
                    &format!("mkdir -p {root}/config/automations"),
                ),
                "ccm automation",
            ),
            (
                input("claude", &s.cwd, &format!("rm -rf {root}/config")),
                "registry.json",
            ),
        ] {
            let refusal = reason("claude", call(&event));
            assert!(
                refusal.contains(why),
                "{from:?} {dir}: {refusal} lacks {why}"
            );
        }
        if dir.contains("links") {
            let event = input("claude", &s.cwd, &format!("rm -rf {root}/links"));
            assert!(reason("claude", call(&event)).contains("registry.json"));
        }
    }
}
