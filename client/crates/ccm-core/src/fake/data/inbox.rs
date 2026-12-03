//! `inbox`: a dozen sessions across three projects and both CLIs, in every state the sidebar draws (running, awaiting
//! input, unread, idle), with tags (one long, one archived, four on one session), aliases (one in Hebrew), a note and
//! bookmarks.

use ccm_domain::backend::meta::{SessionMeta, TagDef};
use ccm_domain::backend::request::RequestCard;
use ccm_domain::machines::request::{RawAgyOption, RawAgyToolCall, RawOption, RawQuestion, agy_request_permission, claude_question};
use ccm_domain::{Provider, SessionId, SessionState};

use super::ScenarioData;
use super::build::{Scene, chat, line, text, thinking, working};
use crate::fake::hooks::STREAM;
use crate::fake::script::{Beat, DriverScript, Reply};

/// A session's number, CLI, title, project and exchanges.
type Seed = (u32, Provider, &'static str, &'static str, &'static [(&'static str, &'static str)]);

pub(super) fn inbox() -> ScenarioData {
    let mut scene = Scene::new("inbox");
    let c = Provider::Claude;
    let a = Provider::Agy;
    let mut ids: Vec<SessionId> = Vec::new();
    let sessions: [Seed; 12] = [
        (0x101, c, "Fix the flaky login test", "web-app", &[("The login test fails one run in ten. Why?", "It races the session cookie.")]),
        (0x102, c, "Add dark mode to settings", "web-app", &[("Add a dark mode toggle.", "Done: the toggle is in Settings.")]),
        (0x103, a, "Migrate auth to OAuth", "web-app", &[("Plan the OAuth migration.", "Three steps: client, callback, cutover.")]),
        (0x104, c, "Profile the discovery cache", "core", &[("Profile discovery.", "The cache misses on every rename.")]),
        (0x105, a, "Speed up the tail follower", "core", &[("The tail is slow on big files.", "It rereads the whole file.")]),
        (0x106, c, "Port lineage to Rust", "core", &[("Port lineageTree.ts.", "Ported, with the cycle guard.")]),
        (0x107, c, "Write the release notes", "docs-site", &[("Draft the 0.9 notes.", "Drafted under Unreleased.")]),
        (0x108, a, "Fix broken links", "docs-site", &[("Find broken links.", "Four links 404; fixed three.")]),
        (0x109, c, "Draft the search guide", "docs-site", &[("Write a guide to find.", "Here is an outline.")]),
        (0x10a, c, "Refactor the store", "core", &[("Split store.rs.", "Split into eight modules.")]),
        (0x10b, a, "Investigate a crash on quit", "web-app", &[("The app crashes on quit.", "A drop order bug in the host.")]),
        (0x10c, c, "Tidy the CSS tokens", "web-app", &[("Tidy the tokens.", "Renamed twelve tokens.")]),
    ];
    for (ns, provider, title, project, exchanges) in sessions {
        let mut book = chat(ns, exchanges);
        if ns == 0x104 || ns == 0x10a {
            let read = book.tool("Read", r#"{"file_path":"/fake/code/core/src/store.rs"}"#, "pub struct Store;", false);
            book.user("Show me the hot path.").reply(vec![thinking("Look at discover first."), read, text("The hot path is discover().")]);
        }
        let turns = book.turns();
        ids.push(scene.session(ns, provider, title, project, turns));
    }
    // Answered turns end on the reply; the rest are read, so only the unread ones keep `awaiting_input`.
    for (at, id) in ids.iter().enumerate() {
        let unread = matches!(at, 1 | 5 | 7);
        let state = match at {
            0 | 4 => SessionState::Running,
            2 | 8 => SessionState::AwaitingInput,
            _ => SessionState::Idle,
        };
        if let Some(row) = scene.row(id) {
            row.awaiting_input = unread;
            row.state = state;
        }
    }
    scene.script(&ids[0], DriverScript::claude(vec![working("the flaky login test")]));
    scene.live(0x101, &[STREAM], &["Fix it with a retry-free wait."]);
    scene.script(&ids[4], DriverScript::agy(vec![working("a faster tail")]));
    scene.live(0x105, &[STREAM], &["Make it read only the new bytes."]);
    scene.script(&ids[2], DriverScript::agy(vec![Reply::new(vec![Beat::Ask(oauth_permission()), Beat::text("Running the migration.")])]));
    scene.live(0x103, &[], &["Run the migration script."]);
    let ask = guide_question().map(Beat::Ask).into_iter().chain([Beat::text("Writing it.")]).collect();
    scene.script(&ids[8], DriverScript::claude(vec![Reply::new(ask)]));
    scene.live(0x109, &[], &["Write it."]);
    meta(&mut scene, &ids);
    scene.finish()
}

fn meta(scene: &mut Scene, ids: &[SessionId]) {
    let bookmark = line;
    let meta = scene.meta();
    meta.tags = vec![
        TagDef { name: "bug".into(), color: "#f85149".into(), archived: false },
        TagDef { name: "feature".into(), color: "#3fb950".into(), archived: false },
        TagDef { name: "docs".into(), color: "#58a6ff".into(), archived: false },
        TagDef { name: "q3".into(), color: "#d29922".into(), archived: true },
        TagDef { name: "needs-a-long-investigation-before-the-release".into(), color: "#a371f7".into(), archived: false },
    ];
    let entries = [
        (0, SessionMeta { tags: vec!["bug".into()], ..SessionMeta::default() }),
        (
            3,
            SessionMeta { bookmarks: vec![bookmark(0x104, 2)], note: Some("Re-run after the cache fix.".into()), ..SessionMeta::default() },
        ),
        (5, SessionMeta { tags: vec!["feature".into()], ..SessionMeta::default() }),
        (6, SessionMeta { alias: Some("Release notes 0.9".into()), tags: vec!["docs".into()], ..SessionMeta::default() }),
        (
            9,
            SessionMeta {
                tags: vec!["feature".into(), "bug".into()],
                bookmarks: vec![bookmark(0x10a, 1), bookmark(0x10a, 4)],
                ..SessionMeta::default()
            },
        ),
        (7, SessionMeta { alias: Some("תיקון קישורים שבורים".into()), ..SessionMeta::default() }),
        (
            10,
            SessionMeta {
                tags: vec!["needs-a-long-investigation-before-the-release".into(), "bug".into(), "q3".into(), "feature".into()],
                ..SessionMeta::default()
            },
        ),
        (11, SessionMeta { alias: Some("Tokens".into()), ..SessionMeta::default() }),
    ];
    for (at, entry) in entries {
        if let Some(id) = ids.get(at) {
            meta.sessions.insert(id.to_string(), entry);
        }
    }
}

fn oauth_permission() -> RequestCard {
    let call = RawAgyToolCall {
        tool_call_id: "call_migrate".into(),
        name: Some("run_command".into()),
        title: Some("Run scripts/migrate-oauth.sh".into()),
        kind: Some("execute".into()),
    };
    let option = |id: &str, name: &str, kind: &str| RawAgyOption { option_id: id.into(), name: name.into(), kind: kind.into(), meta: None };
    let options = vec![option("allow_once", "Allow once", "allow_once"), option("reject_once", "Reject", "reject_once")];
    agy_request_permission("0", call, r#"{"command":"scripts/migrate-oauth.sh"}"#.into(), options)
}

fn guide_question() -> Option<RequestCard> {
    let option = |label: &str| RawOption::Object { label: label.into(), description: None, preview: None };
    let question = RawQuestion {
        question: "Who is the guide for?".into(),
        header: Some("Audience".into()),
        options: vec![option("New users"), option("Power users")],
        ..RawQuestion::default()
    };
    claude_question("req-guide", vec![question], None)
}
