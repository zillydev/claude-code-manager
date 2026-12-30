//! Only a focused window at the bottom of a session's newest transcript reads it. A reply ending anywhere else is unread
//! in the sidebar, the daemon's marks and the status file, and ↓ counts it and leads to it.

use std::collections::BTreeMap;

use ccm_core::{Backend, Command, Event};
use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{Activity, ChatCommand, ChatEnvelope, ChatEvent, HostPhase, PromptId, RunState, SendMode};
use ccm_domain::machines::queue::WAITING_TASKS;
use ccm_domain::{SessionId, SessionState};
use ccm_ui::WindowShell;
use rune::Runtime;

use super::{at_bottom, drawn_rows, open, viewport, wheel};
use crate::chat::enter;
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, click, elements, prompt, rect, settle, type_text};
use crate::test_app::{NOW_MS, exchange};

/// The session read here, and another to switch to.
pub const READ: &str = "inbox/store";
const OTHER: &str = "inbox/login";
const SHORT: &str = "Done.";
const SIZE: (f32, f32) = (1100.0, 560.0);
const BADGE: &str = "jump-unread-badge";
/// Far enough to reach either end of a session here.
const FAR: f32 = 40_000.0;

/// A reply taller than the window.
fn tall() -> String {
    (0..60).map(|n| format!("Paragraph {n} of a reply that runs well past one window.\n\n")).collect()
}

/// The status file published, and `READ` with enough read exchanges to scroll.
pub fn seed() -> Seed {
    Seed::new().size(SIZE).settings(|c| c.integrations.publish_status = true).copy(|root, ids| {
        for n in 0..12 {
            exchange(root, &ids[READ], NOW_MS - 3_600_000 + n * 60_000, None, "A read reply.\n\nIts second paragraph.");
        }
    })
}

/// `READ` open at its bottom, then scrolled up.
fn scrolled_up(seed: Seed) -> TestApp {
    let mut app = seed.start();
    open(&mut app, READ);
    assert!(at_bottom(&app.rt));
    wheel(&mut app.rt, 600.0);
    assert!(!at_bottom(&app.rt));
    app
}

fn unread(app: &TestApp) -> bool {
    app.rt.state.session().data().unread(&app.listed(READ))
}

/// The sidebar row's status label.
fn dot(app: &TestApp) -> String {
    elements(&app.rt).label_in(&app.row(READ), "status").unwrap_or_default().to_owned()
}

fn badge(rt: &Runtime<WindowShell>) -> Option<String> {
    elements(rt).texts_under(BADGE).first().map(|t| (*t).to_owned())
}

fn arrow_says(rt: &Runtime<WindowShell>) -> String {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("jump-latest")).and_then(|e| e.label).unwrap_or_default()
}

/// `READ`'s state in the status file after a pass of the poller.
fn published(app: &TestApp) -> Option<String> {
    app.backend.poll_now();
    let text = std::fs::read_to_string(app.config.path().join("session-status.json")).ok()?;
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
    doc["sessions"][app.id(READ)]["state"].as_str().map(str::to_owned)
}

fn read_in_daemon(app: &TestApp) -> bool {
    let marks: BTreeMap<SessionId, i64> = app.backend.viewed();
    marks.get(&app.sid(READ)).copied() >= app.listed(READ).last_event_ms
}

/// The daemon takes the window's reports on its own thread, so its side is waited for.
#[track_caller]
fn assert_unread(app: &TestApp, count: &str) {
    assert!(unread(app), "the window's own mark");
    assert_eq!(dot(app), "unread");
    let told = ccm_core::timing::poll_until(crate::test_app::NEVER, || published(app).as_deref() == Some("unread"));
    assert!(told, "session-status.json follows: {:?}", published(app));
    assert!(!read_in_daemon(app), "viewed.json stops before the reply");
    assert_eq!(badge(&app.rt).as_deref(), Some(count));
}

#[track_caller]
fn assert_read(app: &TestApp) {
    assert!(!unread(app), "the window's own mark");
    assert_eq!(dot(app), "idle");
    assert_eq!(badge(&app.rt), None);
    let told = ccm_core::timing::poll_until(crate::test_app::NEVER, || read_in_daemon(app) && published(app).is_none());
    assert!(told, "viewed.json and session-status.json follow: {:?}", published(app));
}

