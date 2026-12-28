//! Open in Zed: the folders the open session's header offers, opening one, and the last failure until it is dismissed.

use std::path::Path;

use ccm_core::Command;
use ccm_domain::MachineId;
use ccm_domain::backend::projects::Place;

use super::catalog::Failure;
use super::menus::{MenuItem, Pick};
use super::{Menu, State};
use crate::list::paths::ssh_url;
use crate::list::projects::Folder;

/// What Open in Zed offers for the open session: its workspace or folder, then the workspace's open worktrees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZedTarget {
    pub folder: Folder,
    pub worktrees: Vec<Worktree>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub folder: Folder,
    /// Its folder's name under the workspace's `worktrees/`.
    pub dir: String,
    /// The repo it checks out, when `dir` is another name.
    pub repo: Option<String>,
}

impl State {
    /// None with no session open, or for a session with no folder or on a remote with no SSH destination.
    pub fn zed_target(&self) -> Option<ZedTarget> {
        let folder = match self.active() {
            Some(row) => Folder::of(row)?,
            None => Folder { machine: self.active_machine(), path: self.fresh_session()?.to_owned() },
        };
        if folder.machine != MachineId::Local {
            self.data.ssh_target(&folder.machine)?;
            return Some(ZedTarget { folder, worktrees: Vec::new() });
        }
        let doc = &self.data.projects;
        let Place::Workspace(w) = doc.place(&folder.path) else { return Some(ZedTarget { folder, worktrees: Vec::new() }) };
        // An archived workspace keeps its links to restore them by, though their folders are gone.
        let open = w.repos.iter().filter(|_| w.archived_at_ms.is_none());
        let worktrees = open.map(|link| Worktree {
            folder: Folder::local(Path::new(&w.path).join("worktrees").join(&link.dir).display().to_string()),
            dir: link.dir.clone(),
            repo: doc.repo(&link.repo).map(|r| r.name.clone()).filter(|name| *name != link.dir),
        });
        Some(ZedTarget { worktrees: worktrees.collect(), folder: Folder::local(w.path.clone()) })
    }

    /// `Menu::Zed`'s items: the workspace, then its worktrees.
    pub(super) fn zed_items(&self) -> Vec<MenuItem> {
        let Some(ZedTarget { folder, worktrees }) = self.zed_target() else { return Vec::new() };
        let root = MenuItem::new(Pick::ZedWorkspace(folder), "Workspace", false).detail(Some("root folder".to_owned()));
        let worktrees = worktrees.into_iter().map(|w| {
            let item = MenuItem::new(Pick::ZedWorktree(w.folder), w.dir, false).detail(w.repo);
            MenuItem { section: Some("Worktrees".to_owned()), ..item }
        });
        std::iter::once(root).chain(worktrees).collect()
    }

    /// What Return would open in `Menu::Zed`, while it is up.
    pub(super) fn zed_highlighted(&self) -> Option<Pick> {
        let up = self.open_menu_kind() == Some(Menu::Zed);
        up.then(|| self.zed_items().into_iter().nth(self.menu.cursor)).flatten().map(|item| item.pick)
    }

    /// The registry moved under `Menu::Zed`: its highlight stays on `was`, or goes to the workspace once that is gone.
    pub(super) fn follow_zed_menu(&mut self, was: Option<&Pick>) {
        if self.open_menu_kind() != Some(Menu::Zed) {
            return;
        }
        let items = self.zed_items();
        // Its trigger goes with the last worktree, and a menu with no anchor is never drawn yet still takes a press.
        if items.len() < 2 {
            return self.close_menu();
        }
        self.menu.cursor = items.iter().position(|item| Some(&item.pick) == was).unwrap_or_default();
    }

    /// Opens `folder` in Zed.
    pub fn open_in_zed(&mut self, folder: &Folder) {
        self.send_to_zed(folder, None);
    }

    /// Opens `folder` (at `line` of a file) in Zed, a remote's over SSH (`ssh://<target>/<path>`); the open's ticket.
    pub(super) fn send_to_zed(&mut self, folder: &Folder, line: Option<u32>) -> Option<u64> {
        let dir = match self.data.ssh_target(&folder.machine).filter(|_| folder.machine != MachineId::Local) {
            Some(target) => ssh_url(target, &folder.path, line),
            None if folder.machine == MachineId::Local => format!("{}{}", folder.path, line.map(|l| format!(":{l}")).unwrap_or_default()),
            None => return None,
        };
        let ticket = self.shared.opening_zed();
        self.shared.send_on(&MachineId::Local, Command::OpenInZed { dir });
        Some(ticket)
    }

    /// Open in Zed's last failure, until dismissed or something else is opened in Zed.
    pub fn zed_error(&self) -> Option<&Failure> {
        self.data.zed_failure.as_ref()
    }

    pub fn dismiss_zed_error(&mut self) {
        self.shared.dismiss_zed_failure();
    }
}
