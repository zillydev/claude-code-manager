use super::{repo_rules, Outputs, RegistryStore, Workspace};
use anyhow::Result;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

fn render(source: &Path, text: &str) -> String {
    let normalized = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut header = String::from("---\ntrigger: always_on\n");
    let mut body = normalized.as_str();
    if let Some(rest) = body.strip_prefix("---\n") {
        let mut skip = false;
        let mut fields = String::new();
        let mut offset = 0;
        for line in rest.split_inclusive('\n') {
            offset += line.len();
            if matches!(line.trim_end(), "---" | "...") {
                header.push_str(&fields);
                body = &rest[offset..];
                break;
            }
            if !line.starts_with(char::is_whitespace) {
                skip = line
                    .split_once(':')
                    .is_some_and(|(key, _)| key.trim().trim_matches(['\'', '"']) == "trigger");
            }
            if !skip {
                fields.push_str(line);
            }
        }
    }
    let name = source.display();
    format!("{header}---\nSource: `{name}`. The source wins if this copy differs.\n\n{body}")
}

pub(super) fn copies(out: &mut Outputs<'_>, w: &Workspace, files: BTreeMap<String, PathBuf>) {
    for (dir, file) in files {
        let target = format!(".agents/rules/{dir}.md");
        let text = (|| {
            let source = file.strip_prefix(&w.path)?;
            let text = fs::read_to_string(&file)?;
            Ok(render(source, &text))
        })();
        out.copy_text(Path::new(&target), text);
    }
}

impl RegistryStore {
    pub fn refresh_repo_rules(&self, id: Uuid, w: &Workspace) -> Result<()> {
        if w.archived_at.is_some()
            || (!w.path.join("worktrees").exists() && !w.path.join(".agents/rules").exists())
        {
            return Ok(());
        }
        let files = repo_rules(w)?;
        Outputs::apply_rules(&w.path, &self.state(id), |out| {
            copies(out, w, files);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merges_metadata_without_changing_the_source_or_retaining_a_manual_trigger() {
        let source = Path::new("worktrees/example/AGENTS.md");
        let rendered = render(
            source,
            "---\r\ndescription: Keep\r\ntrigger: manual\r\nother: true\r\n---\r\n# Title",
        );
        assert_eq!(rendered,"---\ntrigger: always_on\ndescription: Keep\nother: true\n---\nSource: `worktrees/example/AGENTS.md`. The source wins if this copy differs.\n\n# Title");
    }

    #[test]
    fn sync_exchanges_owned_links_for_copies_and_preserves_unmanaged_links() {
        use crate::registry::testkit;
        let tmp = tempfile::tempdir().unwrap();
        let store = RegistryStore::new(tmp.path().join("config"));
        let space = testkit::space(&store, "dev", &tmp.path().join("dev")).unwrap();
        let main = space.repo_path(space.harness);
        let git = |args: &[&str]| super::super::git::git(&main, args).unwrap();
        git(&["init", "-b", "main"]);
        fs::write(
            main.join("space.toml"),
            "clone='x'\ngithub_account='test'\n[kinds.sample]\ntitle='Samples'\ndefault=true",
        )
        .unwrap();
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-m",
            "seed",
        ]);
        let (id, w) = store.create("dev", "demo", &[]).unwrap();
        let source = w.path.join("worktrees/repo/AGENTS.md");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "instructions").unwrap();
        let owned = ".agents/rules/repo.md";
        Outputs::apply_rules(&w.path, &store.state(id), |out| {
            out.link(owned, "../../worktrees/repo/AGENTS.md");
        })
        .unwrap();
        let mine = w.path.join(".agents/rules/mine.md");
        std::os::unix::fs::symlink("../../worktrees/repo/AGENTS.md", &mine).unwrap();
        assert!(w.path.join(owned).is_symlink());
        store.sync(Some("dev")).unwrap();
        assert!(!w.path.join(owned).is_symlink());
        assert!(fs::read_to_string(w.path.join(owned))
            .unwrap()
            .contains("trigger: always_on"));
        assert!(mine.is_symlink());
    }
}
