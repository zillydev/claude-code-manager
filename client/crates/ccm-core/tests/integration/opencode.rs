//! OpenCode on the installed binary, whose one vendor is a scripted model: every prompt says what the model answers, so each
//! turn needs no account and goes one way. The service is the sandbox's own, on a port of its own. What other programs do to it
//! (a crash, a stop, `opencode run`, another window's prompts) is done to it here.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::Duration;

use ccm_core::process::process_alive;
use ccm_core::timing::poll_until;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId, PromptStage, RunState, SendMode};
use ccm_domain::backend::request::{Answer, PermissionKind, RequestAnswer, RequestBody, RequestCard};
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};
use ccm_domain::machines::host::ViewItem;
use ccm_domain::{Command, Event, Provider, SessionId};
use claude_code_manager_core::process::arguments;
use claude_code_manager_core::store::opencode::testkit::model::Say;
use claude_code_manager_core::store::opencode::testkit::{self};
use serde_json::{Value, json};

use crate::rig::Rig;

const NOTHING: Value = Value::Null;

fn text(text: &str) -> Vec<Say> {
    vec![Say::text(text)]
}

fn shell(command: &str) -> Vec<Say> {
    vec![Say::call("shell", json!({ "command": command, "description": "x" }))]
}

/// A command that says `word` and goes on until the test makes the file `go` in its folder.
fn held(word: &str) -> Vec<Say> {
    shell(&format!("echo {word}; until [ -e go ]; do sleep 0.05; done; rm go; echo {word}-done"))
}

fn slow(parts: usize) -> Vec<Say> {
    vec![Say::Slow { parts, gap_ms: 100 }]
}

fn go(rig: &Rig) {
    std::fs::write(rig.cwd.join("go"), "").unwrap();
}

fn printed(word: &str) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::ToolOutputDelta { text, .. } if text.contains(word))
}

fn staged(rig: &mut Rig, from: usize, prompt: &PromptId, stage: PromptStage) -> usize {
    rig.chat_wait_at(from, &format!("{stage:?} for {}", prompt.0), |e| *e == ChatEvent::Prompt { prompt: prompt.clone(), stage }).0
}

/// The next turn's end at or after `from`: where it is, whether it was stopped, and its last text.
fn ended(rig: &mut Rig, from: usize) -> (usize, bool, String) {
    let (at, env) = rig.chat_wait_at(from, "the turn's end", |e| matches!(e, ChatEvent::TurnEnded { .. }));
    let ChatEvent::TurnEnded { ok, interrupted, text, .. } = env.event else { panic!("not a TurnEnded") };
    assert!(ok, "the turn failed: {:#?}", rig.chats(from));
    (at, interrupted, text.unwrap_or_default())
}

fn card(rig: &mut Rig, from: usize) -> (usize, RequestCard) {
    let (at, env) = rig.chat_wait_at(from, "a card", |e| matches!(e, ChatEvent::Request { .. }));
    let ChatEvent::Request { card } = env.event else { panic!("not a Request") };
    (at + 1, card)
}

fn permit(rig: &Rig, card: &RequestCard, kind: PermissionKind, reason: Option<&str>) {
    let RequestBody::Permission(permission) = &card.body else { panic!("not a permission card: {card:#?}") };
    let option = permission.options.iter().find(|o| o.kind == kind).unwrap_or_else(|| panic!("no {kind:?}: {card:#?}")).id.clone();
    let answer = RequestAnswer::Permit { option, reason: reason.map(str::to_owned) };
    rig.chat(ChatCommand::Answer { request: card.id.clone(), answer });
}

fn auto_approve_off(rig: &mut Rig) {
    let mut settings = Config::default();
    settings.sessions.opencode.auto_approve = false;
    let saving = rig.mark();
    rig.send(Command::SaveSettings(settings));
    rig.wait(saving, "the settings saved", |e| matches!(e, Event::Settings(c) if !c.sessions.opencode.auto_approve));
}