/// A prompt sent to `READ` from this window, under a uuid as the box gives it, which its CLI writes the prompt's line by.
fn send(app: &TestApp) -> PromptId {
    send_text(app, "Fix it without a retry.")
}

fn send_text(app: &TestApp, text: &str) -> PromptId {
    let (session, window, prompt) = (app.sid(READ), app.rt.state.key().to_string(), ccm_core::hosts::new_prompt_id());
    let command = ChatCommand::Send { prompt: prompt.clone(), text: text.to_owned(), images: Vec::new(), mode: SendMode::Queue };
    app.backend.send(Command::Chat { session, window, command });
    prompt
}

/// How far the first unread reply's top is under the viewport's.
fn first_unread_y(app: &TestApp) -> f32 {
    let first = app.rt.state.session().transcript_view().rows().last().map(|r| r.key.clone()).unwrap_or_default();
    rect(&app.rt, &first)[1] - viewport(&app.rt)[1]
}

/// The drawn rows and where they are, which a scroll left alone keeps.
fn place(rt: &Runtime<WindowShell>) -> Vec<(String, i32)> {
    let [_, top, _, h] = viewport(rt);
    let seen = drawn_rows(rt).into_iter().filter(|(_, r)| r[1] > top && r[1] < top + h);
    seen.map(|(k, r)| (k, (r[1] - top).round() as i32)).collect()
}

#[test]
fn a_reply_counts_once_it_ends_and_an_earlier_one_stays_counted_while_the_next_runs() {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT);
    let mut app = scrolled_up(seed().replay(READ, play));
    assert_eq!((badge(&app.rt), arrow_says(&app.rt)), (None, "Scroll to latest".to_owned()));
    app.land_exchange(READ, SHORT);
    assert_unread(&app, "1");
    let stays = place(&app.rt);
    let sent = send(&app);
    app.hold("end");
    app.until_host(READ, SessionState::Running);
    app.land_answer(READ, Some(&sent), "The next reply, still being written.");
    assert_eq!(dot(&app), "running");
    assert_eq!(badge(&app.rt).as_deref(), Some("1"), "the running turn's reply is not finished");
    assert_eq!(place(&app.rt), stays);
    app.release("end");
    app.until_host(READ, SessionState::Idle);
    settle(&mut app.rt);
    assert_unread(&app, "2");
    assert_eq!(place(&app.rt), stays, "nothing scrolled");
}

#[test]
fn a_running_reply_alone_shows_no_badge() {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT);
    let mut app = scrolled_up(seed().replay(READ, play));
    let sent = send(&app);
    app.hold("end");
    app.until_host(READ, SessionState::Running);
    app.land_answer(READ, Some(&sent), "A reply still being written.");
    assert_eq!((dot(&app).as_str(), badge(&app.rt)), ("running", None));
    app.release("end");
    app.until_host(READ, SessionState::Idle);
    settle(&mut app.rt);
    assert_unread(&app, "1");
}

#[test]
fn a_reply_parked_on_a_question_counts_until_its_bottom_shows() {
    let mut app = scrolled_up(seed().replay(READ, Replay::new("claude-wire/question")));
    let stays = place(&app.rt);
    app.advance_clock(60_000);
    send(&app);
    app.until_host(READ, SessionState::AwaitingInput);
    app.pump_until("the parked reply counted", |rt| badge(rt).as_deref() == Some("1"));
    settle(&mut app.rt);
    assert_eq!((dot(&app).as_str(), badge(&app.rt).as_deref()), ("waiting for you", Some("1")));
    let now = place(&app.rt);
    assert!(!now.is_empty() && stays.starts_with(&now), "the card takes room at the foot, and nothing scrolls: {now:?} of {stays:?}");
    wheel(&mut app.rt, -FAR);
    assert!(at_bottom(&app.rt));
    wheel(&mut app.rt, 600.0);
    assert_eq!((at_bottom(&app.rt), badge(&app.rt)), (false, None), "seen, though the file does not hold it yet");
    open(&mut app, OTHER);
    open(&mut app, READ);
    // A second window learns of the card from its host's snapshot, which gives its blocks no time.
    let (_, mut second) = app.second_window(Some(app.sid(READ)));
    let parked = |rt: &Runtime<WindowShell>| {
        let tv = rt.state.session().transcript_view();
        !tv.live_rows().is_empty() && !tv.rows().is_empty()
    };
    app.pump_with(&mut [&mut second], "the card in both windows", |rt, others| parked(rt) && parked(others[0]));
    settle(&mut app.rt);
    settle(&mut second);
    wheel(&mut second, 600.0);
    assert!(!at_bottom(&app.rt) && !at_bottom(&second));
    assert_eq!((badge(&app.rt), badge(&second)), (None, None), "still seen after a switch, and in every window");
}

