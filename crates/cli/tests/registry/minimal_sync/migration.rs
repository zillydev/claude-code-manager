use super::*;
use claude_code_manager_core::registry::testkit;
use std::os::unix::fs::symlink;

const CLAUDE: (&str, &str, &str) = (
    ".claude/settings.json",
    ".claude/settings.json",
    ".claude/ccm-guard.sh",
);
const AGY: (&str, &str, &str) = (
    ".agents/plugins/dev",
    ".agents/plugins/dev/hooks.json",
    ".agents/ccm-guard.sh",
);

impl Sandbox {
    fn with_workspace_hooks() -> Self {
        let s = Self::minimal(false);
        for (owned, registration, script) in [CLAUDE, AGY] {
            let path = s.cwd.join(registration);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let script = s.cwd.join(script);
            fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
            let command = format!("/bin/sh '{}' 2>/dev/null || echo deny", script.display());
            let hooks = json!({"PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":command}]}]});
            let doc = if owned == AGY.0 {
                fs::write(
                    s.cwd.join(owned).join("plugin.json"),
                    serde_json::to_vec_pretty(&json!({"name":"dev"})).unwrap(),
                )
                .unwrap();
                json!({"ccm-guards":hooks})
            } else {
                json!({"autoMemoryEnabled":false,"hooks":hooks})
            };
            fs::write(path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        }
        for dir in [".agents/rules", ".claude/rules"] {
            fs::create_dir_all(s.cwd.join(dir)).unwrap();
        }
        testkit::record_outputs(
            &s.cwd,
            &s.delivery_state(),
            &[CLAUDE.0, CLAUDE.2, AGY.0, AGY.2],
        )
        .unwrap();
        s
    }

    fn restore_with_hooks(&self) -> Value {
        let id = self.cwd.file_name().unwrap().to_str().unwrap();
        self.ok(&["workspace", "archive"]);
        let before = self.guidance();
        self.ok(&["space", "sync"]);
        assert_eq!(self.guidance(), before, "skip archived workspaces");
        self.ok(&["workspace", "unarchive", id])["warnings"].clone()
    }

    fn assert_clean(&self) {
        let mut tree = Tree::new();
        collect(&self.cwd, &self.cwd, &mut tree);
        assert_eq!(
            tree.into_keys().collect::<Vec<_>>(),
            [
                ".opencode",
                ".opencode/ccm-guard.sh",
                ".opencode/opencode.json",
                ".opencode/plugins",
                ".opencode/plugins/ccm-guard.js",
                "notes",
                "scratch",
            ]
            .map(PathBuf::from)
        );
        let before = self.guidance();
        self.ok(&["space", "doctor"]);
        self.ok(&["space", "sync"]);
        assert_eq!(before, self.guidance());
    }
}

#[test]
fn sync_and_restore_prune_workspace_hooks_and_empty_parents() {
    for restore in [false, true] {
        let s = Sandbox::with_workspace_hooks();
        let before = s.guidance();
        let issue = s.error(&["space", "doctor"]);
        for text in [CLAUDE.0, AGY.0, CLAUDE.2, AGY.2, "stale generated output"] {
            assert!(issue.contains(text), "{issue}");
        }
        assert_eq!(s.guidance(), before, "doctor must be read-only");
        if restore {
            assert!(s.restore_with_hooks().is_null());
        } else {
            s.ok(&["space", "sync"]);
        }
        s.assert_clean();
    }
}

