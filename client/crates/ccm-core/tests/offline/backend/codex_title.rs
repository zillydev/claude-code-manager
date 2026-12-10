//! A Codex session started in this client is titled without the user: its first typed prompt asks a hostless Claude
//! (`ccm-replay` playing Claude Code 2.1.340's recorded title run) while the turn runs, the name goes to Codex as
//! `thread/name/set`, and the row reads it from `session_index.jsonl` once `thread/name/updated` says Codex keeps it. A
//! session deleted before Claude answers is never named. Codex is a `/bin/sh` app-server answering as 0.175.0 did.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ccm_domain::backend::chat::{ChatEvent, RunState};
use ccm_domain::{Command, Event, Provider, SessionId};
use claude_code_manager_core::store::codex::index;
use claude_code_manager_core::store::codex::testkit::fixture;
use serde_json::{Value, json};

use super::{Rig, claude};
use crate::cli::{asked, codex_heard, fifo, hold, logged_until, path, script};
use crate::store::codex::PARENT;

/// What the recorded title run answers, whatever it is asked.
const RECORDED: &str = "Rune client open snapshot wait";
const PROMPT: &str = "Fix the flaky open snapshot wait in the Rune client";

/// A `codex app-server` at `at` that opens thread `PARENT` (its rollout copied from the `fork` fixture into
/// `CODEX_HOME`), runs every turn to its end at once, archives, and keeps a name it is set as Codex does: a line in
/// `session_index.jsonl`, its answer, then `thread/name/updated`. Every line it reads goes to `<at>.stdin`.
fn app_server(at: &Path) -> PathBuf {
    let source = index(&fixture("fork")).get(PARENT).map(|r| r.path.clone()).unwrap_or_default();
    let reply = |result: &str| format!(r#"printf '%s\n' "{{\"id\":$id,\"result\":{result}}}""#);
    let body = format!(
        r#"T={PARENT}
R="$CODEX_HOME/sessions/2026/12/07/rollout-2026-12-07T03-33-53-$T.jsonl"
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{at}.stdin'
  id=$(printf '%s' "$line" | sed -n 's/^{{"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) {init} ;;
    *'"method":"model/list"'*|*'"method":"thread/queue/list"'*) {empty} ;;
    *'"method":"thread/start"'*) mkdir -p "$(dirname "$R")"; cp '{source}' "$R"; {opened} ;;
    *'"method":"turn/start"'*)
      {turn}
      printf '%s\n' "{{\"method\":\"turn/started\",\"params\":{{\"threadId\":\"$T\",\"turn\":{{\"id\":\"U\"}}}}}}"
      printf '%s\n' "{{\"method\":\"turn/completed\",\"params\":{{\"threadId\":\"$T\",\"turn\":{{\"id\":\"U\",\"status\":\"completed\"}}}}}}" ;;
    *'"method":"thread/archive"'*) mkdir -p "$CODEX_HOME/archived_sessions"; mv "$R" "$CODEX_HOME/archived_sessions/"; {named} ;;
    *'"method":"thread/name/set"'*)
      name=$(printf '%s' "$line" | sed -n 's/.*"name":"\([^"]*\)".*/\1/p')
      printf '%s\n' "{{\"id\":\"$T\",\"thread_name\":\"$name\",\"updated_at\":\"2026-12-11T00:00:00Z\"}}" >> "$CODEX_HOME/session_index.jsonl"
      {named}; printf '%s\n' "{{\"method\":\"thread/name/updated\",\"params\":{{\"threadId\":\"$T\",\"threadName\":\"$name\"}}}}" ;;
  esac
