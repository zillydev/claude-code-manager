//! Offline, in process: the whole app (`ccm_ui::app`) on `RealBackend` over the captured store fixtures (`TestApp`), its CLIs
//! `ccm-replay` playing recorded traces, under `headless_runtime`; one test target so cargo runs every case in one
//! parallel harness.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod archive;
mod archived_chat;
mod automations;
mod bookmarks;
mod chat;
mod cheatsheet;
mod codex;
mod cursors;
mod editors;
mod find;
mod find_field;
mod find_popup;
mod fork_title;
mod gpu_slots;
mod guards;
mod header;
mod header_zed;
mod lineage;
mod motion;
mod new_workspace;
mod open_tab;
mod opencode;
mod pictures;
mod project_selector;
mod projects;
mod real_fixtures;
mod registry;
mod remote;
mod render;
mod resize;
mod retitle;
mod routing;
mod row_menu;
mod selector_edits;
mod session_filters;
mod session_modes;
mod session_new;
mod session_rows;
mod session_scroll;
mod session_select;
mod session_tiers;
mod settings;
mod settings_live;
mod shell;
mod sidebar_windows;
mod start_place;
mod start_screen;
mod stray_matches;
mod support;
#[path = "../support/mod.rs"]
mod test_app;
mod theme;
mod titlebar;
mod todos;
mod transcript;
mod transcript_gates;
mod update;
mod usage;
mod windows;
mod workers;
mod workspace_links;