/// What a transcript's prompts, replies and calls say; a prompt without its script.
fn said(transcript: &Transcript) -> String {
    let mut out = String::new();
    for turn in &transcript.turns {
        match &turn.kind {
            TurnKind::User { text, .. } => out += &format!("> {}\n", text.split(" @@").next().unwrap_or_default()),
            TurnKind::Assistant { blocks, .. } => {
                for block in blocks {
                    match block {
                        Block::Text { text } => out += &format!("{text}\n"),
                        Block::ToolCall { name, result, .. } => out += &format!("{name}: {:?}\n", result.as_ref().map(|r| &r.text)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The transcript once it holds `last`, with which a window that heard it all draws nothing below it.
fn settled(rig: &mut Rig, last: &str) -> String {
    let transcript = rig.transcript(1, last, |t| said(t).contains(last));
    let live = rig.live();
    let view = live.view(&transcript.turns);
    let below: Vec<_> = view.iter().filter(|item| !matches!(item, ViewItem::Turn(_))).collect();
    assert!(below.is_empty(), "the live fold draws below the stored transcript: {below:#?}");
    said(&transcript)
}

/// Another OpenCode window's prompt to the session.
fn terminal(rig: &Rig, prompt: &str, answers: &[&[Say]]) {
    let text = format!("{prompt}{}", testkit::model::script(answers));
    let (status, said) = rig.opencode().ask("POST", &format!("/api/session/{}/prompt", rig.session()), &json!({ "text": text }));
    assert_eq!(status, 200, "{said}");
}

/// What the service has of the session: whether it works on it, how many prompts wait for it, and its permission rules.
fn at_the_service(rig: &Rig) -> (bool, usize, usize) {
    let get = |path: &str| rig.opencode().ask("GET", path, &NOTHING).1;
    let id = rig.session();
    let count = |list: &Value| list.as_array().map_or(0, Vec::len);
    let active = get("/api/session/active");
    (
        active.get(id.as_str()).is_some(),
        count(&get(&format!("/api/session/{id}/inbox"))),
        count(&get(&format!("/api/session/{id}"))["permissions"]),
    )
}

/// The reason a prompt that was not taken comes back with, which the test asked for.
fn turned_down(rig: &mut Rig, from: usize) -> String {
    let (at, env) = rig.chat_wait_at(from, "a reason", |e| {
        matches!(e, ChatEvent::Refused { .. } | ChatEvent::Failure { .. }) || matches!(e, ChatEvent::Exit { exit } if exit.at_start)
    });
    rig.asked_for(at);
    match env.event {
        ChatEvent::Refused { reason, .. } => reason,
        ChatEvent::Failure { failure } => failure.message,
        ChatEvent::Exit { exit } => exit.stderr_tail.join("\n"),
        other => panic!("no reason: {other:?}"),
    }
}

pub fn cards_and_a_question() {
    let mut rig =
        Rig::on_opencode("opencode cards", json!({ "permissions": [{ "action": "shell", "resource": "rm *", "effect": "deny" }] }));
    auto_approve_off(&mut rig);
    let option = |label: &str| json!({ "label": label, "description": "" });
    let ask = json!({ "questions": [
        { "header": "Color", "question": "Which color?", "options": [option("Red"), option("Blue")] },
        { "header": "Size", "question": "Which sizes?", "multiple": true, "options": [option("S"), option("XL")] },
    ] });
    let answers = [shell("echo one"), shell("echo two"), shell("rm nothing"), vec![Say::call("question", ask)], text("All asked.")];
    let from = rig.mark();
    rig.ask("Ask me", &answers.each_ref().map(Vec::as_slice), SendMode::Queue);

    let (at, one) = card(&mut rig, from);
    rig.chat_wait(from, "waiting on the card", |e| *e == ChatEvent::Run { run: RunState::RequiresAction });
    permit(&rig, &one, PermissionKind::RejectOnce, Some("use printf instead"));
    let (at, two) = card(&mut rig, at);
    permit(&rig, &two, PermissionKind::AllowOnce, None);
    // The user's own rule refuses the third without a card.
    let (at, three) = card(&mut rig, at);
    let RequestBody::Questions { questions } = &three.body else { panic!("not a question: {three:#?}") };
    let answer = |chosen: &[&str], typed: Option<&str>| Answer {
        chosen: chosen.iter().map(|c| (*c).to_owned()).collect(),
        typed: typed.map(Into::into),
    };
    let answers = vec![(questions[0].key.clone(), answer(&[], Some("Green"))), (questions[1].key.clone(), answer(&["S", "XL"], None))];
    rig.chat(ChatCommand::Answer { request: three.id.clone(), answer: RequestAnswer::Answers { answers } });
    assert_eq!(ended(&mut rig, at).2, "All asked.");

    let said = settled(&mut rig, "All asked.");
    for words in ["use printf instead", "two", "Green"] {
        assert!(said.contains(words), "{words}: {said}");
    }
    assert!(at_the_service(&rig).2 >= 3, "ccm's rules are on the session while it hosts it");
    close(&mut rig);
    assert_eq!(at_the_service(&rig), (false, 0, 0), "and go with it");
    rig.finish();
}

fn close(rig: &mut Rig) {
    let from = rig.mark();
    rig.chat(ChatCommand::Close { force: true });
    let exit = rig.chat_wait(from, "the host's exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(&exit.event, ChatEvent::Exit { exit } if exit.closed), "{exit:#?}");
}

pub fn steers_queues_and_sends_now() {
    let mut rig = Rig::on_opencode("opencode steer and queue", NOTHING);
    let from = rig.mark();
    let first = rig.ask("Work", &[&held("first"), &text("Never said.")], SendMode::Queue);
    rig.chat_wait(from, "the command", printed("first"));
    let steer = rig.ask("Steer", &[&text("Steered.")], SendMode::Steer);
    staged(&mut rig, from, &steer, PromptStage::Steering);
    let queued = rig.ask("Later", &[&text("Later it is.")], SendMode::Queue);
    staged(&mut rig, from, &queued, PromptStage::Queued);
    assert_eq!(at_the_service(&rig).1, 1, "the steer waits there, and the queued prompt here");
    go(&rig);
    let (end, _, last) = ended(&mut rig, from);
    assert_eq!(last, "Steered.", "one turn holds the steer");
    let taken = staged(&mut rig, from, &steer, PromptStage::Steered);
    assert!(taken < end);
    let (end, _, last) = ended(&mut rig, end + 1);
    assert_eq!(last, "Later it is.");
    staged(&mut rig, from, &first, PromptStage::Completed);
    staged(&mut rig, from, &queued, PromptStage::Completed);

    rig.ask("Count", &[&slow(300)], SendMode::Queue);
    rig.chat_wait(end + 1, "the count", |e| matches!(e, ChatEvent::Delta { .. }));
    let now = rig.ask("Now", &[&text("At once.")], SendMode::Interrupt);
    let (stopped, interrupted, _) = ended(&mut rig, end + 1);
    assert!(interrupted, "sending now stops the turn");
    assert_eq!(ended(&mut rig, stopped + 1).2, "At once.");
    staged(&mut rig, stopped, &now, PromptStage::Completed);
    let said = settled(&mut rig, "At once.");
    let order = ["> Work", "> Steer", "Steered.", "> Later", "> Count", "> Now"].map(|words| said.find(words));
    assert!(order.is_sorted() && order.iter().all(Option::is_some), "{order:?}: {said}");
    rig.finish();
}

/// A terminal's turn in the same session is shown and asked about, and what is left of it when the chat closes goes on.
pub fn a_terminals_prompts() {
    let mut rig =
        Rig::on_opencode("opencode beside a terminal", json!({ "permissions": [{ "action": "shell", "resource": "*", "effect": "ask" }] }));
    let from = rig.mark();
    rig.ask("Ours", &[&shell("echo ours"), &text("Ours is done.")], SendMode::Queue);
    let (end, ..) = ended(&mut rig, from);
    assert!(!rig.chats(from).iter().any(|e| matches!(e.event, ChatEvent::Request { .. })), "ccm answers for its own turn");

    terminal(&rig, "Theirs", &[&shell("echo theirs"), &text("Theirs is done.")]);
    let (at, asked) = card(&mut rig, end + 1);
    permit(&rig, &asked, PermissionKind::AllowOnce, None);
    let (end, _, last) = ended(&mut rig, at);
    assert_eq!(last, "Theirs is done.");

    rig.ask("Ours again", &[&held("ours"), &text("Never said.")], SendMode::Queue);
    rig.chat_wait(end + 1, "our command", printed("ours"));
    terminal(&rig, "And theirs", &[&shell("echo both"), &text("Both are done.")]);
    go(&rig);
    let (_, shared) = card(&mut rig, end + 1);
    close(&mut rig);
    assert!(at_the_service(&rig).0, "a turn that holds their prompt is theirs too");
    let path = format!("/api/session/{}/permission/{}/reply", rig.session(), shared.id);
    assert_eq!(rig.opencode().ask("POST", &path, &json!({ "decision": "once" })).0, 204);
    let transcript = rig.transcript(1, "their answer", |t| said(t).contains("Both are done."));
    assert!(said(&transcript).contains("theirs"), "{}", said(&transcript));
    rig.finish();
}

pub fn goes_on_after_a_crash() {
    let mut rig = Rig::on_opencode("opencode crash", NOTHING);
    let from = rig.mark();
    let prompt =
        rig.ask("Work", &[&shell("echo first; sleep 60"), &shell("echo own=$CCM_SESSION_ID"), &text("Whole again.")], SendMode::Queue);
    rig.chat_wait(from, "the command", printed("first"));
    let service = rig.opencode().pid();
    rig.opencode().crash();
    let restarting =
        |e: &ChatEvent| matches!(e, ChatEvent::Activity { activity } if activity.retry_cause.as_deref() == Some("service_restarting"));
    rig.chat_wait(from, "that ccm starts it again", restarting);
    let (_, interrupted, last) = ended(&mut rig, from);
    assert_eq!((interrupted, last.as_str()), (false, "Whole again."));
    staged(&mut rig, from, &prompt, PromptStage::Completed);
    assert_ne!(rig.opencode().pid(), service);
    let runs = rig.chats(from).iter().filter(|e| e.event == ChatEvent::Run { run: RunState::Running }).count();
    assert_eq!(runs, 1, "one turn across the crash: {:#?}", rig.chats(from));
    let said = settled(&mut rig, "Whole again.");
    assert!(said.contains(&format!("own={}", rig.session())), "its environment came back before the next command: {said}");
    rig.finish();
}

pub fn a_stop_outlives_a_crash() {
    let mut rig = Rig::on_opencode("opencode crash in a stop", NOTHING);
    let from = rig.mark();
    // The command says that it is being stopped and goes on, so the service dies in the middle of it.
    let stubborn = "trap ': > stopping' TERM INT; echo first; for i in 1 2 3 4 5 6; do sleep 0.5; done";
    let answers = [&shell(stubborn)[..], &shell("echo SECOND"), &text("Ran on.")];
    let prompt = rig.ask("Work", &answers, SendMode::Queue);
    rig.chat_wait(from, "the command", printed("first"));
    rig.chat(ChatCommand::Stop);
    assert!(poll_until(ccm_core::timing::REAL_CLI_EVENT, || rig.cwd.join("stopping").exists()), "the stop never reached the command");
    rig.opencode().crash();
    assert!(ended(&mut rig, from).1, "the turn ends as stopped");
    staged(&mut rig, from, &prompt, PromptStage::Completed);
    assert!(poll_until(ccm_core::timing::REAL_CLI_EVENT, || !at_the_service(&rig).0), "the service rests");
    let after = rig.ask("After", &[&text("After it.")], SendMode::Queue);
    let sent = rig.mark();
    staged(&mut rig, sent, &after, PromptStage::Completed);
    let said = settled(&mut rig, "After it.");
    assert!(!said.contains("SECOND") && !said.contains("Ran on."), "{said}");
    rig.finish();
}

pub fn a_stopped_service_waits_for_a_send() {
    let mut rig = Rig::on_opencode("opencode service stop", NOTHING);
    let from = rig.mark();
    let first = rig.ask("Work", &[&shell("echo first; sleep 60"), &text("Went on.")], SendMode::Queue);
    rig.chat_wait(from, "the command", printed("first"));
    rig.opencode().service("stop");
    let paused =
        |e: &ChatEvent| matches!(e, ChatEvent::Activity { activity } if activity.retry_cause.as_deref() == Some("service_stopped"));
    let (at, _) = rig.chat_wait_at(from, "that the service is stopped", paused);
    // Longer than ccm takes to start one that crashed.
    assert!(!poll_until(Duration::from_secs(3), || rig.opencode().registered().is_some()), "ccm leaves it stopped");
    rig.drain();
    let over = |e: &ChatEvent| matches!(e, ChatEvent::TurnEnded { .. } | ChatEvent::Exit { .. });
    assert!(!rig.chats(at).iter().any(|e| over(&e.event)), "and the turn open: {:#?}", rig.chats(at));
    let second = rig.ask("Then", &[&text("Then this.")], SendMode::Queue);
    staged(&mut rig, at, &first, PromptStage::Completed);
    staged(&mut rig, at, &second, PromptStage::Completed);
    let said = settled(&mut rig, "Then this.");
    assert!(said.contains("Went on."), "{said}");
    rig.finish();
}

/// `opencode run` in a terminal: first with no service up, so that a start would run its turn twice, then in the session itself.
pub fn stays_out_of_another_programs_turn() {
    let mut rig = Rig::on_opencode_later("opencode beside opencode run", NOTHING);
    let run = |rig: &Rig, args: &[&str]| {
        let prompt = format!("Work{}", testkit::model::script(&[&held("theirs"), &text("Run is done.")]));
        let args: Vec<&str> = ["run", "--auto"].into_iter().chain(args.iter().copied()).chain([prompt.as_str()]).collect();
        let child = rig.opencode().terminal(&rig.cwd, &args).stdout(Stdio::piped()).spawn().unwrap();
        let db = &rig.opencode().home.db;
        let busy = "select count(*) from session_part where type = 'tool' and json_extract(data, '$.state.status') = 'running'";
        assert!(poll_until(ccm_core::timing::REAL_CLI_EVENT, || count(db, busy) == 1), "its command never ran");
        child
    };
    // Its turn ends with its last words. The program itself may take seconds more.
    let over = |rig: &Rig, child: &mut Child| {
        go(rig);
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
        assert!(lines.any(|line| line.contains("Run is done.")), "it never said so");
    };

    let mut first = run(&rig, &[]);
    let from = rig.mark();
    rig.chat(ChatCommand::SetProvider { provider: Provider::OpenCode });
    rig.ask("Mine", &[&text("Mine.")], SendMode::Queue);
    let why = turned_down(&mut rig, from);
    assert!(why.contains(&format!("OpenCode is working in another program {}", told(&first))), "{why}");
    assert!(rig.opencode().registered().is_none(), "nothing was started");
    over(&rig, &mut first);
    let from = rig.mark();
    rig.ask("Mine", &[&text("Mine.")], SendMode::Queue);
    assert_eq!(ended(&mut rig, from).2, "Mine.");

    let id = rig.session().to_string();
    let mut second = run(&rig, &["--standalone", "--session", &id]);
    let from = rig.mark();
    rig.ask("Mine too", &[&text("Mine too.")], SendMode::Queue);
    let why = turned_down(&mut rig, from);
    assert!(why.contains(&format!("OpenCode is working on this session in another program {}", told(&second))), "{why}");
    over(&rig, &mut second);
    let from = rig.mark();
    rig.ask("Mine too", &[&text("Mine too.")], SendMode::Queue);
    assert_eq!(ended(&mut rig, from).2, "Mine too.");
    for mut run in [first, second] {
        run.kill().unwrap();
        run.wait().unwrap();
    }
    rig.finish();
}

/// How a refusal names the `run` at `child`, by the program found here: the desktop app's has a name of its own.
fn told(child: &Child) -> String {
    let line = arguments(child.id() as i32);
    let program = Path::new(line.first().unwrap()).file_name().unwrap().display();
    format!("({program} run, pid {})", child.id())
}

fn count(db: &Path, sql: &str) -> i64 {
    let read = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY);
    read.and_then(|db| db.query_row(sql, [], |row| row.get(0))).unwrap_or(0)
}

pub fn a_dropped_connection_changes_nothing() {
    let mut rig = Rig::on_opencode_later("opencode dropped connection", NOTHING);
    let tee = rig.opencode().behind_a_tee();
    rig.chat(ChatCommand::SetProvider { provider: Provider::OpenCode });
    let from = rig.mark();
    let prompt = rig.ask("Work", &[&held("first"), &slow(12), &text("The end.")], SendMode::Queue);
    rig.chat_wait(from, "the command", printed("first"));
    tee.drop_streams();
    go(&rig);
    rig.chat_wait(from, "the count", |e| matches!(e, ChatEvent::Delta { text, .. } if text.contains("part2")));
    tee.drop_streams();
    ended(&mut rig, from);
    staged(&mut rig, from, &prompt, PromptStage::Completed);
    let runs = rig.chats(from).iter().filter(|e| e.event == ChatEvent::Run { run: RunState::Running }).count();
    assert_eq!(runs, 1, "one turn: {:#?}", rig.chats(from));
    let whole: String = (0..12).map(|n| format!("part{n} ")).collect();
    let said = settled(&mut rig, "part11");
    assert!(said.contains(&whole) && said.contains("first-done"), "{said}");
    rig.finish();
}

pub fn forks_and_archives() {
    let mut rig = Rig::on_opencode("opencode fork and archive", NOTHING);
    auto_approve_off(&mut rig);
    for word in ["One", "Two"] {
        let from = rig.mark();
        rig.ask(word, &[&text(&format!("{word} it is."))], SendMode::Queue);
        ended(&mut rig, from);
    }
    let parent = rig.session();
    let transcript = rig.transcript(1, "both replies", |t| t.turns.iter().filter(|t| t.fork_uuid.is_some()).count() == 2);
    let point = transcript.turns.iter().find_map(|t| t.fork_uuid.clone()).unwrap();
    let fork = rig.fork(&parent, point);
    let (_, made) = rig.opencode().ask("GET", &format!("/api/session/{fork}"), &NOTHING);
    assert!(made["permissions"].as_array().is_none_or(Vec::is_empty), "ccm's rules stay the parent's: {made}");

    let deleting = rig.mark();
    rig.send(Command::Delete { sessions: vec![parent.clone()] });
    let at = rig.wait(deleting, "the delete", |e| matches!(e, Event::Deleted { .. }));
    let Event::Deleted { sessions, refused, .. } = rig.seen[at].clone() else { panic!("not a Deleted") };
    assert_eq!((sessions, refused), (vec![parent.clone()], Vec::new()));
    let (_, kept) = rig.opencode().ask("GET", &format!("/api/session/{parent}"), &NOTHING);
    assert!(kept["time"]["archived"].is_number(), "OpenCode archives it: {kept}");
    let listing = rig.mark();
    rig.send(Command::LoadSessions);
    let lists = |rows: &[ccm_domain::SessionRow], id: &SessionId| rows.iter().any(|row| row.id == *id);
    rig.wait(listing, "the list without the parent", |e| matches!(e, Event::Sessions(rows) if lists(rows, &fork) && !lists(rows, &parent)));

    rig.follow(fork);
    let from = rig.mark();
    rig.ask("Three", &[&text("Three it is.")], SendMode::Queue);
    ended(&mut rig, from);
    let transcript = rig.transcript(2, "the fork's own reply", |t| said(t).contains("Three it is."));
    let said = said(&transcript);
    assert!(said.contains("One it is.") && !said.contains("Two"), "the fork ends where it was cut: {said}");
    rig.finish();
}

pub fn starts_over_a_dead_services_state_file() {
    let mut rig = Rig::on_opencode("opencode stale state file", NOTHING);
    let from = rig.mark();
    rig.ask("One", &[&text("One.")], SendMode::Queue);
    ended(&mut rig, from);
    close(&mut rig);
    let dead = rig.opencode().pid();
    rig.opencode().crash();
    assert!(testkit::state_file(&rig.opencode().home).exists());
    let from = rig.mark();
    rig.ask("Two", &[&text("Two.")], SendMode::Queue);
    assert_eq!(ended(&mut rig, from).2, "Two.");
    assert_ne!(rig.opencode().pid(), dead);
    rig.finish();
}

pub fn only_listed_picks_are_sent() {
    let mut rig = Rig::on_opencode("opencode picks", NOTHING);
    rig.chat(ChatCommand::SetModel { model: Some("stub/wide".into()) });
    rig.chat(ChatCommand::SetEffort { effort: Some("max".into()) });
    let from = rig.mark();
    rig.ask("One", &[&text("One.")], SendMode::Queue);
    let head = rig.chat_wait(from, "the reply's head", |e| matches!(e, ChatEvent::StreamStart { .. }));
    let ChatEvent::StreamStart { model, effort, .. } = head.event else { panic!("not a StreamStart") };
    assert_eq!((model.as_deref(), effort.as_deref()), (Some("stub/wide"), Some("max")));
    ended(&mut rig, from);
    let from = rig.mark();
    rig.chat(ChatCommand::SetEffort { effort: Some("high".into()) });
    let runs_on = |e: &ChatEvent, effort: &str| matches!(e, ChatEvent::Settings(s) if s.model.as_deref() == Some("stub/wide") && s.effort.as_deref() == Some(effort));
    rig.chat_wait(from, "the new level", |e| runs_on(e, "high"));
    rig.chat(ChatCommand::SetModel { model: Some("stub/nothing".into()) });
    turned_down(&mut rig, from);
    let id = rig.session();
    let (_, kept) = rig.opencode().ask("GET", &format!("/api/session/{id}"), &NOTHING);
    assert_eq!(
        (&kept["model"]["id"], &kept["model"]["variant"]),
        (&json!("wide"), &json!("high")),
        "the session keeps what it had: {kept}"
    );
    rig.finish();
}

/// A close in mid-turn stops what is ours and nothing else: the service is the user's.
pub fn a_close_leaves_nothing_of_ours() {
    let mut rig = Rig::on_opencode("opencode close", NOTHING);
    let from = rig.mark();
    rig.ask("Work", &[&shell("echo first; sleep 60"), &text("Never said.")], SendMode::Queue);
    rig.chat_wait(from, "the command", printed("first"));
    let steer = rig.ask("Steer", &[&text("Never said.")], SendMode::Steer);
    staged(&mut rig, from, &steer, PromptStage::Steering);
    let service = rig.opencode().pid();
    close(&mut rig);
    assert_eq!(at_the_service(&rig), (false, 0, 0));
    assert!(process_alive(service), "the service outlives the chat");
    rig.finish();
}

/// Set for the run of `refused_in_a_sandbox` inside `sandbox-exec`.
const INSIDE: &str = "CCM_LIVE_SANDBOXED";

/// Whatever a sandboxed ccm starts stays in its sandbox, and the service is the user's terminals' too.
pub fn refused_in_a_sandbox(name: &str) {
    if std::env::var_os(INSIDE).is_none() {
        let this = std::env::current_exe().unwrap();
        let mut again = std::process::Command::new("/usr/bin/sandbox-exec");
        again.args(["-p", "(version 1)(allow default)"]).arg(this).args(["--ignored", "--exact", name]).env(INSIDE, "1");
        let out = again.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&out.stderr));
        return;
    }
    let mut rig = Rig::on_opencode_later("opencode in a sandbox", NOTHING);
    rig.chat(ChatCommand::SetProvider { provider: Provider::OpenCode });
    let from = rig.mark();
    rig.ask("Work", &[&text("Never said.")], SendMode::Queue);
    let why = turned_down(&mut rig, from);
    assert!(why.contains("ccm's daemon runs inside a sandbox"), "{why}");
    assert!(rig.opencode().registered().is_none());
    rig.finish();
}

/// The rows a test writes, and the queries they prove, are for the tables OpenCode has.
pub fn stores_in_the_tables_the_testkit_writes() {
    let mut rig = Rig::on_opencode("opencode tables", NOTHING);
    let from = rig.mark();
    rig.ask("One", &[&text("One.")], SendMode::Queue);
    ended(&mut rig, from);
    let columns = |db: &rusqlite::Connection, table: &str| -> Vec<String> {
        let mut asked = db.prepare(&format!("pragma table_info({table})")).unwrap();
        let rows = asked.query_map([], |row| {
            let (name, kind, required, key): (String, String, bool, i64) = (row.get(1)?, row.get(2)?, row.get(3)?, row.get(5)?);
            Ok(format!("{name} {kind} required={required} key={key}"))
        });
        rows.unwrap().map(Result::unwrap).collect()
    };
    let written = testkit::Store::of(&[]).writer;
    let own = rusqlite::Connection::open_with_flags(&rig.opencode().home.db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut tables = written.prepare("select name from sqlite_master where type = 'table'").unwrap();
    let tables: Vec<String> = tables.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
    assert!(tables.len() >= 4, "{tables:?}");
    for table in tables {
        let version = rig.opencode().registered().and_then(|service| service.version);
        assert_eq!(
            columns(&own, &table),
            columns(&written, &table),
            "OpenCode {version:?} has another {table} than crates/core/testdata/opencode/schema.sql (right): check store/opencode/ against it, \
             then copy the new text there"
        );
    }
    rig.finish();
}

/// The one test that signs in, with a key of OpenCode's own vendor, and runs on the model OpenCode itself would pick.
pub fn answers_on_a_real_model(key: &str) {
    let mut rig = Rig::signed_in_to_opencode("opencode on a real model", key);
    let from = rig.mark();
    rig.prompt("Reply with exactly: ok");
    let (end, _, last) = ended(&mut rig, from);
    assert!(last.to_lowercase().contains("ok"), "{last:?}");
    assert!(rig.streamed(from, end).to_lowercase().contains("ok"));
    let head =
        rig.chats(from).into_iter().find_map(|e| if let ChatEvent::StreamStart { model, .. } = &e.event { model.clone() } else { None });
    eprintln!("live: opencode answered on {}", head.unwrap_or_default());
    rig.finish();
}
