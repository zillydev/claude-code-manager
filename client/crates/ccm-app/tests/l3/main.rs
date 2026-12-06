//! L3 through the real binary as one test target, so cargo runs every test that spawns the binary in
//! one harness, in parallel. Run it only through `client/scripts/app-tests.sh`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../support/mod.rs"]
mod support;

mod chat;
mod guards;
mod live_dry;
mod walks;
