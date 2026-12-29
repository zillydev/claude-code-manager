//! A local space with a template for consumers that do not exercise git.
#[cfg(feature = "testkit")]
pub use super::sync::managed::record_outputs;
use super::*;
use std::{fs, path::Path};

pub fn space(store: &RegistryStore, name: &str, root: &Path) -> Result<Space> {
    store.update(|reg, _| {
        fs::create_dir_all(root)?;
        let harness = Uuid::now_v7();
        let space = Space {
            root: root.canonicalize()?,
            kinds: vec![
                WorkspaceKind {
                    key: "sample".into(),
                    settings: KindSettings {
                        title: "Samples".into(),
                        default: true,
                        by_repo: true,
                        archive_needs: None,
                    },
                },
                WorkspaceKind {
                    key: "review".into(),
                    settings: KindSettings {
                        title: "Reviews".into(),
                        default: false,
                        by_repo: false,
                        archive_needs: Some("Result".into()),
                    },
                },
            ],
            harness,
            kb: None,
        };
        let template = space.repo_path(harness).join("kinds/sample/template");
        fs::create_dir_all(&template)?;
        fs::write(template.join("AGENTS.md"), "{{NAME}} {{DATE}}")?;
        let review = space.kind_dir("review").join("template");
        fs::create_dir_all(&review)?;
        fs::write(review.join("AGENTS.md"), "## Result\n<!-- waiting -->")?;
        fs::write(review.join("title"), "{{NAME}}")?;
        reg.repos.insert(
            harness,
            Repo {
                space: name.into(),
                name: format!("{name}-harness"),
                aliases: vec![],
                url: "local.git".into(),
                github_id: None,
                created_at: Utc::now(),
                archived_at: None,
            },
        );
        reg.spaces.insert(name.into(), space.clone());
        Ok(space)
    })
}
