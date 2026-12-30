//! The sidebar: its five tabs, its width (requested by Settings or a drag, drawn within what the window leaves the
//! main pane) and whether it is collapsed. Width and collapse start from Settings' `ui` defaults and then belong to
//! the window: ⌘B and a drag change only it, and a later save of the defaults reaches only windows opened after it.

use ccm_domain::backend::settings::UiConfig;
use rune::{Drag, Phase, Tx};

use super::State;
use super::split::Split;
use crate::tokens::layout::SIDEBAR;
use crate::update::RelaunchSidebar;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Sessions,
    Bookmarks,
    Find,
    Open,
    Automations,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Sessions, Tab::Bookmarks, Tab::Find, Tab::Open, Tab::Automations];

    /// The tab button's key.
    pub fn key(self) -> &'static str {
        match self {
            Tab::Sessions => "tab-sessions",
            Tab::Bookmarks => "tab-bookmarks",
            Tab::Find => "tab-find",
            Tab::Open => "tab-open",
            Tab::Automations => "tab-automations",
        }
    }

    /// The pane's key.
    pub fn pane(self) -> &'static str {
        match self {
            Tab::Sessions => "pane-sessions",
            Tab::Bookmarks => "pane-bookmarks",
            Tab::Find => "pane-find",
            Tab::Open => "pane-open",
            Tab::Automations => "pane-automations",
        }
    }

    /// The button's label, with its shortcut.
    pub fn label(self) -> &'static str {
        match self {
            Tab::Sessions => "Sessions (⌘1)",
            Tab::Bookmarks => "Bookmarks (⌘2)",
            Tab::Find => "Find (⌘3, ⇧⌘F)",
            Tab::Open => "Open (⌘4)",
            Tab::Automations => "Automations (⌘5)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Sidebar {
    pub tab: Tab,
    pub collapsed: bool,
    pub split: Split,
    /// Settings arrived and seeded the width and collapse.
    seeded: bool,
}

impl Sidebar {
    pub(super) fn new(ui: &UiConfig) -> Sidebar {
        Sidebar { tab: Tab::Sessions, collapsed: ui.sidebar_collapsed, split: Split::new(SIDEBAR, ui.sidebar_width), seeded: false }
    }

    /// Restores a window's own sidebar across an update restart, marked seeded so Settings defaults leave it alone.
    pub(super) fn restored(sidebar: RelaunchSidebar) -> Sidebar {
        Sidebar { tab: Tab::Sessions, collapsed: sidebar.collapsed, split: Split::new(SIDEBAR, sidebar.width), seeded: true }
    }

    pub(super) fn snapshot(&self) -> RelaunchSidebar {
        RelaunchSidebar { collapsed: self.collapsed, width: self.requested() }
    }

    /// Settings' width and collapse, once: a later save of the defaults leaves this window's own.
    pub(super) fn seed(&mut self, ui: &UiConfig) {
        if !self.seeded {
            self.collapsed = ui.sidebar_collapsed;
            self.split.request(ui.sidebar_width);
            self.seeded = true;
        }
    }

    /// The width drawn in the window as last laid out.
    pub fn width(&self) -> u32 {
        self.split.width()
    }

    pub fn requested(&self) -> u32 {
        self.split.requested()
    }

    pub fn dragging(&self) -> bool {
        self.split.dragging()
    }
}

impl State {
    /// Shows `tab`'s pane, bringing a collapsed sidebar back; a menu or the Usage popover anchored in the pane it leaves
    /// closes.
    pub fn show_tab(&mut self, tab: Tab) {
        if tab != self.sidebar.tab {
            self.close_menu();
            self.close_usage();
        }
        self.sidebar.tab = tab;
        if self.sidebar.collapsed {
            self.toggle_sidebar();
        }
        self.want_previews(false);
    }

    /// ⌘B: collapses or expands this window's sidebar.
    pub fn toggle_sidebar(&mut self) {
        self.close_menu();
        self.close_usage();
        self.sidebar.collapsed = !self.sidebar.collapsed;
        self.sync_relaunch_filters();
    }

    /// The handle's `on_drag`: this window's sidebar follows the pointer within its range and the window.
    pub fn drag_handle(&mut self, drag: &mut Drag, _tx: &mut Tx) {
        self.sidebar.split.drag(drag);
        if matches!(drag.phase, Phase::Up) {
            self.sync_relaunch_filters();
        }
    }

    /// The root's `on_layout_tx`: the window's width, which bounds the sidebar, and its height, which a transcript
    /// landing before its scroll lays out reads. Only a new width runs the view.
    pub fn window_at(&mut self, [_, _, w, h]: [f32; 4], tx: &mut Tx) {
        self.transcript.scroll.window_at(h);
        self.lightbox.viewport_at(w, h);
        if !self.sidebar.split.window_at(w) {
            tx.live_only();
        }
    }
}
