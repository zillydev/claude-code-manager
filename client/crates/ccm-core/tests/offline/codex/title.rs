//! An untitled Codex session's title, as the translator asks for it and sets it: a typed prompt long enough to name
//! asks at once, a short one waits for its turn's end and asks with the rollout, a resumed session asks with its
//! rollout, and the name Claude makes goes out as `thread/name/set` unless Codex already holds one, the user renamed
//! the session, or Claude's titling is switched off; `thread/name/updated` says the CLI holds a name.

use std::path::PathBuf;

use ccm_core::codex::Translator;
use ccm_core::driver::{DriverInput, DriverSpec, Placement, TitleAsk, TitleAsker, TitleFrom, TitleHint, Titled};
use ccm_core::store::SessionFile;
use ccm_domain::backend::TitleFailure;
use ccm_domain::backend::chat::{ChatEvent, PromptId};
use ccm_domain::session::Provider;
use serde_json::{Value, json};

use super::replay::spec;
use super::translate::{Open, ROLLOUT, THREAD, TURN, lines, sent};
use crate::sid;

const OPT_OUTS: [&str; 2] = ["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "CLAUDE_CODE_DISABLE_TERMINAL_TITLE"];
const LONG: &str = "Fix the flaky open snapshot wait in the Rune client";

/// A Claude whose environment says `env` of the opt-outs and nothing of this process's own.
fn asker(env: &[(&str, &str)]) -> TitleAsker {
    let env = env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    let claude = DriverSpec { program: PathBuf::from("claude"), env, env_remove: OPT_OUTS.map(str::to_owned).to_vec(), ..spec() };
    TitleAsker { claude, meta: None, codex_home: None }
}

fn titled_spec(resume: bool, asker: TitleAsker) -> DriverSpec {
    let session = if resume { sid(THREAD) } else { spec().session };
    DriverSpec { session, resume, title: Some(TitleHint { first_prompt: None, asker: Some(Box::new(asker)) }), ..spec() }
}

fn send(open: &mut Open, id: &str, text: &str) {
    open.input(DriverInput::Prompt { prompt: PromptId(id.into()), text: text.into(), images: Vec::new(), place: Placement::Turn });
}

fn turn_ends(open: &mut Open) {
    open.reply("turn/start", json!({"turn": {"id": TURN, "status": "inProgress"}}));
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed"}}));
}

fn answer(open: &mut Open, titled: Titled) {
    let out = open.t.titled(titled);
    open.keep(out);
}

fn names_set(open: &Open) -> Vec<Value> {
    open.written.iter().filter(|l| l["method"] == "thread/name/set").map(|l| l["params"].clone()).collect()
}

fn rollout() -> TitleFrom {
    TitleFrom::File(SessionFile { id: sid(THREAD), provider: Provider::Codex, path: ROLLOUT.into(), project: String::new() })
}

fn froms(asks: &[TitleAsk]) -> Vec<&TitleFrom> {
    asks.iter().map(|a| &a.from).collect()
}

#[test]
fn a_new_session_s_long_first_prompt_asks_at_once_and_its_name_is_set_as_codex_s_own() {
    let mut open = Open::new(titled_spec(false, asker(&[])));
    send(&mut open, "p1", &format!("  {LONG}\n"));
    assert_eq!(froms(&open.titles), [&TitleFrom::Prompt(LONG.into())], "asked as the turn starts, while Codex works");
    assert_eq!(open.titles[0].sessions, [spec().session, sid(THREAD)], "an alias under either id stands over the title");
    assert_eq!(open.titles[0].asker, asker(&[]));

    answer(&mut open, Titled::Name("Snapshot wait fix".into()));
    assert_eq!(names_set(&open), [json!({"threadId": THREAD, "name": "Snapshot wait fix"})]);
    open.reply("thread/name/set", json!({}));
    open.hear("thread/name/updated", json!({"threadId": THREAD, "threadName": "Snapshot wait fix"}));
    assert!(open.events.contains(&ChatEvent::Named { name: "Snapshot wait fix".into() }), "{:?}", open.events);

    turn_ends(&mut open);
    send(&mut open, "p2", LONG);
    assert_eq!(open.titles.len(), 1, "a titled session asks no more");
}

#[test]
fn a_short_prompt_waits_for_its_turn_s_end_and_the_asking_stops_after_three_answers_without_a_name() {
    let mut open = Open::new(titled_spec(false, asker(&[])));
    send(&mut open, "p1", "hi");
    assert!(open.titles.is_empty(), "too short to name: Claude is not asked");
    turn_ends(&mut open);
    assert_eq!(froms(&open.titles), [&rollout()], "the turn's end asks with the rollout's conversation");

    answer(&mut open, Titled::Failed(TitleFailure::TooShort));
    send(&mut open, "p2", LONG);
    assert_eq!(froms(&open.titles[1..]), [&TitleFrom::Prompt(LONG.into())], "the next typed prompt asks");
    answer(&mut open, Titled::Failed(TitleFailure::TimedOut));
    turn_ends(&mut open);
    assert_eq!(froms(&open.titles[2..]), [&rollout()]);
    answer(&mut open, Titled::Failed(TitleFailure::Failed("Claude returned no title".into())));

    send(&mut open, "p3", LONG);
    turn_ends(&mut open);
    assert_eq!(open.titles.len(), 3, "three answers without a name end the asking");
    assert!(names_set(&open).is_empty());
    assert!(!open.events.iter().any(|e| matches!(e, ChatEvent::Failure { .. } | ChatEvent::Refused { .. })), "never said");
}

#[test]
fn a_prompt_sent_while_an_ask_is_out_asks_nothing_more() {
    let mut open = Open::new(titled_spec(false, asker(&[])));
    send(&mut open, "p1", LONG);
    turn_ends(&mut open);
    send(&mut open, "p2", LONG);
    assert_eq!(open.titles.len(), 1);
}

#[test]
fn a_resumed_untitled_session_asks_with_its_rollout_at_its_first_prompt() {
    let mut open = Open::new(titled_spec(true, asker(&[])));
    send(&mut open, "p1", "ok");
    assert_eq!(froms(&open.titles), [&rollout()], "its earlier turns name it, however short the prompt");
    assert_eq!(open.titles[0].sessions, [sid(THREAD), sid(THREAD)]);
}

#[test]
fn claude_s_titling_switched_off_or_no_asker_asks_nothing() {
    for key in OPT_OUTS {
        for (value, asks) in [("1", false), ("true", false), ("0", true), ("false", true)] {
            let mut open = Open::new(titled_spec(false, asker(&[(key, value)])));
            send(&mut open, "p1", LONG);
            turn_ends(&mut open);
            assert_eq!(!open.titles.is_empty(), asks, "{key}={value}");
        }
    }
    // A named or forked session, or a provider whose CLI titles its own, starts with no asker.
    for title in [None, Some(TitleHint::default())] {
        let mut open = Open::new(DriverSpec { title, ..spec() });
        send(&mut open, "p1", LONG);
        turn_ends(&mut open);
        assert!(open.titles.is_empty());
    }
}

#[test]
fn a_name_codex_already_holds_a_rename_or_a_claude_that_cannot_answer_ends_the_asking_with_nothing_set() {
    let mut open = Open::new(titled_spec(false, asker(&[])));
    send(&mut open, "p1", LONG);
    open.hear("thread/name/updated", json!({"threadId": THREAD, "threadName": "Named in a terminal"}));
    answer(&mut open, Titled::Name("Too late".into()));
    turn_ends(&mut open);
    assert!(names_set(&open).is_empty(), "Codex's own name stands");
    assert_eq!(open.titles.len(), 1);

    for ended in [
        Titled::Aliased,
        Titled::Held,
        Titled::Failed(TitleFailure::OptedOut),
        Titled::Failed(TitleFailure::Missing),
        Titled::Failed(TitleFailure::SignedOut),
    ] {
        let mut open = Open::new(titled_spec(false, asker(&[])));
        send(&mut open, "p1", LONG);
        answer(&mut open, ended.clone());
        turn_ends(&mut open);
        send(&mut open, "p2", LONG);
        assert!(names_set(&open).is_empty() && open.titles.len() == 1, "{ended:?}");
    }
}

#[test]
fn an_empty_name_or_another_thread_s_names_nothing_and_a_refused_set_is_never_said() {
    let mut open = Open::new(titled_spec(false, asker(&[])));
    open.hear("thread/name/updated", json!({"threadId": THREAD, "threadName": null}));
    open.hear("thread/name/updated", json!({"threadId": "019-agent", "threadName": "A subagent"}));
    assert!(!open.events.iter().any(|e| matches!(e, ChatEvent::Named { .. })));
    send(&mut open, "p1", LONG);
    assert_eq!(open.titles.len(), 1, "still untitled");

    answer(&mut open, Titled::Name("Snapshot wait fix".into()));
    open.refuse("thread/name/set", "no rollout found for thread id 019-thread");
    assert!(!open.events.iter().any(|e| matches!(e, ChatEvent::Failure { .. } | ChatEvent::Refused { .. } | ChatEvent::Named { .. })));
}

#[test]
fn a_prompt_held_until_the_thread_opens_asks_once_it_has() {
    let mut t = Translator::new(titled_spec(false, asker(&[])));
    let mut written = lines(&t.start());
    let early =
        t.input(DriverInput::Prompt { prompt: PromptId("early".into()), text: LONG.into(), images: Vec::new(), place: Placement::Turn }, 0);
    assert!(early.unwrap_or_else(|e| panic!("{e}")).title.is_none(), "no thread to name yet");
    let mut asked = Vec::new();
    for (method, result) in [
        ("initialize", json!({})),
        ("thread/start", json!({"thread": {"id": THREAD, "path": ROLLOUT}})),
        ("model/list", json!({"data": [], "nextCursor": null})),
    ] {
        let id = sent(&written, method)["id"].clone();
        let out = t.on_line(&json!({"id": id, "result": result}).to_string(), 0);
        written.extend(lines(&out));
        asked.extend(out.title);
    }
    assert_eq!(froms(&asked), [&TitleFrom::Prompt(LONG.into())], "the held prompt's turn asks as it starts");
}

#[test]
fn only_a_new_or_an_unnamed_unforked_session_is_one_to_title() {
    use crate::store::codex::{FORK, PARENT, codex_home};
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let home = codex_home(dir.path(), &["fork", "commands"]);
    let named = "01a24c05-d534-7320-9a90-502c272b95e4";
    assert!(ccm_core::codex::untitled(&home, &sid("minted-by-the-client"), false), "a new session");
    assert!(ccm_core::codex::untitled(&home, &sid(PARENT), true), "resumed, never named");
    assert!(!ccm_core::codex::untitled(&home, &sid(named), true), "named in session_index.jsonl");
    assert!(!ccm_core::codex::untitled(&home, &sid(FORK), true), "a fork is titled from its own turns");
}