#[test]
fn the_count_grows_with_each_reply_and_stops_at_nine_plus() {
    let mut app = scrolled_up(seed());
    for n in 1..=11 {
        app.land_exchange(READ, SHORT);
        let says = if n > 9 { "9+".to_owned() } else { n.to_string() };
        assert_eq!(badge(&app.rt), Some(says.clone()));
        assert_eq!(arrow_says(&app.rt), format!("Jump to unread ({says})"));
    }
    assert_unread(&app, "9+");
}

#[test]
fn more_of_a_reply_read_from_its_start_is_one_unread_reply() {
    let mut app = scrolled_up(seed());
    app.advance_clock(60_000);
    app.land_turn(READ);
    assert_unread(&app, "1");
    app.advance_clock(60_000);
    app.land_turn(READ);
    assert_unread(&app, "1");
}

#[test]
fn down_lands_on_a_tall_unread_reply_then_reads_it_at_the_bottom() {
    let mut app = scrolled_up(seed());
    app.land_exchange(READ, &tall());
    click(&mut app.rt, "jump-latest");
    settle(&mut app.rt);
    let y = first_unread_y(&app);
    assert!((y - ccm_ui::tokens::transcript::JUMP_TOP).abs() <= 1.0, "the reply's top sits {y} under the viewport's");
    assert_unread(&app, "1");
    assert_eq!(arrow_says(&app.rt), "Scroll to latest", "already at the first unread reply");
    click(&mut app.rt, "jump-latest");
    settle(&mut app.rt);
    assert!(at_bottom(&app.rt), "the second press is never dead");
    assert!(!elements(&app.rt).has("jump-latest"));
    assert_read(&app);
}

#[test]
fn down_again_from_inside_the_unread_reply_goes_to_the_bottom_and_from_above_it_back_to_its_top() {
    let mut app = scrolled_up(seed());
    app.land_exchange(READ, &tall());
    click(&mut app.rt, "jump-latest");
    settle(&mut app.rt);
    wheel(&mut app.rt, -300.0);
    assert_eq!(arrow_says(&app.rt), "Scroll to latest");
    wheel(&mut app.rt, 900.0);
    assert_eq!(arrow_says(&app.rt), "Jump to unread (1)", "scrolled back above it");
    click(&mut app.rt, "jump-latest");
    settle(&mut app.rt);
    assert!(!at_bottom(&app.rt));
    wheel(&mut app.rt, -300.0);
    click(&mut app.rt, "jump-latest");
    settle(&mut app.rt);
    assert_read(&app);
}

#[test]
fn down_to_unread_replies_that_fit_reads_them_at_once() {
    let mut app = scrolled_up(seed());
    app.land_exchange(READ, SHORT);
    click(&mut app.rt, "jump-latest");
    settle(&mut app.rt);
    assert!(at_bottom(&app.rt));
    assert_read(&app);
}

#[test]
fn scrolling_to_the_bottom_reads_and_leaves_the_sidebar_row_where_it_was() {
    let mut app = scrolled_up(seed());
    app.land_exchange(OTHER, SHORT);
    app.land_exchange(READ, SHORT);
    app.land_exchange("inbox/dark", SHORT);
    assert_unread(&app, "1");
    let at = |app: &TestApp| elements(&app.rt).session_rows().iter().position(|id| id == app.id(READ));
    let was = at(&app);
    wheel(&mut app.rt, -FAR);
    assert!(at_bottom(&app.rt));
    assert_read(&app);
    assert_eq!(at(&app), was, "the open row stays among the unread while read");
    let follows = "A reply that lands at the bottom.";
    app.land_exchange(READ, follows);
    assert!(at_bottom(&app.rt));
    assert_read(&app);
}

