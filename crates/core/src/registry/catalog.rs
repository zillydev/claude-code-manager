use super::{git, Registry, RegistryStore, Repo, Space, SpaceConfig};
use anyhow::{bail, ensure, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct Catalog {
    pub repos: Vec<CatalogEntry>,
    pub offline: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CatalogEntry {
    pub id: Option<Uuid>,
    #[serde(flatten)]
    pub repo: Repo,
    pub path: Option<PathBuf>,
    pub open: bool,
}

impl CatalogEntry {
    pub fn matches(&self, query: &str) -> bool {
        let needle = query.to_lowercase();
        std::iter::once(&self.repo.name)
            .chain(&self.repo.aliases)
            .any(|s| s.to_lowercase().contains(&needle))
    }
}

impl Catalog {
    pub fn find(&self, query: &str) -> Result<&CatalogEntry> {
        if let Ok(id) = Uuid::parse_str(query) {
            if let Some(row) = self.repos.iter().find(|r| r.id == Some(id)) {
                return Ok(row);
            }
        }
        let canonical = self
            .repos
            .iter()
            .find(|r| r.repo.name.eq_ignore_ascii_case(query));
        if let Some(r) = canonical.or_else(|| {
            self.repos
                .iter()
                .find(|r| r.repo.aliases.iter().any(|a| a.eq_ignore_ascii_case(query)))
        }) {
            return Ok(r);
        }
        let needle = query.to_lowercase();
        let mut repos = self.repos.iter().map(|r| &r.repo).collect::<Vec<_>>();
        repos.sort_by_cached_key(|r| super::resolve::proximity(&needle, &r.name, &r.aliases));
        let near = repos
            .into_iter()
            .take(5)
            .map(|r| {
                if r.aliases.is_empty() {
                    r.name.clone()
                } else {
                    format!("{} (aliases: {})", r.name, r.aliases.join(", "))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        bail!(
            "unknown repo {query:?}. Closest matches: {near}{}",
            self.offline
                .as_ref()
                .map(|why| format!(" (offline: {why})"))
                .unwrap_or_default()
        )
    }
}

impl Space {
    pub fn config(&self) -> Result<SpaceConfig> {
        let main = self.repo_path(self.harness);
        ensure!(
            main.join(".git").is_dir(),
            "missing harness {}",
            main.display()
        );
        let data = git::git(
            &main,
            &["--no-lazy-fetch", "cat-file", "blob", "HEAD:space.toml"],
        )
        .context("reading committed space.toml")?;
        SpaceConfig::parse(&data)
    }
}

pub(super) fn owner(url: &str) -> Result<&str> {
    let base = url
        .trim_end_matches('/')
        .rsplit_once('/')
        .context("missing repository owner")?
        .0;
    base.rsplit(['/', ':'])
        .next()
        .filter(|v| !v.is_empty())
        .context("missing repository owner")
}

#[derive(Deserialize)]
struct Remote {
    name: String,
    id: String,
}

fn gh(space: &Space, token: Option<&str>, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("gh");
    cmd.current_dir(&space.root)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_REPO")
        .env("GH_HOST", "github.com")
        .args(args);
    if let Some(token) = token {
        cmd.env("GH_TOKEN", token);
    }
    let out = git::run(&mut cmd, "gh")?;
    ensure!(
        out.status.success(),
        "gh {} failed ({})",
        args[0],
        out.status
    );
    Ok(String::from_utf8(out.stdout)?)
}

fn listing(
    space: &Space,
    registered: &[(Uuid, Repo)],
) -> Result<BTreeMap<String, (String, String)>> {
    let cfg = space.config()?;
    let account = &cfg.github_account;
    let token = gh(space, None, &["auth", "token", "--user", account])?;
    let token = token.trim();
    ensure!(!token.is_empty(), "gh returned no token for {account}");
    let owner_name = owner(&cfg.clone)?;
    let json = gh(
        space,
        Some(token),
        &[
            "repo", "list", owner_name, "--json", "name,id", "--limit", "1000000",
        ],
    )?;
    let mut found = BTreeMap::new();
    for r in serde_json::from_str::<Vec<Remote>>(&json)? {
        ensure!(
            !r.id.is_empty() && !r.name.contains(['/', ':']) && !r.name.is_empty(),
            "invalid GitHub repo"
        );
        let url = cfg.clone.replace("{name}", &r.name);
        found.insert(r.id, (r.name, url));
    }
    // A harness or kb may live under a different owner from the space's catalog.
    for (id, r) in registered {
        if *id != space.harness && Some(*id) != space.kb {
            continue;
        }
        if r.github_id
            .as_ref()
            .is_some_and(|key| found.contains_key(key))
        {
            continue;
        }
        let Ok(other) = owner(&r.url) else { continue };
        if other.eq_ignore_ascii_case(owner_name)
            && found
                .values()
                .any(|(name, _)| name.eq_ignore_ascii_case(&r.name))
        {
            continue;
        }
        let slug = format!("{other}/{}", r.name);
        let Ok(json) = gh(
            space,
            Some(token),
            &["repo", "view", &slug, "--json", "name,id"],
        ) else {
            continue;
        };
        if let Ok(remote) = serde_json::from_str::<Remote>(&json) {
            let url = if remote.name == r.name {
                r.url.clone()
            } else {
                r.url
                    .rsplit_once('/')
                    .map(|(prefix, _)| format!("{prefix}/{}.git", remote.name))
                    .unwrap_or_else(|| r.url.clone())
            };
            found.insert(remote.id, (remote.name, url));
        }
    }
    Ok(found)
}

fn registered(reg: &super::Registry, key: &str) -> Vec<(Uuid, Repo)> {
    reg.repos
        .iter()
        .filter(|(_, r)| r.space == key)
        .map(|(id, r)| (*id, r.clone()))
        .collect()
}

impl Registry {
    /// The registered repo of `space` that `query` names as `Catalog::find` would, archived ones too, without asking
    /// GitHub: `kb`, then an ID, a name and an alias.
    pub(super) fn registered_repo(&self, space: &str, query: &str) -> Option<Uuid> {
        if query.eq_ignore_ascii_case("kb") {
            return self.spaces.get(space)?.kb;
        }
        let repos = || self.repos.iter().filter(|(_, r)| r.space == space);
        let id = Uuid::parse_str(query).ok();
        repos()
            .find(|(own, _)| Some(**own) == id)
            .or_else(|| repos().find(|(_, r)| r.name.eq_ignore_ascii_case(query)))
            .or_else(|| {
                repos().find(|(_, r)| r.aliases.iter().any(|a| a.eq_ignore_ascii_case(query)))
            })
            .map(|(id, _)| *id)
    }

    fn alias_owners(&self, space: &str, names: &HashSet<String>) -> Vec<Uuid> {
        self.repos
            .iter()
            .filter(|(_, r)| {
                r.space == space && r.aliases.iter().any(|a| names.contains(&a.to_lowercase()))
            })
            .map(|(id, _)| *id)
            .collect()
    }

    fn retire_aliases(&mut self, space: &str, names: &HashSet<String>) {
        for r in self.repos.values_mut().filter(|r| r.space == space) {
            r.aliases.retain(|a| !names.contains(&a.to_lowercase()));
        }
    }
}

impl RegistryStore {
    pub fn catalog(&self, key: &str, workspace: Option<Uuid>) -> Result<Catalog> {
        let snapshot = self.load()?;
        let space = snapshot.spaces.get(key).context("unknown space")?;
        let local = registered(&snapshot, key);
        let (mut remote, offline) = match listing(space, &local) {
            Ok(found) => (found, None),
            Err(e) => (BTreeMap::new(), Some(format!("{e:#}"))),
        };
        let mut edits = BTreeMap::new();
        for (id, r) in local {
            let matched = if let Some(key) = &r.github_id {
                remote.remove_entry(key)
            } else {
                let found = remote
                    .iter()
                    .find(|(_, (name, url))| {
                        name.eq_ignore_ascii_case(&r.name)
                            && owner(url)
                                .ok()
                                .zip(owner(&r.url).ok())
                                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
                    })
                    .map(|(id, _)| id.clone());
                found.and_then(|key| remote.remove_entry(&key))
            };
            if let Some((github_id, (name, url))) = matched {
                let refresh_url = Some(id) != space.kb || r.name != name;
                if r.github_id.is_none() || r.name != name || (refresh_url && r.url != url) {
                    edits.insert(id, (r.name, r.url, github_id, name, url));
                }
            }
        }
        if !edits.is_empty() {
            let names = edits
                .values()
                .filter(|(old, _, _, name, _)| old != name)
                .map(|(_, _, _, name, _)| name.to_lowercase())
                .collect();
            let affected = snapshot.alias_owners(key, &names);
            let _locks = space.lock_repos(edits.keys().copied().chain(affected))?;
            self.update_if(|reg, _| {
                let mut changed = false;
                let mut renamed = Vec::new();
                let mut redirects = Vec::new();
                for (id, (old, old_url, github_id, name, url)) in edits {
                    let Some(r) = reg.repos.get_mut(&id) else {
                        continue;
                    };
                    // A later listing may have already updated the repo while we waited.
                    if r.name != old
                        || r.url != old_url
                        || r.github_id.as_ref().is_some_and(|v| *v != github_id)
                    {
                        continue;
                    }
                    if r.github_id.is_none() {
                        r.github_id = Some(github_id);
                        changed = true;
                    }
                    let name_changed = r.name != name;
                    if name_changed {
                        if !r.name.eq_ignore_ascii_case(&name) {
                            r.aliases.push(old);
                        }
                        r.name = name;
                        renamed.push(id);
                        changed = true;
                    }
                    if (name_changed || Some(id) != space.kb) && r.url != url {
                        redirects.push((id, std::mem::replace(&mut r.url, url)));
                        changed = true;
                    }
                }
                if !renamed.is_empty() {
                    // Retire aliases after the whole batch, including names exchanged by two repos.
                    let names = renamed
                        .iter()
                        .map(|id| reg.repos[id].name.to_lowercase())
                        .collect();
                    reg.retire_aliases(key, &names);
                }
                if !renamed.is_empty() || !redirects.is_empty() {
                    reg.validate()?;
                }
                for (id, previous) in redirects {
                    let main = space.repo_path(id);
                    if !main.try_exists()? {
                        continue;
                    }
                    ensure!(
                        main.canonicalize()? == main && main.join(".git").is_dir(),
                        "invalid main copy {}",
                        main.display()
                    );
                    let url = &reg.repos[&id].url;
                    let fetch_before = git::git(&main, &["remote", "get-url", "origin"]).ok();
                    git::git(&main, &["remote", "set-url", "origin", url])?;
                    // An explicit push URL overrides the updated fetch URL.
                    let push =
                        git::git(&main, &["remote", "get-url", "--push", "--all", "origin"])?;
                    if push != *url
                        && (push == previous || fetch_before.as_deref() == Some(push.as_str()))
                    {
                        git::git(&main, &["remote", "set-url", "--push", "origin", url])?;
                    }
                }
                Ok(((), changed))
            })?;
        }
        let reg = self.load()?;
        let w = workspace.and_then(|id| reg.workspaces.get(&id));
        if let (Some(id), Some(w)) = (workspace, w) {
            // Delivery errors belong to doctor and sync, never to a listing.
            let _ = self.refresh_repo_rules(id, w);
        }
        let open: std::collections::HashSet<_> = w
            .into_iter()
            .flat_map(super::Workspace::checkouts)
            .map(|(main, _)| main)
            .collect();
        let mut repos = vec![];
        for (id, repo) in registered(&reg, key) {
            let main = space.repo_path(id);
            let open = open.contains(&main);
            let path = main.join(".git").is_dir().then_some(main);
            repos.push(CatalogEntry {
                id: Some(id),
                repo,
                path,
                open,
            });
        }
        for (github_id, (name, url)) in remote {
            if repos
                .iter()
                .any(|r| r.repo.github_id.as_ref() == Some(&github_id))
            {
                continue;
            }
            let repo = Repo {
                space: key.into(),
                name,
                aliases: vec![],
                github_id: Some(github_id),
                url,
                created_at: Utc::now(),
                archived_at: None,
            };
            repos.push(CatalogEntry {
                id: None,
                repo,
                path: None,
                open: false,
            });
        }
        repos.sort_by_cached_key(|r| r.repo.name.to_lowercase());
        Ok(Catalog { repos, offline })
    }

    pub(super) fn repo_id(&self, key: &str, query: &str) -> Result<Uuid> {
        let kb = query.eq_ignore_ascii_case("kb");
        // GitHub may have renamed what a name means, so only these two skip its listing.
        if kb || Uuid::parse_str(query).is_ok() {
            if let Some(id) = self.load()?.registered_repo(key, query) {
                return Ok(id);
            }
            ensure!(!kb, "space has no kb configured");
        }
        let catalog = self.catalog(key, None)?;
        let entry = catalog.find(query)?;
        if let Some(id) = entry.id {
            return Ok(id);
        }
        let snapshot = self.load()?;
        let space = snapshot.spaces.get(key).context("unknown space")?;
        let id = Uuid::now_v7();
        let names = HashSet::from([entry.repo.name.to_lowercase()]);
        let affected = snapshot.alias_owners(key, &names);
        let _locks = space.lock_repos([id].into_iter().chain(affected))?;
        let result = self.update_if(|reg, _| {
            ensure!(
                reg.spaces
                    .get(key)
                    .is_some_and(|s| s.harness == space.harness),
                "space changed. Retry the command"
            );
            if let Some((id, _)) = reg
                .repos
                .iter()
                .find(|(_, r)| r.space == key && r.github_id == entry.repo.github_id)
            {
                return Ok((*id, false));
            }
            reg.retire_aliases(key, &names);
            reg.repos.insert(id, entry.repo.clone());
            Ok((id, true))
        });
        if result.as_ref().ok() != Some(&id) {
            let _ = fs::remove_file(space.repo_path(id).with_added_extension("lock"));
        }
        result
    }

    pub fn archive_repo(&self, key: &str, query: &str, archived: bool) -> Result<(Uuid, Repo)> {
        let id = self.repo_id(key, query)?;
        let reg = self.load()?;
        let _locks = reg
            .spaces
            .get(key)
            .context("unknown space")?
            .lock_repos([id])?;
        self.update(|reg, _| {
            let r = reg.repos.get_mut(&id).context("unknown repo")?;
            if archived {
                r.archived_at.get_or_insert_with(Utc::now);
            } else {
                r.archived_at = None;
            }
            Ok((id, r.clone()))
        })
    }
}

impl super::Workspace {
    fn checkouts(&self) -> impl Iterator<Item = (PathBuf, PathBuf)> {
        fs::read_dir(self.path.join("worktrees"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                Some((main_of(&path).ok()?, path))
            })
    }

    pub(super) fn edit_hint(&self, main: &Path, cwd: &Path) -> Option<String> {
        let mut copies = self
            .checkouts()
            .filter_map(|(owner, path)| (owner == main).then_some(path))
            .collect::<Vec<_>>();
        if let Some(path) = copies.iter().find(|path| cwd.starts_with(path)) {
            return Some(format!("Edit the open worktree at {}.", path.display()));
        }
        if copies.is_empty() {
            return None;
        }
        copies.sort();
        let choices = copies
            .iter()
            .map(|path| {
                let branch = match git::branch(path) {
                    Ok(Some(name)) => name,
                    Ok(None) => "detached HEAD".into(),
                    Err(_) => "branch unavailable".into(),
                };
                format!("{} ({branch})", path.display())
            })
            .collect::<Vec<_>>();
        Some(format!("Edit an open worktree:\n{}", choices.join("\n")))
    }
}

pub(super) fn main_of(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.canonicalize()? == path && path.is_dir(),
        "expected a real worktree folder at {}",
        path.display()
    );
    let marker = fs::read_to_string(path.join(".git")).context("expected a linked worktree")?;
    let admin = path
        .join(
            marker
                .trim_end()
                .strip_prefix("gitdir: ")
                .context("invalid worktree marker")?,
        )
        .canonicalize()?;
    let gitdir = admin
        .parent()
        .filter(|p| p.ends_with("worktrees"))
        .and_then(Path::parent)
        .filter(|p| p.ends_with(".git"))
        .context("unknown worktree owner")?;
    let back = fs::read_to_string(admin.join("gitdir"))?;
    ensure!(
        admin.join(back.trim_end()).canonicalize()? == path.join(".git"),
        "worktree path mismatch, run git worktree repair"
    );
    Ok(gitdir.parent().context("missing main copy")?.into())
}
