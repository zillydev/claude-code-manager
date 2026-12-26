use super::{aliases, label, space::directory, Registry, RegistryStore, Workspace};
use crate::session::summary::truncate_title;
use anyhow::{ensure, Context, Result};
use chrono::{Local, Utc};
use std::{fmt, fs, path::Path};
use uuid::Uuid;

pub enum Edit<'a> {
    Rename(&'a str),
    AddAliases(&'a [String]),
    RemoveAliases(&'a [String]),
}

#[derive(Debug)]
pub struct AliasConflict {
    pub alias: String,
    pub owner: Uuid,
    pub name: String,
}

impl fmt::Display for AliasConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "alias {:?} already in use by workspace {} {:?}",
            self.alias, self.owner, self.name
        )
    }
}

impl std::error::Error for AliasConflict {}

impl Registry {
    fn check_label(&self, id: Uuid, space: &str, value: &str, is_alias: bool) -> Result<()> {
        let key = value.to_lowercase();
        for (owner, w) in &self.workspaces {
            if *owner != id
                && space == w.space
                && ((is_alias && w.name.to_lowercase() == key)
                    || w.aliases.iter().any(|a| a.to_lowercase() == key))
            {
                return Err(AliasConflict {
                    alias: value.into(),
                    owner: *owner,
                    name: w.name.clone(),
                }
                .into());
            }
        }
        Ok(())
    }

    /// The name and aliases a new workspace of `space` takes, none of them another's.
    pub(super) fn new_labels(
        &self,
        space: &str,
        name: &str,
        values: &[String],
    ) -> Result<(String, Vec<String>)> {
        let name = label(name, true)?;
        let aliases = aliases(values)?;
        let unmade = Uuid::nil();
        self.check_label(unmade, space, name, false)?;
        for alias in &aliases {
            ensure!(
                alias.to_lowercase() != name.to_lowercase(),
                "alias {alias:?} is the workspace name"
            );
            self.check_label(unmade, space, alias, true)?;
        }
        Ok((name.to_owned(), aliases))
    }

    fn rename(&mut self, id: Uuid, name: &str) -> Result<Workspace> {
        let w = self.workspaces.get(&id).context("unknown workspace")?;
        let name = label(name, false)?;
        self.check_label(id, &w.space, name, false)?;
        let key = name.to_lowercase();
        let keep = !w.name.is_empty()
            && w.name.to_lowercase() != key
            && self.check_label(id, &w.space, &w.name, true).is_ok();
        let w = self.workspaces.get_mut(&id).context("unknown workspace")?;
        w.aliases.retain(|a| a.to_lowercase() != key);
        let old = std::mem::replace(&mut w.name, name.into());
        if keep {
            w.aliases.push(old);
        }
        Ok(w.clone())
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
        let snapshot = self.load()?;
        let s = snapshot.spaces.get(space).context("unknown space")?;
        let _locks = s.lock_repos([s.harness])?;
        self.update(|reg, rollback| {
            let (id, w) = Self::build(reg, rollback, space, name, values, kind, None)?;
            rollback.delivery = Some(self.state(id));
            self.deliver(id, &w, &reg.spaces[&w.space])?;
            reg.workspaces.insert(id, w.clone());
            Ok((id, w))
        })
    }

    pub(super) fn build(
        reg: &Registry,
        rollback: &mut super::file::Rollback,
        space: &str,
        name: &str,
        values: &[String],
        kind: Option<&str>,
        repo: Option<Uuid>,
    ) -> Result<(Uuid, Workspace)> {
        let s = reg
            .spaces
            .get(space)
            .with_context(|| format!("unknown space {space:?}"))?;
        let repo = repo.filter(|id| Some(*id) != s.kb);
        let kind = s.select_kind(kind, repo.is_some())?;
        let (name, aliases) = reg.new_labels(space, name, values)?;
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
            linked_repo: repo.filter(|_| kind.settings.by_repo),
            repos: vec![],
        };
        Ok((id, w))
    }

    pub fn edit(&self, id: Uuid, edit: Edit<'_>) -> Result<Workspace> {
        self.update(|reg, _| {
            let mut w = reg
                .workspaces
                .get(&id)
                .context("unknown workspace")?
                .clone();
            match edit {
                Edit::Rename(name) => return reg.rename(id, name),
                Edit::AddAliases(values) => {
                    for alias in aliases(values)? {
                        reg.check_label(id, &w.space, &alias, true)?;
                        ensure!(
                            alias.to_lowercase() != w.name.to_lowercase(),
                            "alias {alias:?} is the workspace name"
                        );
                        w.aliases.push(alias);
                    }
                    w.aliases = aliases(&w.aliases)?;
                }
                Edit::RemoveAliases(values) => {
                    for value in aliases(values)? {
                        let len = w.aliases.len();
                        w.aliases
                            .retain(|a| a.to_lowercase() != value.to_lowercase());
                        ensure!(w.aliases.len() != len, "alias {value:?} not found");
                    }
                }
            }
            reg.workspaces.insert(id, w.clone());
            Ok(w)
        })
    }

    pub fn name_untitled(&self, cwd: &Path, title: &str) -> Result<Option<(Uuid, Workspace)>> {
        let name = truncate_title(
            title
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect(),
        );
        let Ok(path) = cwd.canonicalize() else {
            return Ok(None);
        };
        if name.is_empty() {
            return Ok(None);
        }
        self.update_if(|reg, _| {
            let Some((id, _)) = reg
                .containing(&path)
                .filter(|(_, w)| w.name.is_empty() && w.archived_at.is_none())
            else {
                return Ok((None, false));
            };
            Ok((Some((id, reg.rename(id, &name)?)), true))
        })
    }
}

pub(super) fn copy_template(src: &Path, dst: &Path, name: &str) -> Result<()> {
    ensure!(
        src.canonicalize()
            .with_context(|| format!("reading {}", src.display()))?
            == src,
        "expected a real template directory"
    );
    copy(src, dst, name, &Local::now().date_naive().to_string())
}

fn copy(src: &Path, dst: &Path, name: &str, date: &str) -> Result<()> {
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let out = dst.join(entry.file_name());
        let ty = entry.file_type()?;
        if ty.is_dir() {
            fs::create_dir(&out)?;
            copy(&path, &out, name, date)?;
        } else {
            ensure!(
                ty.is_file(),
                "unsupported template entry {}",
                path.display()
            );
            let bytes = fs::read(&path)?;
            if let Some(text) = std::str::from_utf8(&bytes)
                .ok()
                .filter(|s| !s.contains('\0'))
            {
                fs::write(
                    &out,
                    text.replace("{{DATE}}", date).replace("{{NAME}}", name),
                )?;
            } else {
                fs::write(&out, bytes)?
            }
            fs::set_permissions(out, entry.metadata()?.permissions())?;
        }
    }
    Ok(())
}
