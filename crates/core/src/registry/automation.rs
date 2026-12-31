use super::{NewWorkspace, Registry, RegistryStore, Space, Workspace};
use crate::automations::store::Store;
use anyhow::{ensure, Context, Result};
use std::fs;
use uuid::Uuid;

const AGENTS: &str = "\
## Goal

<!-- what each run does and why, and which results need the user -->

## Schedule & script

<!-- when it runs and why then, each policy that differs from the default and why, and what the script does -->

## State

<!-- what each file in `state/` holds, and what the next run does without it -->

## Links

<!-- the repo or service it works on, related workspaces, todos, and kb notes -->
";

impl Registry {
    pub(crate) fn admit_workspace(&self, id: Uuid) -> Result<()> {
        let w = self.workspaces.get(&id).context("unknown workspace")?;
        ensure!(
            w.archived_at.is_none(),
            "{} is archived. Run ccm workspace unarchive {id} then use --cwd {}",
            w.path.display(),
            w.path.display()
        );
        Ok(())
    }
}

impl RegistryStore {
    pub fn automations(&self) -> Store {
        Store::new(&self.dir)
    }

    pub fn init_automation(
        &self,
        key: &str,
        name: &str,
        repo: Option<&str>,
    ) -> Result<(Uuid, Workspace)> {
        self.create_new(&NewWorkspace {
            space: key,
            repo,
            name,
            automation: true,
            ..NewWorkspace::default()
        })
    }
}

impl Space {
    pub(super) fn creation(&self, repo: Option<Uuid>, automation: bool) -> Result<Creation> {
        let linked = repo.filter(|&r| Some(r) != self.kb);
        ensure!(
            !automation || repo == linked,
            "an automation cannot link to the knowledge base"
        );
        Ok(Creation { linked, automation })
    }
}

pub(super) struct Creation {
    pub linked: Option<Uuid>,
    pub automation: bool,
}

impl Creation {
    /// Fills the new, empty folder of `w`.
    pub fn prepare(&self, w: &Workspace) -> Result<()> {
        let dirs = if self.automation {
            ["state", "scratch"]
        } else {
            ["notes", "scratch"]
        };
        for dir in dirs {
            fs::create_dir(w.path.join(dir))?;
        }
        if self.automation {
            fs::write(w.path.join("AGENTS.md"), AGENTS)?;
            fs::write(w.path.join("run.sh"), "#!/bin/sh\nset -eu\ndate -u\n")?;
            let config = "command = [\"sh\", \"run.sh\"]\n";
            fs::write(w.path.join("automation.toml"), config)?;
        }
        Ok(())
    }
}
