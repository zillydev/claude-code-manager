//! Makes workspaces, with a first checkout or without, each published only once it is whole.
use super::{
    mutate::copy_template,
    open::{add, component, prepare},
    space::directory,
    Registry, RegistryStore, Workspace,
};
use anyhow::{ensure, Context, Result};
use chrono::Utc;
use uuid::Uuid;

/// The workspace to make.
#[derive(Clone, Copy, Debug, Default)]
pub struct NewWorkspace<'a> {
    pub space: &'a str,
    /// Linked and opened as its first checkout. The knowledge base is only opened.
    pub repo: Option<&'a str>,
    pub name: &'a str,
    pub aliases: &'a [String],
    pub kind: Option<&'a str>,
    /// Makes an automation, whose type the harness names.
    pub automation: bool,
    /// The asker's own id for this creation: asked again under it, the workspace already made is the answer.
    pub creation: Option<Uuid>,
}

impl Registry {
    /// The active workspace an earlier ask for `new` made.
    fn made_by(&self, new: &NewWorkspace<'_>) -> Option<(Uuid, Workspace)> {
        let creation = Some(new.creation?);
        self.workspaces
            .iter()
            .find(|(_, w)| {
                w.creation == creation && w.space == new.space && w.archived_at.is_none()
            })
            .map(|(id, w)| (*id, w.clone()))
    }
}

impl RegistryStore {
    pub fn create(&self, space: &str, name: &str, values: &[String]) -> Result<(Uuid, Workspace)> {
        self.create_kind(space, name, values, None)
    }

    pub fn create_kind(
        &self,
        space: &str,
        name: &str,
        values: &[String],
        kind: Option<&str>,
    ) -> Result<(Uuid, Workspace)> {
        self.create_new(&NewWorkspace {
            space,
            name,
            aliases: values,
            kind,
            ..NewWorkspace::default()
        })
    }

    pub(super) fn build(
        reg: &Registry,
        rollback: &mut super::file::Rollback,
        new: &NewWorkspace<'_>,
        creation: &super::automation::Creation,
    ) -> Result<(Uuid, Workspace)> {
        let space = new.space;
        let s = reg
            .spaces
            .get(space)
            .with_context(|| format!("unknown space {space:?}"))?;
        let kind = s.kind(&creation.kind)?;
        let (name, aliases) = reg.new_labels(space, new.name, new.aliases)?;
        let id = Uuid::now_v7();
        let base = s.root.join("w");
        directory(&base)?;
        let path = base.join(id.to_string());
        rollback.create(&path)?;
        let template = s.kind_dir(&kind.key).join("template");
        copy_template(&template, &path, &name)?;
        let w = Workspace {
            former_paths: Vec::new(),
            kind: kind.key.clone(),
            space: space.into(),
            path,
            name,
            aliases,
            created_at: Utc::now(),
            archived_at: None,
            linked_repo: creation.linked,
            repos: vec![],
            landed_repos: vec![],
            creation: new.creation,
        };
        creation.prepare(&w)?;
        Ok((id, w))
    }

    pub fn create_with_repo(&self, key: &str, query: &str) -> Result<(Uuid, Workspace)> {
        self.create_kind_with_repo(key, query, None)
    }

    pub fn create_kind_with_repo(
        &self,
        key: &str,
        query: &str,
        kind: Option<&str>,
    ) -> Result<(Uuid, Workspace)> {
        self.create_named_with_repo(key, query, "", &[], kind)
    }

    /// Open and link the first checkout. Ordinary workspaces can also open the kb unlinked.
    pub fn create_named_with_repo(
        &self,
        key: &str,
        query: &str,
        name: &str,
        aliases: &[String],
        kind: Option<&str>,
    ) -> Result<(Uuid, Workspace)> {
        self.create_new(&NewWorkspace {
            space: key,
            repo: Some(query),
            name,
            aliases,
            kind,
            ..NewWorkspace::default()
        })
    }

    pub fn create_new(&self, new: &NewWorkspace<'_>) -> Result<(Uuid, Workspace)> {
        let (id, w) = self.create_once(new)?;
        // The type can be switched before a creation is asked for again.
        match new.kind {
            Some(kind) if kind != w.kind => Ok((id, self.set_kind(id, kind)?.0)),
            _ => Ok((id, w)),
        }
    }

    fn create_once(&self, new: &NewWorkspace<'_>) -> Result<(Uuid, Workspace)> {
        let &NewWorkspace {
            space: key,
            repo: query,
            name,
            aliases,
            kind,
            automation: init,
            creation: _,
        } = new;
        let snapshot = self.load()?;
        if let Some(made) = snapshot.made_by(new) {
            return Ok(made);
        }
        snapshot.new_labels(key, name, aliases)?;
        let space = snapshot.spaces.get(key).context("unknown space")?;
        if let Some(kind) = kind {
            space.kind(kind)?;
        }
        let repo = query.map(|q| self.repo_id(key, q)).transpose()?;
        // A clone or fetch must not hold the harness lock needed for every workspace.
        let prepared = if let Some(repo) = repo {
            space.creation(key, kind, Some(repo), init)?;
            let main = space.repo_path(repo);
            let _lock = space.lock_repos([repo])?;
            let reg = self.load()?;
            let sha = prepare(&main, reg.repos.get(&repo).context("unknown repo")?)?;
            Some((repo, main, sha))
        } else {
            None
        };
        let _locks = space.lock_repos(repo.into_iter().chain([space.harness]))?;
        let reg = self.load()?;
        // Creations of a space take turns on its harness, so one asked for twice at once is found here.
        if let Some(made) = reg.made_by(new) {
            return Ok(made);
        }
        let current = reg.spaces.get(key).context("unknown space")?;
        ensure!(
            current.harness == space.harness,
            "space changed during creation"
        );
        let creation = current.creation(key, kind, repo, init)?;
        let mut rollback = super::file::Rollback::default();
        let result = (|| {
            let (id, mut w) = Self::build(&reg, &mut rollback, new, &creation)?;
            if let Some((repo, main, sha)) = prepared {
                let r = reg.repos.get(&repo).context("unknown repo")?;
                let dir = current.checkout_dir(repo, r);
                component(dir)?;
                let opened = add(&main, &w, &w.path, repo, dir, id.to_string(), sha)?;
                rollback.first_checkout(main, opened);
                w.link(repo, dir);
            }
            rollback.delivery = Some(self.state(id));
            self.deliver(id, &w, current)?;
            self.update(|latest, _| {
                ensure!(
                    latest
                        .spaces
                        .get(key)
                        .is_some_and(|s| s.harness == space.harness)
                        && repo.is_none_or(|id| latest
                            .repos
                            .get(&id)
                            .is_some_and(|r| r.archived_at.is_none())),
                    "space or repo changed during checkout"
                );
                latest.new_labels(key, name, aliases)?;
                if creation.automation {
                    self.automations().draft(id)?;
                }
                latest.workspaces.insert(id, w.clone());
                Ok((id, w))
            })
        })();
        if result.is_ok() {
            rollback.commit();
        }
        if let Err(e) = rollback.remove() {
            return result.context(format!("rollback failed: {e:#}"));
        }
        result
    }
}