done"#,
        at = at.display(),
        source = source.display(),
        init = reply(r#"{\"userAgent\":\"ccm/0.175.0 (Mac OS 27; arm64)\"}"#),
        empty = reply(r#"{\"data\":[],\"nextCursor\":null}"#),
        opened = reply(r#"{\"thread\":{\"id\":\"$T\",\"path\":\"$R\"},\"model\":\"gpt-6.2-sol\"}"#),
        turn = reply(r#"{\"turn\":{\"id\":\"U\",\"status\":\"inProgress\"}}"#),
        named = reply("{}"),
    );
    script(at, &body)
}

fn names_set(codex: &Path) -> Vec<Value> {
    let heard = codex_heard(codex);
    heard.into_iter().filter(|l| l["method"] == "thread/name/set").map(|l| l["params"].clone()).collect()
}

/// A rig whose Codex is `app_server` and whose Claude replays the recorded title run with `flags`, logging what it
/// reads to `bin/title.jsonl`; the path of Codex's script.
fn rig(flags: impl FnOnce(&super::Dirs) -> Vec<String>) -> (Rig, PathBuf) {
    let codex = std::cell::RefCell::new(PathBuf::new());
    let rig = Rig::with(|dirs, config| {
        *codex.borrow_mut() = app_server(&dirs.bin.join("codex"));
        let mut flags = flags(dirs);
        flags.extend(["--log".into(), path(&dirs.bin.join("title.jsonl"))]);
        config.claude_binary = Some(claude(dirs, "regenerate-title", &flags));
    });
    (rig, codex.into_inner())
}

/// The Codex session `NewSession` made, once its first prompt opened the thread under Codex's id.
fn started(rig: &mut Rig) -> SessionId {
    rig.window("main#1");
    let minted = rig.new_session(Provider::Codex);
    rig.prompt(&minted, PROMPT);
    let thread = SessionId::new(PARENT).unwrap_or_else(|e| panic!("{e}"));
    rig.until("the thread's id", |e| matches!(e, Event::SessionRekeyed { to, .. } if *to == thread));
    thread
}

#[test]
fn a_new_codex_session_s_first_prompt_names_its_thread_and_the_row_reads_the_name() {
    let (mut rig, codex) = rig(|_| Vec::new());
    let thread = started(&mut rig);
    rig.chat_until(&thread, "Codex keeping the name", |e| *e == ChatEvent::Named { name: RECORDED.into() });
    assert_eq!(names_set(&codex), [json!({"threadId": PARENT, "name": RECORDED})], "set once, on Codex's own thread");

    let log = rig.dirs().bin.join("title.jsonl");
    let lines = logged_until(&log, "the title ask", |l| asked(l, "generate_session_title"));
    let ask = lines.iter().find(|l| asked(l, "generate_session_title")).map(|l| l["request"].clone());
    assert_eq!(ask, Some(json!({"subtype": "generate_session_title", "description": PROMPT, "persist": false})));

    let rows = rig.sessions_until("the row by Codex's name", |rows| rows.iter().any(|r| r.id == thread && r.title == RECORDED));
    let row = rows.iter().find(|r| r.id == thread).unwrap_or_else(|| panic!("listed"));
    assert_eq!(row.provider, Provider::Codex);
    let failed = rig.seen.iter().any(|e| {
        matches!(e, Event::Failed { .. })
            || matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Failure { .. } | ChatEvent::Refused { .. }))
    });
    assert!(!failed, "nothing is said to the user");
}

#[test]
fn a_session_deleted_while_claude_is_asked_is_never_named() {
    let release = std::cell::RefCell::new(PathBuf::new());
    let (mut rig, codex) = rig(|dirs| {
        *release.borrow_mut() = fifo(&dirs.bin, "release");
        hold(RECORDED, &release.borrow())
    });
    let thread = started(&mut rig);
    logged_until(&rig.dirs().bin.join("title.jsonl"), "the title ask", |l| asked(l, "generate_session_title"));
    // A busy host refuses the delete: the turn ends first.
    rig.chat_until(&thread, "the turn's end", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
    rig.send(Command::Delete { sessions: vec![thread.clone()] });
    match rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) {
        Event::Deleted { sessions, refused, .. } => assert!(sessions == [thread.clone()] && refused.is_empty(), "{sessions:?} {refused:?}"),
        other => panic!("{other:?}"),
    }
    std::fs::write(release.into_inner(), "go\n").unwrap_or_else(|e| panic!("{e}"));
    // Claude answers now; the closed host drops it rather than write it.
    let named = ccm_core::timing::poll_until(Duration::from_millis(500), || !names_set(&codex).is_empty());
    assert!(!named, "the closed host wrote nothing: {:?}", names_set(&codex));
    assert!(!rig.seen.iter().any(|e| matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Named { .. }))));
}
