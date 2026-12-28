use super::{RegistryStore, Workspace};
use anyhow::{ensure, Context, Result};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

struct Section<'a> {
    title: &'a str,
    text: &'a str,
    body: &'a str,
}

fn sections(doc: &str) -> Vec<Section<'_>> {
    let mut headings = Parser::new(doc)
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H1 | HeadingLevel::H2,
                ..
            }) => Some(range.start),
            _ => None,
        })
        .chain([doc.len()])
        .peekable();
    let mut sections = vec![];
    while let Some(start) = headings.next() {
        let Some(&end) = headings.peek() else { break };
        let text = &doc[start..end];
        let (heading, body) = text.split_once('\n').unwrap_or((text, ""));
        if let Some(title) = heading.strip_prefix("##") {
            sections.push(Section {
                title: title.trim().trim_end_matches('#').trim_end(),
                text,
                body,
            });
        }
    }
    sections
}

fn append_sections(original: &str, template: &str) -> String {
    let mut titles = sections(original)
        .into_iter()
        .map(|s| s.title)
        .collect::<HashSet<_>>();
    let mut out = original.to_owned();
    for section in sections(template) {
        if titles.insert(section.title) {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str(section.text);
        }
    }
    out
}

fn has_text(mut body: &str) -> bool {
    loop {
        let trimmed = body.trim_start();
        let Some(comment) = trimmed.strip_prefix("<!--") else {
            return !trimmed.is_empty();
        };
        let Some((_, rest)) = comment.split_once("-->") else {
            return false;
        };
        body = rest;
    }
}

pub(super) fn filled(path: &Path, title: &str) -> Result<bool> {
    if !path.try_exists()? {
        return Ok(false);
    }
    ensure!(
        path.canonicalize()? == path && path.is_file(),
        "expected a regular file at {}",
        path.display()
    );
    let doc = fs::read_to_string(path)?;
    Ok(sections(&doc)
        .iter()
        .any(|s| s.title == title && has_text(s.body)))
}

#[derive(Default)]
pub(super) struct Changes {
    files: Vec<(PathBuf, Vec<u8>)>,
    dirs: Vec<PathBuf>,
    original: Option<(PathBuf, Vec<u8>, Vec<u8>)>,
}

fn staged(
    path: &Path,
    bytes: &[u8],
    permissions: fs::Permissions,
) -> Result<tempfile::NamedTempFile> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().context("missing template parent")?)?;
    tmp.write_all(bytes)?;
    tmp.as_file().set_permissions(permissions)?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

impl Changes {
    pub(super) fn undo(&mut self) -> Result<()> {
        if let Some((path, original, expected)) = self.original.take() {
            ensure!(
                fs::read(&path)? == expected,
                "{} changed, inspect it before retrying",
                path.display()
            );
            staged(&path, &original, path.metadata()?.permissions())?.persist(&path)?;
        }
        for (path, bytes) in self.files.drain(..).rev() {
            if fs::read(&path).ok().as_ref() == Some(&bytes) {
                fs::remove_file(path)?;
            }
        }
        for path in self.dirs.drain(..).rev() {
            fs::remove_dir(path)?;
        }
        Ok(())
    }

    fn install(&mut self, src: &Path, dst: &Path, root: bool) -> Result<()> {
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let path = dst.join(entry.file_name());
            ensure!(!path.is_symlink(), "refusing symlink {}", path.display());
            let exists = path.try_exists()?;
            if entry.file_type()?.is_dir() {
                if !exists {
                    fs::create_dir(&path)?;
                    self.dirs.push(path.clone());
                }
                ensure!(path.is_dir(), "expected a directory at {}", path.display());
                self.install(&entry.path(), &path, false)?;
            } else if !exists {
                let bytes = fs::read(entry.path())?;
                staged(&path, &bytes, entry.metadata()?.permissions())?.persist_noclobber(&path)?;
                self.files.push((path, bytes));
            } else if root && entry.file_name() == "AGENTS.md" {
                ensure!(
                    path.is_file(),
                    "expected a regular file at {}",
                    path.display()
                );
                let original = fs::read_to_string(&path)?;
                let updated = append_sections(&original, &fs::read_to_string(entry.path())?);
                if original != updated {
                    let tmp = staged(&path, updated.as_bytes(), path.metadata()?.permissions())?;
                    ensure!(
                        fs::read_to_string(&path)? == original,
                        "{} changed during set-kind",
                        path.display()
                    );
                    tmp.persist(&path)?;
                    self.original = Some((path, original.into_bytes(), updated.into_bytes()));
                }
            }
        }
        Ok(())
    }
}

