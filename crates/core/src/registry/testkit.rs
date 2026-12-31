//! A local space with an empty harness for consumers that do not exercise git.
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
            harness,
            kb: None,
        };
        fs::create_dir_all(space.repo_path(harness))?;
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
