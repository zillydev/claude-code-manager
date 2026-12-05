//! Chat pane states the composer and its rows draw from: a local slash command's printed output beside a long command
//! list, the activity row waiting on a retry and counting thinking tokens, and a folder of Claude sessions on a branch
//! with an unsent start-screen draft (the new-session screen).

use ccm_domain::Provider;
use ccm_domain::backend::composer::{Draft, Pick, default_key, folder_key};
use ccm_domain::backend::transcript::TurnKind;

use super::ScenarioData;
use super::build::{BASE_MS, Scene, chat};
use crate::fake::script::{Beat, DriverScript, Reply};

/// Claude's own commands as its `initialize` lists them (a selection), with their argument hints.
const COMMANDS: [(&str, &str, Option<&str>); 10] = [
    ("clear", "Start a new session with empty context", None),
    ("compact", "Free up context by summarizing the conversation so far", Some("<optional custom summarization instructions>")),
    ("config", "Set a setting by key", Some("key=value")),
    ("context", "Show current context usage", None),
    ("cost", "Show the total cost and duration of the current session", None),
    ("effort", "Set the model's effort level", Some("<low|medium|high|xhigh|max|auto>")),
    ("init", "Initialize a new CLAUDE.md file with codebase documentation", None),
    ("login", "Sign in with your Anthropic account", None),
    ("model", "Set the AI model for Claude Code", Some("<model>")),
    ("review", "Review a pull request", Some("[pr]")),
];

const CONTEXT: &str = "Context usage\n  claude-opus-4-5 · 12.4k/200k tokens (6%)\n  System prompt: 3.4k tokens\n  Messages: 9.0k tokens";

/// `/context` runs as the scenario loads (a local command: printed output, no model turn) in a session whose file
/// already holds a `/cost`; a second session in the folder was never hosted, so its `/` menu is the cached one.
pub(super) fn slash_output() -> ScenarioData {
    let mut scene = Scene::new("slash-output");
    let mut book = chat(0xc01, &[("Tidy up the imports.", "Done: three unused imports removed.")]);
    let cost = "Total cost: $0.42\nTotal duration (API): 1m 12s";
    book.push(TurnKind::Command { command: "/cost".into(), output: Some(cost.into()) });
    let id = scene.session(0xc01, Provider::Claude, "Check the context", "web-app", book.turns());
    let script = DriverScript::claude(vec![Reply::new(vec![Beat::Command { output: CONTEXT.into() }])]).with_commands(&COMMANDS);
    scene.script(&id, script);
    scene.live(0xc01, &[], &["/context"]);
    let idle = chat(0xc02, &[("Summarize the changes.", "Two files changed: the router and its tests.")]);
    let idle_id = scene.session(0xc02, Provider::Claude, "Summarize the changes", "web-app", idle.turns());
    scene.script(&idle_id, DriverScript::claude(Vec::new()).with_commands(&COMMANDS));
    scene.finish()
}

/// One Claude turn waits out a server error's retry (attempt 2 of 10, 30 s off); another thinks, 12,345 tokens in.
pub(super) fn activity_retry() -> ScenarioData {
    let mut scene = Scene::new("activity-retry");
    let book = chat(0xa01, &[("Check the deploy logs.", "The deploy went out at 09:12.")]);
    let id = scene.session(0xa01, Provider::Claude, "Retry after an overload", "core", book.turns());
    let retry = Beat::Retry { attempt: 2, max: 10, delay_ms: 30_000, cause: "server".into() };
    let reply = Reply::new(vec![retry, Beat::point("retry"), Beat::text("The servers are back; here is the summary.")]);
    scene.script(&id, DriverScript::claude(vec![reply]));
    scene.live(0xa01, &["retry"], &["Summarize the errors since then."]);

    let book = chat(0xa02, &[("Profile the cache.", "Most misses follow a rename.")]);
    let id = scene.session(0xa02, Provider::Claude, "Think it through", "core", book.turns());
    let reply = Reply::new(vec![
        Beat::Tokens(12_345),
        Beat::point("tokens"),
        Beat::thinking("A rename keeps the inode, so the cache key must not be the path alone."),
        Beat::text("The key is the path: key it by inode and size as well."),
    ]);
    scene.script(&id, DriverScript::claude(vec![reply]));
    scene.live(0xa02, &["tokens"], &["Why does the cache miss on a rename?"]);
    scene.finish()
}

/// The new-session screen's data: seven sessions in `web-app` on one branch (six Claude, one Agy), one elsewhere, an
/// unsent draft parked under the folder and a default Claude pick.
pub(super) fn chat_start() -> ScenarioData {
    let mut scene = Scene::new("chat-start");
    let sessions: [(u32, Provider, &str, &str); 8] = [
        (0xd01, Provider::Claude, "Fix the flaky login test", "web-app"),
        (0xd02, Provider::Claude, "Add dark mode to settings", "web-app"),
        (0xd03, Provider::Claude, "Move the router to its own crate", "web-app"),
        (0xd04, Provider::Agy, "Draft the release notes", "web-app"),
        (0xd05, Provider::Claude, "Speed up the test suite", "web-app"),
        (0xd06, Provider::Claude, "Review the error notice copy", "web-app"),
        (0xd07, Provider::Claude, "Wire the retry button", "web-app"),
        (0xd08, Provider::Claude, "Profile the discovery cache", "core"),
    ];
    for (ns, provider, title, project) in sessions {
        let book = chat(ns, &[(title, "Done.")]);
        let id = scene.session(ns, provider, title, project, book.turns());
        if let Some(row) = scene.row(&id).filter(|_| project == "web-app") {
            row.git_branch = Some("feature/chat-pane".into());
        }
    }
    let at_ms = BASE_MS + 4_000_000;
    let draft = Draft { text: "Add a Retry button to the error notice".into(), at_ms };
    scene.composer().drafts.insert(folder_key("/fake/code/web-app"), draft);
    let pick = Pick { model: Some("claude-sonnet-4-5".into()), effort: Some("medium".into()), at_ms, ..Pick::default() };
    scene.composer().picks.insert(default_key(Provider::Claude), pick);
    scene.finish()
}
