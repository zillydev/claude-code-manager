//! "+ New"'s folders: a typed path, the recent folders and every project on the machines that answer, This Mac's
//! folder dialog and, per remote, a way into its folders. An offline remote's projects show, disabled.

use std::collections::BTreeSet;

use ccm_domain::{MachineId, SessionRow};

use super::{MenuItem, PROJECTS, Pick, RECENT, RECENT_FOLDERS};
use crate::list::paths::{abbreviate, absolute};
use crate::list::projects::{self, Folder, Places, groups};
use crate::state::State;
use crate::state::catalog::THIS_MAC;

impl State {
    /// The new-session menu's items for `query`: a typed path to start in, the recent folders (under a project filter,
    /// its own), and, while no project filter points anywhere, every project as a project selector would list it, each
    /// started in its folder; then the folder dialog and each remote's browser.
    pub(super) fn folder_items(&self, query: &str) -> Vec<MenuItem> {
        let places = self.data.places();
        let home = places.home(&MachineId::Local);
        let typed = self.menu.query.text.trim();
        let path = (typed.starts_with('/') || typed.starts_with('~')).then(|| absolute(typed, home)).flatten();
        let mut items: Vec<MenuItem> = path.map(|p| start_in(&p, home)).into_iter().collect();
        let projects = if self.filters.project.is_none() { self.project_folders(query, &places) } else { Vec::new() };
        let recent_section = (!projects.is_empty()).then(|| RECENT.to_owned());
        let scope = self.filters.project.as_ref();
        let rows = self
            .data
            .rows
            .iter()
            .filter(|r| scope.is_none_or(|p| p.admits(r, self.place_of(r), &self.data.projects)) && !self.offline(&r.machine));
        let recent = recent(rows, query, &places).into_iter().map(|f| {
            let shown = abbreviate(&f.path, places.home(&f.machine));
            MenuItem {
                section: recent_section.clone(),
                help: Some(f.path.clone()),
                ..MenuItem::new(Pick::Folder(f.clone()), shown, false)
                    .detail(places.labels.get(&f.machine).cloned())
                    .enabled(self.data.connected(&f.machine))
            }
        });
        items.extend(name_this_mac(recent.collect(), &places));
        items.extend(projects);
        items.extend(self.elsewhere());
        items
    }

    /// The ways to a folder the menu does not list: This Mac's dialog and each remote's browser.
    pub(super) fn elsewhere(&self) -> Vec<MenuItem> {
        let dialog = MenuItem::new(Pick::OtherFolder, "Other folder…", false);
        let mut items = vec![dialog.detail(self.data.has_remotes().then(|| THIS_MAC.to_owned()))];
        for m in self.data.remotes() {
            let offline = m.id.as_ref().is_none_or(|id| self.offline(id));
            let item = MenuItem::new(m.id.clone().map_or(Pick::Note, Pick::Browse), format!("Browse {}…", m.label), false);
            items.push(item.detail(Some(if offline { "offline" } else { "→" }.to_owned())).enabled(!offline));
        }
        items
    }

    /// Every project `query` keeps (by name, or by folder once it holds `/`) under the Projects header: by its name, or
    /// by name and folder where one machine holds two of the name, the whole folder its tooltip; an offline remote's
    /// show disabled.
    fn project_folders(&self, query: &str, places: &Places) -> Vec<MenuItem> {
        let all = groups(&self.data.rows);
        let mut items = Vec::new();
        for g in projects::matching(&all, query) {
            let split = all.iter().any(|a| a.name == g.name && a.split());
            for cwd in &g.cwds {
                let label =
                    if split { format!("{} · {}", g.name, abbreviate(&cwd.path, places.home(&cwd.machine))) } else { g.name.clone() };
                let offline = self.offline(&cwd.machine);
                let machine = places.labels.get(&cwd.machine).map(|l| if offline { format!("{l} · offline") } else { l.clone() });
                let item =
                    MenuItem::new(Pick::Folder(cwd.clone()), label, false).detail(machine).enabled(self.data.connected(&cwd.machine));
                items.push(MenuItem { section: Some(PROJECTS.to_owned()), help: Some(cwd.path.clone()), ..item });
            }
        }
        name_this_mac(items, places)
    }
}

/// A typed path's row.
pub(super) fn start_in(path: &str, home: Option<&str>) -> MenuItem {
    MenuItem::new(Pick::Folder(Folder::local(path)), format!("Start in {}", abbreviate(path, home)), false)
}

/// The newest `RECENT_FOLDERS` distinct folders of `rows` whose path, as shown, holds `query` (lowercase).
fn recent<'a>(rows: impl Iterator<Item = &'a SessionRow>, query: &str, places: &Places) -> Vec<Folder> {
    let mut folders: Vec<Folder> = Vec::new();
    for folder in rows.filter_map(Folder::of) {
        if folders.len() == RECENT_FOLDERS {
            break;
        }
        let shown = abbreviate(&folder.path, places.home(&folder.machine)).to_lowercase();
        if (query.is_empty() || shown.contains(query)) && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// A This Mac row says so only where a remote's row would otherwise read the same.
fn name_this_mac(mut items: Vec<MenuItem>, places: &Places) -> Vec<MenuItem> {
    let remote: BTreeSet<String> = items.iter().filter(|i| i.detail.is_some()).map(|i| i.label.clone()).collect();
    for item in items.iter_mut().filter(|i| i.detail.is_none() && remote.contains(&i.label)) {
        if matches!(&item.pick, Pick::Folder(f) if f.machine == MachineId::Local && !places.labels.is_empty()) {
            item.detail = Some(THIS_MAC.to_owned());
        }
    }
    items
}
