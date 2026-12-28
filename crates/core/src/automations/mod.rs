//! Local automation configuration, schedule decisions and durable records.
pub mod config;
pub mod cron;
pub mod history;
pub mod plan;
pub mod store;
pub mod view;

pub type Extra = std::collections::BTreeMap<String, serde_json::Value>;

#[cfg(test)]
mod tests;
