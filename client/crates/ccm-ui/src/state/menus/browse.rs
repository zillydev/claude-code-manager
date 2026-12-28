//! A remote machine's folders inline in "+ New"'s menu: the query is a path there (`~` its home), the first row
//! starts a session in the folder it names and the rest are that folder's subfolders, which Return enters and Tab
//! completes; Backspace at a segment's start goes up, and Escape goes back to the menu that led here.

use ccm_core::Command;
use ccm_domain::{DirEntry, MachineId};
use rune::{Key, KeyEvent, Tx};

use super::{Menu, MenuItem, Pick, item_key};
use crate::list::paths::{abbreviate, absolute};
use crate::list::projects::Folder;
use crate::state::State;

impl State {
    /// Browses `machine`'s folders from its home, for "+ New" or, `here`, for the shown start screen.
    pub(super) fn browse(&mut self, machine: MachineId, here: bool) {
        self.open_menu(Menu::Browse { here });
        self.menu.browsing = Some(machine);
        self.menu.query.replace_text("~/");
        self.want_listing();
    }

    /// The browsed machine, the folder the query names (absolute) and what is typed past its last `/`.
    fn browsed(&self) -> Option<(MachineId, String, String)> {
        let machine = self.menu.browsing.clone()?;
        let typed = self.menu.query.text.trim();
        let (dir, tail) = typed.rsplit_once('/').unwrap_or(("~", typed));
        let dir = if dir.is_empty() { "/".to_owned() } else { absolute(dir, self.data.home_of(&machine))? };
        Some((machine, dir, tail.to_owned()))
    }

    /// Asks the browsed machine, while it answers, for the folder the query names: once while this menu is open, and
    /// again where an earlier ask failed.
    pub(super) fn want_listing(&mut self) {
        let Some((machine, dir, _)) = self.browsed() else { return };
        let key = (machine.clone(), dir.clone());
        let listed = matches!(self.data.listings.get(&key), Some(Ok(_)));
        if listed || !self.data.connected(&machine) || !self.menu.asked.insert(key) {
            return;
        }
        self.shared.send_on(&machine, Command::ListDirs { path: dir });
    }

    /// The browsed machine's connection moved, which drops what it listed: what was asked of it is asked again.
    pub(in crate::state) fn relist_browsed(&mut self) {
        let Some(machine) = self.menu.browsing.clone() else { return };
        self.menu.asked.retain(|(m, _)| *m != machine);
        self.want_listing();
    }

    /// Goes into `path`, the highlight back on its Start row.
    pub(super) fn enter_folder(&mut self, path: &str) {
        let home = self.menu.browsing.as_ref().and_then(|m| self.data.home_of(m));
        let shown = abbreviate(path, home);
        self.menu.query.replace_text(format!("{}/", shown.trim_end_matches('/')));
        self.menu_query_changed();
    }

    pub(super) fn browse_items(&self) -> Vec<MenuItem> {
        let Some((machine, dir, tail)) = self.browsed() else { return Vec::new() };
        let label = self.data.label_of(&machine);
        let shown = abbreviate(&dir, self.data.home_of(&machine));
        let listing = self.data.listings.get(&(machine.clone(), dir.clone()));
        let connected = self.data.connected(&machine);
        let offline = format!("{label} is offline");
        let start = MenuItem::new(Pick::Folder(Folder { machine, path: dir.clone() }), format!("Start in {shown}"), false)
            .detail(Some(label))
            .enabled(connected && matches!(listing, Some(Ok(_))));
        let note = |says: String| MenuItem { divider: true, ..MenuItem::new(Pick::Note, says, false).enabled(false) };
        let entries = match listing {
            _ if !connected => return vec![start, note(offline)],
            None => return vec![start, note("Listing…".to_owned())],
            Some(Err(error)) => return vec![start, note(error.clone())],
            Some(Ok(listing)) => &listing.entries,
        };
        let tail = tail.to_lowercase();
        let mut below: Vec<&DirEntry> =
            entries.iter().filter(|e| e.name.to_lowercase().starts_with(&tail) && (!tail.is_empty() || !e.name.starts_with('.'))).collect();
        below.sort_by_key(|e| e.name.to_lowercase());
        let mut items = vec![start];
        for (at, entry) in below.into_iter().enumerate() {
            let path = format!("{}/{}", dir.trim_end_matches('/'), entry.name);
            let item = MenuItem::new(Pick::Enter(path), entry.name.clone(), false).detail(git(entry));
            items.push(MenuItem { divider: at == 0, ..item });
        }
        items
    }
}

/// A checkout's branch as its row says it.
fn git(entry: &DirEntry) -> Option<String> {
    entry.is_git.then(|| entry.branch.as_ref().map_or_else(|| "git".to_owned(), |b| format!("git · {b}")))
}

/// The browser's own keys: Tab completes into the highlighted (else the first) folder, Backspace at a segment's start
/// goes up a folder, Escape goes back to the menu that led here. Anything else is the menu's.
pub(super) fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let bare = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl || ev.mods.shift);
    if !bare {
        return false;
    }
    match ev.key {
        Key::Tab => {
            let items = s.browse_items();
            let into = |i: &MenuItem| if let Pick::Enter(p) = &i.pick { Some(p.clone()) } else { None };
            let path = items.get(s.menu.cursor).and_then(into).or_else(|| items.iter().find_map(into));
            if let Some(path) = path {
                s.enter_folder(&path);
                tx.scroll_into_view(item_key(0));
            }
            true
        }
        Key::Backspace if s.menu.query.text.ends_with('/') && s.menu.query.selected().is_empty() => {
            let Some((_, dir, _)) = s.browsed() else { return false };
            let Some(up) = std::path::Path::new(&dir).parent().map(|p| p.display().to_string()) else { return false };
            s.enter_folder(&up);
            true
        }
        Key::Escape => {
            let here = s.open_menu_kind() == Some(Menu::Browse { here: true });
            s.open_menu(if here { Menu::Place } else { Menu::NewSession });
            true
        }
        _ => false,
    }
}
