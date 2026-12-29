//! `ccm-core` offline: the backend and drivers against temp folders, recorded CLI traces replayed by `ccm-replay`, scripted CLI
//! stdio and short-lived shell children, with no network, no real CLI and no sleeps. One test binary, so
//! `cargo test -p ccm-core` links once.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod agy;
mod backend;
mod claude;
mod cli;
mod codex;
mod hosts;
mod http;
mod opencode;
mod persist;
mod process;
mod service_driver;
mod session_lock;
mod store;
mod strict;
mod usage;

use std::time::Duration;

use ccm_domain::SessionId;
use ccm_domain::backend::chat::ChatEvent;

/// Bounds every wait in this binary: only a hung driver, host, tail or child reaches it, a passing wait takes
/// milliseconds.
pub const NEVER: Duration = Duration::from_secs(20);

/// The window key the single-window tests open as.
pub const MAIN: &str = "main#1";

pub fn sid(id: &str) -> SessionId {
    SessionId::new(id).unwrap_or_else(|e| panic!("{e}"))
}

pub fn ended(e: &ChatEvent) -> bool {
    matches!(e, ChatEvent::TurnEnded { .. })
}

/// A length-delimited protobuf field, as agy's step blobs nest them.
pub fn field(num: u64, payload: &[u8]) -> Vec<u8> {
    [varint(num << 3 | 2), varint(payload.len() as u64), payload.to_vec()].concat()
}

fn varint(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while n >= 0x80 {
        out.push(u8::try_from(n & 0x7f).unwrap_or(0) | 0x80);
        n >>= 7;
    }
    out.push(u8::try_from(n).unwrap_or(0));
    out
}