/// Frames one at a time from `READ`'s press until its transcript settles, handing each to `seen`.
fn open_watching(app: &mut TestApp, mut seen: impl FnMut(&TestApp)) {
    let key = app.row(READ);
    crate::support::reveal(&mut app.rt, &key);
    let id = app.sid(READ);
    let Some((x, y)) = app.rt.find(&key) else { panic!("no row") };
    app.rt.pointer_move(x, y);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    let mut settled = 0;
    while settled < 12 {
        app.rt.frame(1.0 / 60.0);
        seen(app);
        let tv = app.rt.state.session().transcript_view();
        if tv.session() == Some(&id) && !tv.turns().is_empty() {
            settled += 1;
        } else {
            std::thread::yield_now();
        }
    }
    settle(&mut app.rt);
}

#[test]
fn a_tall_unread_reply_opened_from_another_sessions_bottom_lands_at_its_top_and_is_never_read_on_the_way() {
    let mut app = seed().start();
    open(&mut app, OTHER);
    assert!(at_bottom(&app.rt), "the scroll last said it was at a bottom");
    app.land_exchange(READ, &tall());
    assert_eq!(dot(&app), "unread");
    open_watching(&mut app, |app| {
        assert!(unread(app), "never read before the reader reaches its bottom");
        assert!(!read_in_daemon(app));
    });
    let y = first_unread_y(&app);
    assert!((y - ccm_ui::tokens::transcript::JUMP_TOP).abs() <= 1.0, "the reply's top sits {y} under the viewport's");
    assert_unread(&app, "1");
    assert_eq!(arrow_says(&app.rt), "Scroll to latest");
    wheel(&mut app.rt, -FAR);
    assert_read(&app);
}

#[test]
fn unread_replies_that_fit_are_read_as_their_session_opens() {
    let mut app = seed().start();
    app.land_exchange(READ, SHORT);
    app.land_exchange(READ, SHORT);
    assert_eq!(dot(&app), "unread");
    open(&mut app, READ);
    assert!(at_bottom(&app.rt));
    assert_read(&app);
}

#[test]
fn an_unread_session_the_window_kept_a_place_in_opens_there_with_the_count() {
    let mut app = scrolled_up(seed());
    let kept = place(&app.rt);
    open(&mut app, OTHER);
    app.land_exchange(READ, &tall());
    open(&mut app, READ);
    assert_eq!(place(&app.rt), kept);
    assert_unread(&app, "1");
    assert_eq!(arrow_says(&app.rt), "Jump to unread (1)");
}

#[test]
fn a_jump_into_an_unread_session_lands_where_it_says() {
    let mut app = seed().start();
    app.land_exchange(READ, &tall());
    let (id, message) = (app.sid(READ), prompt(READ, 0));
    app.rt.state.session_mut().open_at(&id, message);
    app.pump_until("the landing", |rt| rt.state.session().transcript_view().flashing().is_some());
    settle(&mut app.rt);
    assert_unread(&app, "1");
    assert_eq!(arrow_says(&app.rt), "Jump to unread (1)");
}

#[test]
fn a_prompt_sent_scrolled_up_moves_nothing_and_reads_nothing() {
    let mut app = scrolled_up(seed().replay(READ, Replay::new("claude-wire/turn-reply")));
    app.land_exchange(READ, SHORT);
    let stays = place(&app.rt);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Fix it without a retry.");
    enter(&mut app.rt);
    app.until_host(READ, SessionState::Idle);
    settle(&mut app.rt);
    assert_eq!(place(&app.rt), stays);
    assert!(!read_in_daemon(&app));
    assert!(unread(&app));
    assert_eq!(badge(&app.rt).as_deref(), Some("1"));
}

