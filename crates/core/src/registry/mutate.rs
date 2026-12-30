use super::{aliases, label, Registry, RegistryStore, Workspace};
use crate::session::summary::truncate_title;
use anyhow::{ensure, Context, Result};
use chrono::Local;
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
