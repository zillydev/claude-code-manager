//! Codex's picture cases: the sidebar with all three providers' marks, the list narrowed to Codex, a Codex transcript
//! read only with its tool cards, a fork's parent turns above its marker, and a fork whose parent is gone.

use super::Case;
use crate::support::{Seed, TestApp, reveal, settle};
use crate::test_app::lay_out_codex;
use crate::transcript::open;

pub const CASES: [Case; 5] = [
    Case { name: "codex-sidebar", seed: three, setup: listed, shows: &["filter-provider"], sidebar: true },
    Case { name: "codex-filtered", seed: codex, setup: filtered, shows: &["filters-clear"], sidebar: true },
    Case { name: "codex-transcript", seed: codex, setup: |app, _| open(app, "codex-mixed"), shows: &["read-only-banner"], sidebar: false },
    Case { name: "codex-fork", seed: codex, setup: fork, shows: &["fork-marker"], sidebar: false },
    Case { name: "codex-fork-orphan", seed: orphan, setup: |app, _| open(app, "codex-fork"), shows: &["fork-marker"], sidebar: false },
];

fn codex() -> Seed {
    Seed::new().with_codex()
}

/// The Codex sessions beside one Claude session and the Antigravity ones, so each provider's mark shows in the first rows.
fn three() -> Seed {
    Seed::new().copy(|root, ids| {
        lay_out_codex(root, ids);
        let keep = ids["inbox/discovery"].clone();
        let mut files = Vec::new();
        collect_jsonl(&root.join("claude/projects"), &mut files);
        for f in files.into_iter().filter(|f| !f.to_string_lossy().contains(&keep)) {
            std::fs::remove_file(&f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        }
    })
}

fn collect_jsonl(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            collect_jsonl(&path, out);
        } else if path.extension().is_some_and(|x| x == "jsonl") {
            out.push(path);
        }
    }
}

/// The Codex sessions with the fork's parent's rollout gone.
fn orphan() -> Seed {
    Seed::new().copy(|root, ids| {
        lay_out_codex(root, ids);
        let parent = ids["codex-parent"].clone();
        let day = root.join("codex/sessions/2026/12/07");
        for e in std::fs::read_dir(&day).unwrap_or_else(|e| panic!("{e}")).flatten() {
            if e.file_name().to_string_lossy().contains(&parent) {
                std::fs::remove_file(e.path()).unwrap_or_else(|e| panic!("{e}"));
            }
        }
    })
}

/// The list as discovery left it.
fn listed(app: &mut TestApp, _: (f32, f32)) {
    settle(&mut app.rt);
}

fn filtered(app: &mut TestApp, _: (f32, f32)) {
    crate::session_filters::pick_provider(&mut app.rt, "Codex");
    settle(&mut app.rt);
}

/// The fork open at the marker under its parent's turns.
fn fork(app: &mut TestApp, _: (f32, f32)) {
    open(app, "codex-fork");
    reveal(&mut app.rt, "fork-marker");
    settle(&mut app.rt);
}
