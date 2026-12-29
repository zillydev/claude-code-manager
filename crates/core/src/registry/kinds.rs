use super::Space;
use anyhow::{ensure, Context, Result};
use serde::{
    de::{MapAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use std::{
    collections::HashSet,
    fmt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceKind {
    pub key: String,
    #[serde(flatten)]
    pub settings: KindSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindSettings {
    pub title: String,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub by_repo: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpaceKindSettings {
    title: String,
    #[serde(default)]
    default: bool,
    #[serde(default)]
    by_repo: bool,
}

pub(super) fn ordered<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<WorkspaceKind>, D::Error> {
    struct Kinds;
    impl<'de> Visitor<'de> for Kinds {
        type Value = Vec<WorkspaceKind>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a table of workspace kinds")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut kinds = Vec::new();
            while let Some((key, settings)) = map.next_entry::<String, SpaceKindSettings>()? {
                kinds.push(WorkspaceKind {
                    key,
                    settings: KindSettings {
                        title: settings.title,
                        default: settings.default,
                        by_repo: settings.by_repo,
                    },
                });
            }
            Ok(kinds)
        }
    }
    d.deserialize_map(Kinds)
}

pub(super) fn valid_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn validate(kinds: &[WorkspaceKind]) -> Result<()> {
    let mut keys = HashSet::new();
    for kind in kinds {
        let key = &kind.key;
        ensure!(
            valid_key(key) && keys.insert(key),
            "invalid or duplicate kind {key:?}, expected [a-z][a-z0-9-]*"
        );
        let valid = |s: &str| !s.trim().is_empty() && !s.contains(['\n', '\r']);
        ensure!(valid(&kind.settings.title), "kind {key} needs a title");
    }
    ensure!(
        kinds.iter().filter(|k| k.settings.default).count() == 1,
        "kinds must have exactly one default"
    );
    ensure!(
        kinds.iter().filter(|k| k.settings.by_repo).count() <= 1,
        "only one kind can have by_repo"
    );
    Ok(())
}

impl Space {
    pub fn kind(&self, key: &str) -> Result<&WorkspaceKind> {
        self.kinds.iter().find(|k| k.key == key).with_context(|| {
            let keys = self
                .kinds
                .iter()
                .map(|k| k.key.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!("unknown kind {key:?}. Available kinds: {keys}")
        })
    }

    pub(super) fn repo_kind(&self, space: &str) -> Result<&WorkspaceKind> {
        self.kinds
            .iter()
            .find(|k| k.settings.by_repo)
            .with_context(|| format!("no type of space {space} is grouped by repo"))
    }

    pub(super) fn select_kind(
        &self,
        space: &str,
        key: Option<&str>,
        for_repo: bool,
    ) -> Result<&WorkspaceKind> {
        if for_repo {
            let grouped = self.repo_kind(space)?;
            if let Some(key) = key {
                let chosen = self.kind(key)?;
                ensure!(
                    chosen.key == grouped.key,
                    "type {:?} is not grouped by repo. Omit --kind or use --kind {}",
                    chosen.key,
                    grouped.key
                );
            }
            return Ok(grouped);
        }
        match key {
            Some(key) => self.kind(key),
            None => self
                .kinds
                .iter()
                .find(|k| k.settings.default)
                .context("missing default kind"),
        }
    }

    pub(super) fn kind_dir(&self, key: &str) -> PathBuf {
        self.repo_path(self.harness).join("kinds").join(key)
    }
}

pub(super) fn check_rules(file: &Path, text: &str) -> Result<()> {
    ensure!(
        text.chars().count() <= 6000,
        "shorten {} to at most 6000 characters for Claude startup context",
        file.display()
    );
    Ok(())
}

pub(super) fn layout(root: &Path, kinds: &[WorkspaceKind]) -> Result<()> {
    let old = root.join("template");
    ensure!(
        !old.try_exists()? && !old.is_symlink(),
        "move root template/ to kinds/<kind>/template/"
    );
    for kind in kinds {
        let dir = root.join("kinds").join(&kind.key);
        let template = dir.join("template");
        ensure!(
            template.is_dir() && template.canonicalize()? == template,
            "missing or redirected template {}",
            template.display()
        );
        let rules = dir.join("rules.md");
        ensure!(
            !rules.is_symlink() && (!rules.try_exists()? || rules.is_file()),
            "invalid rules file {}",
            rules.display()
        );
        if rules.is_file() {
            check_rules(&rules, &std::fs::read_to_string(&rules)?)?;
        }
    }
    Ok(())
}

impl super::SpaceConfig {
    pub fn check_index(&self, root: &Path, index: Option<&std::ffi::OsStr>) -> Result<()> {
        use super::git;
        let mut cmd = std::process::Command::new("git");
        cmd.current_dir(root)
            .args(["ls-files", "--stage", "-z", "--", "template", "kinds"]);
        if let Some(index) = index {
            cmd.env("GIT_INDEX_FILE", index);
        }
        let staged = git::checked(git::run(&mut cmd, "git ls-files")?, "git ls-files")?;
        let entries = staged
            .split_terminator('\0')
            .filter_map(|line| line.split_once('\t'))
            .collect::<Vec<_>>();
        ensure!(
            !entries
                .iter()
                .any(|(_, p)| Path::new(p).starts_with("template")),
            "remove the root template/"
        );
        for kind in &self.kinds {
            let dir = Path::new("kinds").join(&kind.key);
            let template = dir.join("template");
            let mut found = false;
            for (mode, file) in &entries {
                let path = Path::new(file);
                if path.starts_with(&template) || path.starts_with(dir.join("rules.md")) {
                    ensure!(
                        mode.starts_with("100")
                            && (path == dir.join("rules.md")
                                || path.starts_with(&template) && path != template),
                        "invalid staged type file {file}"
                    );
                    if path == dir.join("rules.md") {
                        let oid = mode
                            .split_whitespace()
                            .nth(1)
                            .context("missing staged rules blob")?;
                        let blob = git::command(root, &["cat-file", "blob", oid])?;
                        ensure!(blob.status.success(), "cannot read staged {file}");
                        check_rules(path, std::str::from_utf8(&blob.stdout)?)?;
                    }
                    found |= path.starts_with(&template);
                }
            }
            ensure!(found, "missing staged {}", template.display());
        }
        Ok(())
    }
}
