//! The sessions list's rules, apart from any view and any clock (the time is passed in): which rows the filters admit
//! and in what order (status tier, then the sort), the project selector's choices, what reads as unread, lineage
//! counts, the popover's tree of spawned workers, range picks, folder paths, and the tag editor's suggestions and writes.

pub mod automations;
pub mod filter;
pub mod lineage;
pub mod paths;
pub mod projects;
pub mod registry;
pub mod tags;
pub mod tier;
pub mod time;
pub mod todos;
pub mod unread;
pub mod workers;

#[cfg(test)]
mod tests;

pub use filter::{Admission, Column, Filters, Sort};
pub use projects::{ProjectChoice, ProjectGroup, ProjectPick};
pub use time::TimeWindow;