impl RegistryStore {
    pub fn set_kind(&self, id: Uuid, key: &str) -> Result<(Workspace, Option<PathBuf>)> {
        let (_, space) = self.location(id)?;
        let _workspace = space.lock_workspace(id, None)?;
        let _guard = space.lock_repos([space.harness])?;
        let (w, space) = self.update(|reg, rollback| {
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            w.active()?;
            let space = &reg.spaces[&w.space];
            let by_repo = space.kind(key)?.settings.by_repo;
            let tmp = tempfile::tempdir()?;
            super::mutate::copy_template(
                &space.kind_dir(key).join("template"),
                tmp.path(),
                &w.name,
            )?;
            rollback.changes.install(tmp.path(), &w.path, true)?;
            w.kind = key.into();
            if !by_repo && !self.automations().contains(id)? {
                w.linked_repo = None;
            }
            Ok((w.clone(), space.clone()))
        })?;
        self.deliver(id, &w, &space).context(
            "kind saved, delivery failed. Move the named file aside, then run the command again",
        )?;
        let rules = space.kind_dir(key).join("rules.md");
        Ok((w, rules.is_file().then_some(rules)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_resumes_after_template_install_or_registry_save() {
        let root = tempfile::tempdir().unwrap();
        let store = RegistryStore::new(root.path());
        let space = super::super::testkit::space(&store, "dev", root.path()).unwrap();
        let src = space.kind_dir("review");
        fs::write(src.join("rules.md"), "new rules").unwrap();
        for saved in [false, true] {
            let (id, w) = store.create("dev", "demo", &[]).unwrap();
            let copy = tempfile::tempdir().unwrap();
            super::super::mutate::copy_template(&src.join("template"), copy.path(), &w.name)
                .unwrap();
            Changes::default()
                .install(copy.path(), &w.path, true)
                .unwrap();
            if saved {
                store
                    .update(|reg, _| {
                        reg.workspaces.get_mut(&id).unwrap().kind = "review".into();
                        Ok(())
                    })
                    .unwrap();
            }
            let rule = w.path.join(".claude/rules/review.md");
            assert!(!rule.exists());
            fs::write(w.path.join("title"), "kept").unwrap();
            let (changed, _) = store.set_kind(id, "review").unwrap();
            assert_eq!(changed.kind, "review");
            assert_eq!(fs::read_to_string(rule).unwrap(), "new rules");
            assert_eq!(fs::read_to_string(w.path.join("title")).unwrap(), "kept");
            assert_eq!(
                fs::read_to_string(w.path.join("AGENTS.md"))
                    .unwrap()
                    .matches("## Result")
                    .count(),
                1
            );
        }
    }

    #[test]
    fn failed_save_undoes_new_files_and_restores_the_original_document() {
        let root = tempfile::tempdir().unwrap();
        let store = RegistryStore::new(root.path());
        super::super::testkit::space(&store, "dev", root.path()).unwrap();
        let (_, w) = store.create("dev", "name", &[]).unwrap();
        let agents = w.path.join("AGENTS.md");
        let initial = fs::read(&agents).unwrap();
        let src = root.path().join("src");
        fs::create_dir_all(src.join("new")).unwrap();
        fs::write(src.join("new/file"), "hello").unwrap();
        fs::write(src.join("AGENTS.md"), "## Added\ntext").unwrap();
        let result = store.update(|_, rollback| {
            rollback.changes.install(&src, &w.path, true)?;
            assert!(w.path.join("new/file").exists());
            assert_ne!(fs::read(&agents)?, initial);
            let path = crate::store::paths::registry_json(root.path());
            fs::rename(&path, root.path().join("saved"))?;
            fs::create_dir(path)?;
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&agents).unwrap(), initial);
        assert!(!w.path.join("new").exists());
    }
}
