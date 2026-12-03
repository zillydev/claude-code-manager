//! The shell's scenarios: `idle`, three idle Claude sessions, and `busy`, the same with the first one's turn running
//! (held mid-stream), so a window hosting it refuses to close and the app refuses to quit.

use ccm_domain::{Provider, SessionId};

use super::ScenarioData;
use super::build::{Scene, chat, working};
use crate::fake::hooks::STREAM;
use crate::fake::script::DriverScript;

/// The ids the shell scenarios list, in order.
pub const SESSION_IDS: [&str; 3] =
    ["0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10", "5f0d9a64-2c1b-4f53-8a77-0c6e3d1b9e21", "9a1e7b30-4d2c-4b8e-b5f6-7e8d9c0a1b32"];

/// Each session's number (newest first, so the list keeps `SESSION_IDS`' order), title, project and exchange.
const SESSIONS: [(u32, &str, &str, (&str, &str)); 3] = [
    (0xb03, "Fix the flaky login test", "web-app", ("The login test fails one run in ten.", "It races the session cookie.")),
    (0xb02, "Add dark mode to settings", "web-app", ("Add a dark mode toggle.", "The toggle is in Settings.")),
    (0xb01, "Profile the discovery cache", "core", ("Profile discovery.", "The cache misses on every rename.")),
];

pub(in crate::fake) fn idle() -> ScenarioData {
    shell("idle").finish()
}

pub(super) fn busy() -> ScenarioData {
    let mut scene = shell("busy");
    let (ns, ..) = SESSIONS[0];
    let first = id(SESSION_IDS[0]);
    scene.script(&first, DriverScript::claude(vec![working("the flaky login test")]));
    scene.live_as(first, ns, &[STREAM], &["Fix it without a retry."]);
    scene.finish()
}

fn shell(name: &'static str) -> Scene {
    let mut scene = Scene::new(name);
    for (raw, (ns, title, project, exchange)) in SESSION_IDS.into_iter().zip(SESSIONS) {
        scene.session_as(id(raw), Provider::Claude, title, project, chat(ns, &[exchange]).turns());
    }
    scene
}

fn id(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("the shell's ids are UUIDs: {e}"))
}