#[test]
fn a_window_without_focus_follows_the_bottom_and_reads_it_once_focused() {
    let mut app = seed().start();
    open(&mut app, READ);
    app.rt.window_focus(false);
    settle(&mut app.rt);
    app.land_exchange(READ, SHORT);
    assert!(at_bottom(&app.rt), "it follows the reply");
    assert!(unread(&app) && !read_in_daemon(&app));
    assert_eq!((dot(&app).as_str(), published(&app).as_deref()), ("unread", Some("unread")));
    app.rt.window_focus(true);
    settle(&mut app.rt);
    assert_read(&app);
}

#[test]
fn focus_alone_does_not_read_a_window_scrolled_up() {
    let mut app = scrolled_up(seed());
    app.rt.window_focus(false);
    settle(&mut app.rt);
    app.land_exchange(READ, SHORT);
    app.rt.window_focus(true);
    settle(&mut app.rt);
    assert_unread(&app, "1");
    open(&mut app, OTHER);
    assert!(unread(&app) && !read_in_daemon(&app), "nor does leaving it");
}

#[test]
fn a_restart_opens_an_unread_session_at_its_unread_reply_still_unread() {
    let store = seed().files(|config, ids| {
        let marks = BTreeMap::from([(ids[READ].clone(), NOW_MS - 3_600_000 + 11 * 60_000)]);
        std::fs::write(config.path().join("viewed.json"), serde_json::to_vec(&marks).unwrap_or_default()).unwrap_or_else(|e| panic!("{e}"));
    });
    let store = store.copy(|root, ids| {
        for n in 0..12 {
            exchange(root, &ids[READ], NOW_MS - 3_600_000 + n * 60_000, None, "A read reply.\n\nIts second paragraph.");
        }
        exchange(root, &ids[READ], NOW_MS - 60_000, None, &tall());
    });
    let mut app = store.relaunch(READ).start();
    let id = app.sid(READ);
    app.until_shown(&id);
    settle(&mut app.rt);
    let y = first_unread_y(&app);
    assert!((y - ccm_ui::tokens::transcript::JUMP_TOP).abs() <= 1.0, "the reply's top sits {y} under the viewport's");
    assert_unread(&app, "1");
}

#[test]
fn a_rewound_branch_neither_reads_the_tip_nor_counts_its_replies() {
    const REWOUND: &str = "rewound-branch";
    let mut app = Seed::new().size(SIZE).copied().start();
    app.land_exchange(REWOUND, &tall());
    let id = app.sid(REWOUND);
    app.rt.state.session_mut().open_at(&id, prompt(REWOUND, 1));
    app.pump_until("the missed jump", |rt| rt.find("miss-branch").is_some());
    settle(&mut app.rt);
    click(&mut app.rt, "miss-branch");
    app.pump_until("the branch", |rt| rt.state.session().transcript_view().branch().is_some());
    settle(&mut app.rt);
    app.rt.update(|s, tx| s.session_mut().jump_latest(tx));
    settle(&mut app.rt);
    assert!(at_bottom(&app.rt), "at the branch's own end");
    let still = |app: &TestApp| app.rt.state.session().data().unread(&app.listed(REWOUND));
    assert!(still(&app));
    assert_eq!(app.rt.state.session().transcript_view().unread().count, 0);
    click(&mut app.rt, "branch-back");
    app.pump_until("the tip", |rt| {
        let tv = rt.state.session().transcript_view();
        !tv.branched() && !tv.turns().is_empty()
    });
    settle(&mut app.rt);
    assert!(still(&app), "back at the tip it lands on the unread reply");
    assert_eq!(app.rt.state.session().transcript_view().unread().count, 1);
}

/// `viewed.json` holding `READ` read up to `at_ms`.
fn read_up_to(seed: Seed, at_ms: i64) -> Seed {
    seed.files(move |config, ids| {
        let marks = BTreeMap::from([(ids[READ].clone(), at_ms)]);
        std::fs::write(config.path().join("viewed.json"), serde_json::to_vec(&marks).unwrap_or_default()).unwrap_or_else(|e| panic!("{e}"));
    })
}

