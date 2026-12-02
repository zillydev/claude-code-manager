//! L3 in process: the whole app (`ccm_ui::app`) on `FakeBackend` scenarios under `headless_runtime`,
//! one test target so cargo runs every case in one parallel harness.

#![deny(clippy::unwrap_used, clippy::expect_used)]

mod cheatsheet;
mod guards;
mod kit;
mod render;
mod support;
mod windows;