#[test]
fn edited_registrations_keep_their_scripts_until_resolved() {
    for restore in [false, true] {
        for [(owned, registration, script), other] in [[CLAUDE, AGY], [AGY, CLAUDE]] {
            let s = Sandbox::with_workspace_hooks();
            let path = s.cwd.join(registration);
            let original = fs::read(&path).unwrap();
            let mut edited: Value = serde_json::from_slice(&original).unwrap();
            edited["custom"] = json!(true);
            let bytes = serde_json::to_vec(&edited).unwrap();
            fs::write(&path, &bytes).unwrap();
            let before = s.guidance();
            let issue = s.error(&["space", "doctor"]);
            assert!(
                issue.contains("preserving modified") && issue.contains(owned),
                "{issue}"
            );
            assert_eq!(before, s.guidance());
            let conflict = if restore {
                s.restore_with_hooks().to_string()
            } else {
                s.error(&["space", "sync"])
            };
            assert!(
                conflict.contains("preserving modified")
                    && conflict.contains(owned)
                    && conflict.contains(script),
                "{conflict}"
            );
            assert!(!s.cwd.join(other.0).exists() && !s.cwd.join(other.2).exists());
            let after = s.guidance();
            assert!(s.error(&["space", "sync"]).contains(owned));
            assert_eq!(s.guidance(), after);
            let state: Value =
                serde_json::from_slice(&fs::read(s.delivery_state()).unwrap()).unwrap();
            // Preserved edited hook + script plus OpenCode's three managed workspace files.
            assert_eq!(state.as_object().unwrap().len(), 5);
            assert!(state.get(owned).is_some() && state.get(script).is_some());
            assert_eq!(fs::read(&path).unwrap(), bytes);
            let mut commands = vec![];
            commands_in(&edited, &mut commands);
            assert_eq!(commands.len(), 1);
            assert_eq!(scripts_in(commands[0], &s.root), [s.cwd.join(script)]);
            assert_eq!(
                fs::read(s.cwd.join(script)).unwrap(),
                b"#!/bin/sh\nexit 1\n"
            );
            s.check_scripts();
            if restore {
                fs::write(path, original).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
            s.ok(&["space", "sync"]);
            s.assert_clean();
        }
    }
}

#[test]
fn a_partial_record_never_leaves_a_hook_without_its_script() {
    let s = Sandbox::with_workspace_hooks();
    let state = s.delivery_state();
    let mut owned: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    owned.as_object_mut().unwrap().remove(CLAUDE.0);
    fs::write(&state, owned.to_string()).unwrap();
    assert!(s.error(&["space", "sync"]).contains(CLAUDE.2));
    assert!(s.cwd.join(CLAUDE.0).is_file() && s.cwd.join(CLAUDE.2).is_file());
    fs::remove_file(s.cwd.join(CLAUDE.0)).unwrap();
    s.ok(&["space", "sync"]);
    s.assert_clean();
}

#[test]
fn cleanup_preserves_additions_and_never_prunes_through_links() {
    let s = Sandbox::with_workspace_hooks();
    s.pending_skill();
    let user = [
        ".claude/local",
        ".agents/rules/local",
        ".agents/plugins/dev/local",
    ];
    for path in user {
        fs::write(s.cwd.join(path), "keep").unwrap();
    }
    let link = s.cwd.join(".claude/rules");
    fs::remove_dir(&link).unwrap();
    let outside = s.root.join("outside");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, &link).unwrap();
    s.ok(&["space", "sync"]);
    for path in user {
        assert_eq!(fs::read(s.cwd.join(path)).unwrap(), b"keep");
    }
    assert!(link.is_symlink() && outside.is_dir());
    assert!(s.cwd.join(".agents/skills/example/SKILL.md").is_file());
    for old in [
        CLAUDE.0,
        CLAUDE.2,
        AGY.1,
        AGY.2,
        ".agents/plugins/dev/plugin.json",
    ] {
        assert!(!s.cwd.join(old).exists(), "{old}");
    }
    s.ok(&["space", "doctor"]);
}

#[test]
fn restore_keeps_workspace_hooks_until_the_global_ones_are_in_place() {
    let s = Sandbox::with_workspace_hooks();
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    s.ok(&["workspace", "archive"]);
    let before = s.guidance();
    let config = s.root.join(".gemini/config/hooks.json");
    let original = fs::read(&config).unwrap();
    fs::write(&config, "{").unwrap();
    // Every ordinary command says on stderr that it cannot restore the hooks.
    let out = s
        .cli()
        .args(["workspace", "unarchive", id, "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let restored: Value = serde_json::from_slice(&out.stdout).unwrap();
    let warnings = restored["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let warning = warnings[0].as_str().unwrap();
    for text in [
        "global hooks could not be synced",
        "left unchanged",
        "hooks.json",
        "ccm space sync",
    ] {
        assert!(warning.contains(text), "{warning}");
    }
    assert!(restored["archived_at"].is_null());
    assert_eq!(
        s.guidance(),
        before,
        "the workspace's own hooks still guard it"
    );
    fs::write(&config, original).unwrap();
    s.ok(&["space", "sync"]);
    s.assert_clean();
}