#[test]
fn a_transcript_that_came_before_the_first_session_list_is_read_once_the_list_does() {
    let short = Seed::new().size(ccm_ui::tokens::WINDOW).settings(|c| c.integrations.publish_status = true).copy(|root, ids| {
        exchange(root, &ids[READ], NOW_MS - 120_000, None, SHORT);
        exchange(root, &ids[READ], NOW_MS - 60_000, None, SHORT);
    });
    let mut app = read_up_to(short, NOW_MS - 120_000).relaunch(READ).late_list().start();
    app.pump_until("the transcript", |rt| !rt.state.session().transcript_view().turns().is_empty());
    settle(&mut app.rt);
    assert!(
        app.rt.state.session().rows().is_empty() && !app.rt.state.session().transcript_view().at_end(),
        "nothing says yet how far it was read"
    );
    app.fleet.as_ref().unwrap_or_else(|| panic!("a fleet")).release_lists();
    app.pump_until("the list", |rt| !rt.state.session().rows().is_empty());
    settle(&mut app.rt);
    assert!(app.rt.state.session().transcript_view().at_end(), "at its bottom with no input");
    assert_read(&app);
}

#[test]
fn a_session_whose_still_live_tail_was_drawn_before_it_landed_is_at_its_end() {
    let long = format!("Done: {}", "a reply that runs well past one window, ".repeat(400));
    let play = Replay::new("claude-wire/turn-reply").edit("Done:", &long).hold("end", BEFORE_RESULT);
    let mut app = seed().replay(READ, play).start();
    open(&mut app, READ);
    send(&app);
    app.hold("end");
    app.pump_until("the reply live", |rt| rt.state.session().transcript_view().live_rows().len() == 2);
    settle(&mut app.rt);
    open(&mut app, OTHER);
    // The tail is known whole now, so it draws while the file is read and moves by nothing when the view lands.
    open(&mut app, READ);
    let tv = app.rt.state.session().transcript_view();
    let reply = drawn_rows(&app.rt).into_iter().find(|(k, _)| tv.live_rows().last().is_some_and(|r| r.key == *k));
    let ([.., h], tall) = (viewport(&app.rt), reply.map_or(0.0, |(_, r)| r[3]));
    assert!(tall > 2.0 * h, "the live reply fills the view: {tall} in {h}");
    assert!(at_bottom(&app.rt));
    assert!(tv.at_end(), "landed where it already stood");
    assert_eq!(tv.unread().count, 0);
}

/// This Mac's daemon says `READ` is in `state`, its turn's activity as `activity`.
fn says(app: &mut TestApp, state: SessionState, activity: Activity) {
    let session = app.sid(READ);
    let (host, seq) = (u64::MAX, 1);
    let fleet = app.fleet.clone().unwrap_or_else(|| panic!("a fleet"));
    for event in [ChatEvent::Run { run: RunState::Running }, ChatEvent::Activity { activity }].into_iter().zip(seq..) {
        fleet.push_local(Event::Chat(ChatEnvelope { session: session.clone(), host, seq: event.1, event: event.0 }));
    }
    fleet.push_local(Event::Activity(vec![SessionActivity {
        session,
        state,
        phase: HostPhase::Live,
        window: None,
        waiting_since_ms: None,
    }]));
    settle(&mut app.rt);
}

#[test]
fn a_turn_waiting_on_its_background_tasks_has_not_finished_its_reply() {
    let mut app = scrolled_up(seed().on_fleet());
    let waiting = Activity { label: Some(WAITING_TASKS.into()), background: 1, ..Activity::default() };
    says(&mut app, SessionState::Background, waiting);
    app.land_exchange(READ, "Started the build; I will say how it went.");
    assert_eq!(dot(&app), "background");
    assert_eq!(badge(&app.rt), None, "the turn is open: its reply is not finished");
    let (fleet, session) = (app.fleet.clone().unwrap_or_else(|| panic!("a fleet")), app.sid(READ));
    fleet.push_local(Event::Chat(ChatEnvelope { session, host: u64::MAX, seq: 9, event: ChatEvent::Run { run: RunState::Idle } }));
    settle(&mut app.rt);
    assert_eq!(dot(&app), "background");
    assert_eq!(badge(&app.rt).as_deref(), Some("1"), "over, though its tasks run on");
}
