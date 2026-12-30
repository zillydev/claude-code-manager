//! The sidebar's Usage button and popover through real pointer input, each provider's CLI replaying what it said
//! (`claude` 2.1.347's `get_usage`, `agy` 1.5.31's `usage --json`, `codex` 0.177.4's `account/rateLimits/read`): hover
//! opens it and fetches, crossing the gap to the card keeps it, leaving both closes it after the grace and Escape at
//! once; a stale board fetches again on hover; Refresh and Retry fetch; the footer's dot takes the worst limit; a weekly
//! limit marks where its window stands now; the footer fits the narrowest sidebar; picked rows put the bulk bar in its place.

use ccm_domain::usage::{Meter, STALE_MS, UsageBucket, UsageSnapshot, UsageStatus, UsageUpdate, WEEK_MS, rfc3339_ms, weekly_pace};
use ccm_domain::{Command, Event, MachineId, Provider};
use ccm_ui::WindowShell;
use ccm_ui::state::usage::LEAVE_GRACE;
use ccm_ui::tokens::layout::SIDEBAR_MIN;
use rune::Runtime;

use crate::support::{CMD, Replay, Seed, TestApp, click, click_with, cmd, escape, paints_in, rect, rect_in, type_text};
use crate::test_app::fixtures::FIXTURES;

/// The providers whose CLI answers here. OpenCode's service does not run, so that shows nothing (`opencodes_limits`).
const ANSWER: [Provider; 3] = [Provider::Claude, Provider::Agy, Provider::Codex];

/// Every provider's CLI replaying its recorded usage.
pub fn with_usage(seed: Seed) -> Seed {
    seed.replay_hostless(Replay::new("claude-wire/get-usage"))
        .replay_agy_usage(Replay::new("agy-wire/usage-1.5.31"))
        .replay_agy(Replay::new("agy-wire/tier-1.5.31"))
        .replay_codex(Replay::new("codex-wire/rate-limits-0.177.4"))
}

/// Claude's recorded limits with an optional five-hour one (resetting today on the fixtures' clock) and each weekly one
/// at `weekly`%: the meter's critical and, from 75, its warning.
pub fn claude_at(weekly: u8, five_hour: Option<u8>) -> Replay {
    let trace = format!("{FIXTURES}/claude-wire/get-usage.jsonl");
    let text = std::fs::read_to_string(&trace).unwrap_or_else(|e| panic!("{trace}: {e}"));
    let Some(line) = text.lines().find(|l| l.contains("rate_limits_available")) else { panic!("no usage answer in {trace}") };
    let mut row: serde_json::Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{trace}: {e}"));
    let stdout = row["stdout"].as_str().unwrap_or_else(|| panic!("no stdout in {trace}"));
    let mut msg: serde_json::Value = serde_json::from_str(stdout).unwrap_or_else(|e| panic!("{trace}: {e}"));
    let Some(limits) = msg.pointer_mut("/response/response/rate_limits/limits").and_then(serde_json::Value::as_array_mut) else {
        panic!("no limits in {trace}");
    };
    for entry in limits.iter_mut() {
        entry["percent"] = serde_json::json!(weekly);
        entry["percent_precise"] = serde_json::json!(weekly);
    }
    if let Some(p) = five_hour {
        limits.insert(
            0,
            serde_json::json!({
                "kind": "five_hour",
                "group": "five_hour",
                "percent": p,
                "resets_at": "2026-12-07T23:00:00+00:00",
                "percent_precise": p
            }),
        );
    }
    row["stdout"] = serde_json::Value::String(msg.to_string());
    Replay::new("claude-wire/get-usage").edit(line, &row.to_string())
}

/// When agy's recorded answer was given: every recorded weekly window is open, and no limit has reset yet.
pub fn pace_clock() -> i64 {
    rfc3339_ms("2026-12-17T16:00:00Z").unwrap_or_else(|| panic!("a bad instant"))
}

/// Codex answering `account/rateLimits/read` as a signed-out one does.
pub fn codex_signed_out() -> Replay {
    codex_refusing("codex account authentication required to read rate limits")
}

/// Codex giving its recorded limits once, then failing to reach its server.
pub fn codex_then_offline() -> Replay {
    let offline = "failed to fetch codex rate limits: error sending request";
    Replay::new("codex-wire/rate-limits-0.177.4").then(codex_refusing(offline))
}

fn codex_refusing(why: &str) -> Replay {
    let trace = format!("{FIXTURES}/codex-wire/rate-limits-0.177.4.jsonl");
    let text = std::fs::read_to_string(&trace).unwrap_or_else(|e| panic!("{trace}: {e}"));
    let Some(read) = text.lines().find(|l| l.contains(r#""id": 2, "result""#)) else { panic!("no read answer in {trace}") };
    let refused = format!(r#"{{"dir": "in", "proc": "c", "msg": {{"id": 2, "error": {{"code": -32600, "message": "{why}"}}}}}}"#);
    Replay::new("codex-wire/rate-limits-0.177.4").edit(read, &refused)
}

/// Points at `key` and runs a frame for its hover.
pub fn hover(rt: &mut Runtime<WindowShell>, key: &str) {
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to hover") };
    rt.pointer_move(x, y);
    rt.frame(0.0);
}

/// Hovers the Usage button and waits until every installed provider answered.
pub fn peek(app: &mut TestApp) {
    hover(&mut app.rt, "usage-button");
    assert!(app.rt.state.session().usage_open(), "hovering the button opens the popover");
    app.pump_until("every provider's answer", |rt| {
        let board = &rt.state.session().data().usage;
        let answered = |p| board.get(p).is_some_and(|u| !u.refreshing && (u.missing || u.answered_at_ms.is_some()));
        Provider::ALL.into_iter().all(answered)
    });
    app.rt.frame(0.0);
}

/// OpenCode's one limit as ccm reads it from the service: a Go plan's week.
pub fn opencodes_limits(app: &mut TestApp) {
    let weekly = UsageBucket {
        id: "go/weekly".into(),
        label: "Go · Weekly".into(),
        used_percent: 18,
        resets_at_ms: rfc3339_ms("2026-12-12T09:00:00Z"),
        window_ms: Some(WEEK_MS),
    };
    let usage = Ok(UsageSnapshot { plan: None, buckets: vec![weekly], meter: Meter::default() });
    let update = UsageUpdate::Fetched { at_ms: app.now_ms(), usage, no_limits: false };
    let fleet = app.fleet.clone().unwrap_or_else(|| panic!("a `Seed::on_fleet`"));
    fleet.push_local(Event::Usage { provider: Provider::OpenCode, update });
    app.pump_until("OpenCode's limits", |rt| shown(rt).contains(&Provider::OpenCode));
}

fn shown(rt: &Runtime<WindowShell>) -> Vec<Provider> {
    rt.state.session().data().usage.shown().map(|(p, _)| p).collect()
}

fn labels(rt: &Runtime<WindowShell>, provider: Provider) -> Vec<(String, u8)> {
    let Some(UsageStatus::Ready(snapshot)) = rt.state.session().data().usage.get(provider).map(|u| u.status()) else {
        panic!("{provider:?} has no limits")
    };
    snapshot.buckets.iter().map(|b| (b.label.clone(), b.used_percent)).collect()
}

fn texts(rt: &Runtime<WindowShell>, key: &str) -> Vec<String> {
    rt.elements().into_iter().filter(|e| e.key.as_deref() == Some(key)).filter_map(|e| e.text).collect()
}

#[test]
fn hovering_the_button_opens_the_popover_on_every_providers_limits() {
    let mut app = with_usage(Seed::new()).start();
    assert!(app.rt.find("usage-popover").is_none() && app.rt.find("usage-button").is_some());
    peek(&mut app);
    let rt = &app.rt;
    assert_eq!(shown(rt), ANSWER);
    for section in ["usage-claude", "usage-agy", "usage-codex"] {
        assert!(rt.find(section).is_some(), "shows {section}");
    }
    assert_eq!(labels(rt, Provider::Claude), [("Weekly · All models".to_owned(), 28), ("Weekly · Fable".to_owned(), 29)]);
    let agy: Vec<String> = labels(rt, Provider::Agy).into_iter().map(|(l, _)| l).collect();
    assert_eq!(agy, ["Gemini · Weekly"]);
    assert_eq!(labels(rt, Provider::Codex), [("Weekly".to_owned(), 23)]);
    assert_eq!(texts(rt, "usage-state"), ["Claude Ultra", "Google AI Ultra", "Pro Lite"], "each plan beside its provider");
    assert!(texts(rt, "usage-reset").contains(&"Resets Sat, Dec 19, 21:52".to_owned()));
    assert!(texts(rt, "usage-reset").contains(&"Resets Wed, Dec 23, 13:00".to_owned()));
    assert_eq!(texts(rt, "usage-updated"), ["Updated just now"]);
    assert!(rt.find("usage-dot").is_none(), "no limit near its end");
}

#[test]
fn a_cli_that_is_not_there_is_left_out_and_a_failing_one_says_why() {
    // agy's home is refused without its play, and Codex's stand-in exits at once.
    let mut app = Seed::new().replay_hostless(Replay::new("claude-wire/get-usage")).start();
    peek(&mut app);
    assert_eq!(shown(&app.rt), [Provider::Claude, Provider::Codex]);
    assert!(app.rt.find("usage-agy").is_none());
    assert_eq!(texts(&app.rt, "usage-state"), ["Claude Ultra", "Unavailable"]);
    assert!(app.rt.find("usage-codex/usage-retry").is_some());
}

/// Its service answers them, which starts and stops with the user's own OpenCode.
#[test]
fn opencodes_limits_show_while_its_service_runs_and_a_hover_asks_for_them_again() {
    let mut app = with_usage(Seed::new().on_fleet()).start();
    let asked = |app: &TestApp| {
        let ask = Command::RefreshUsage { provider: Some(Provider::OpenCode) };
        app.fleet.as_ref().unwrap().sent_to("This Mac").iter().filter(|c| **c == ask).count()
    };
    peek(&mut app);
    assert_eq!((shown(&app.rt).as_slice(), asked(&app)), (ANSWER.as_slice(), 1));
    let again = |app: &mut TestApp| {
        escape(&mut app.rt);
        app.rt.pointer_leave();
        app.rt.frame(0.0);
        peek(app);
    };
    again(&mut app);
    assert_eq!((shown(&app.rt).as_slice(), asked(&app)), (ANSWER.as_slice(), 2), "it may run by now");
    opencodes_limits(&mut app);
    app.rt.frame(0.0);
    let labels: Vec<String> = labels(&app.rt, Provider::OpenCode).into_iter().map(|(label, _)| label).collect();
    assert_eq!(labels, ["Go · Weekly"]);
    assert!(holds(&app.rt, "usage-opencode", "usage-bar"));
    again(&mut app);
    assert_eq!(asked(&app), 2, "fetched a moment ago");
}

#[test]
fn crossing_the_gap_to_the_card_keeps_it_and_leaving_both_closes_it_after_the_grace() {
    let mut app = with_usage(Seed::new()).start();
    peek(&mut app);
    let ([bx, by, bw, _], [cx, cy, cw, ch]) = (rect(&app.rt, "usage-button"), rect(&app.rt, "usage-popover"));
    assert!(cy + ch <= by, "the card hangs above the footer");
    let grace = LEAVE_GRACE.as_secs_f64();
    // Each move lands at its instant, as a window's frame for it does, before time goes on.
    let move_to = |rt: &mut Runtime<WindowShell>, x: f32, y: f32| {
        rt.pointer_move(x, y);
        rt.frame(0.0);
    };
    // Up out of the button, across the gap: neither is under the pointer.
    move_to(&mut app.rt, bx + bw / 2.0, (cy + ch + by) / 2.0);
    app.rt.frame(grace / 2.0);
    assert!(app.rt.state.session().usage_open(), "the gap never closes it");
    move_to(&mut app.rt, cx + cw / 2.0, cy + ch / 2.0);
    app.rt.frame(grace);
    app.rt.frame(grace);
    assert!(app.rt.state.session().usage_open(), "over the card it stays");
    move_to(&mut app.rt, cx + cw / 2.0, cy - 40.0);
    app.rt.frame(grace / 2.0);
    assert!(app.rt.state.session().usage_open(), "the grace has not passed");
    app.rt.frame(grace);
    app.rt.frame(0.0);
    assert!(!app.rt.state.session().usage_open() && app.rt.find("usage-popover").is_none(), "left both: closed");
}

#[test]
fn escape_closes_it_at_once() {
    let mut app = with_usage(Seed::new()).start();
    peek(&mut app);
    escape(&mut app.rt);
    app.rt.frame(0.0);
    assert!(!app.rt.state.session().usage_open() && app.rt.find("usage-popover").is_none());
}

fn refresh_spinning(rt: &Runtime<WindowShell>) -> bool {
    rt.presented_pose("usage-refresh-spinning").is_some_and(|p| p.moving())
}

/// The providers of `ANSWER` asked at the clock's now. A replay no hold keeps can answer within the frame that asked it,
/// so an answer at now counts too.
fn asked(app: &TestApp) -> Vec<Provider> {
    let usage = &app.rt.state.session().data().usage;
    let at_now = |p: &Provider| usage.get(*p).is_some_and(|u| u.refreshing || u.fetched_at_ms == Some(app.now_ms()));
    ANSWER.into_iter().filter(at_now).collect()
}

#[test]
fn a_stale_board_fetches_again_on_hover_and_a_fresh_one_does_not() {
    let limits = || Replay::new("claude-wire/get-usage");
    let held = limits().then(limits().hold("again", "rate_limits_available"));
    let mut app = with_usage(Seed::new()).replay_hostless(held).start();
    peek(&mut app);
    assert!(!refresh_spinning(&app.rt), "at rest: the refresh icon holds still");
    escape(&mut app.rt);
    app.rt.pointer_leave();
    app.rt.frame(0.0);
    hover(&mut app.rt, "usage-button");
    assert!(!app.rt.state.session().data().usage.refreshing(), "fetched a moment ago: nothing asked");
    assert!(!refresh_spinning(&app.rt), "fresh: the refresh icon holds still");
    escape(&mut app.rt);
    app.rt.pointer_leave();
    app.rt.frame(0.0);

    app.advance_clock(STALE_MS + 1);
    hover(&mut app.rt, "usage-button");
    app.hold("again");
    assert_eq!(asked(&app), ANSWER, "stale: every provider asked");
    let claude = app.rt.state.session().data().usage.get(Provider::Claude).cloned().unwrap_or_default();
    assert!(claude.refreshing && matches!(claude.status(), UsageStatus::Ready(_)), "cached bars stay meanwhile");
    assert_eq!(texts(&app.rt, "usage-state"), ["Claude Ultra", "Google AI Ultra", "Pro Lite"], "each plan stays visible while refreshing");
    assert!(refresh_spinning(&app.rt), "refreshing: the refresh icon spins");
    assert!(
        paints_in(&app.rt, "usage-refresh-spinning", ccm_ui::tokens::palette(true).accent),
        "refreshing: the refresh icon takes accent"
    );
    assert!(app.rt.frame(1.0 / 60.0), "refreshing: the spin asks for another frame");
    app.release("again");
    app.pump_until("the fresh answers", |rt| !rt.state.session().data().usage.refreshing());
    app.rt.frame(0.0);
    assert!(!refresh_spinning(&app.rt) && app.rt.find("usage-refresh-icon").is_some(), "done: the refresh icon stops spinning");
}

#[test]
fn refresh_fetches_every_provider_and_retry_only_its_own() {
    let claude = Replay::new("claude-wire/get-usage");
    let claude = claude.clone().then(claude.hold("claude-again", "rate_limits_available"));
    let codex = codex_signed_out().then(codex_signed_out().hold("codex-again", "authentication required"));
    let mut app = with_usage(Seed::new()).replay_hostless(claude).replay_codex(codex).start();
    peek(&mut app);
    assert_eq!(texts(&app.rt, "usage-error"), ["Not signed in — run codex login"]);
    hover(&mut app.rt, "usage-popover");
    app.advance_clock(1);
    click(&mut app.rt, "usage-codex/usage-retry");
    app.hold("codex-again");
    assert_eq!(asked(&app), [Provider::Codex], "Retry fetches its provider alone");
    assert_eq!(texts(&app.rt, "usage-state"), ["Claude Ultra", "Google AI Ultra", "Unavailable"]);
    assert!(refresh_spinning(&app.rt), "Retry spins the header's refresh icon");
    assert!(app.rt.state.session().usage_open(), "a press inside keeps it open");
    app.release("codex-again");
    app.pump_until("Codex's answer", |rt| !rt.state.session().data().usage.refreshing());
    app.rt.frame(0.0);
    assert!(!refresh_spinning(&app.rt), "Retry done: the refresh icon stops");
    app.advance_clock(1);
    click(&mut app.rt, "usage-refresh");
    app.hold("claude-again");
    app.hold("codex-again");
    assert_eq!(asked(&app), ANSWER, "Refresh fetches every provider");
    assert_eq!(texts(&app.rt, "usage-state"), ["Claude Ultra", "Google AI Ultra", "Unavailable"]);
    assert!(refresh_spinning(&app.rt), "Refresh spins the header's refresh icon");
    app.release("claude-again");
    app.release("codex-again");
    app.pump_until("every answer", |rt| !rt.state.session().data().usage.refreshing());
    app.rt.frame(0.0);
    assert!(!refresh_spinning(&app.rt), "Refresh done: the refresh icon stops");
}

/// Every provider's limits in, then, `TWELVE_MIN` on, a refresh that Codex fails.
pub fn peek_then_fail(app: &mut TestApp) {
    peek(app);
    app.advance_clock(TWELVE_MIN);
    hover(&mut app.rt, "usage-popover");
    click(&mut app.rt, "usage-refresh");
    app.pump_until("the second answers", |rt| !rt.state.session().data().usage.refreshing());
    app.rt.frame(0.0);
}

const TWELVE_MIN: i64 = 12 * 60_000;

#[test]
fn a_failed_refresh_keeps_the_last_known_bars_and_says_why_with_retry() {
    let mut app = with_usage(Seed::new()).replay_codex(codex_then_offline()).start();
    peek_then_fail(&mut app);
    let rt = &app.rt;
    assert_eq!(texts(rt, "usage-state"), ["Claude Ultra", "Google AI Ultra", "Pro Lite"], "Codex keeps its plan");
    assert!(holds(rt, "usage-codex", "usage-bar") && holds(rt, "usage-codex", "usage-retry"));
    assert_eq!(texts(rt, "usage-error"), ["From 12m ago · failed to fetch codex rate limits: error sending request"]);
    assert_eq!(texts(rt, "usage-updated"), ["Updated 12m ago"], "the header stands for the oldest limits shown");
}

#[test]
fn the_footers_dot_takes_the_worst_limit() {
    let mut app = with_usage(Seed::new()).replay_hostless(claude_at(78, None)).start();
    peek(&mut app);
    let warning = ccm_ui::tokens::palette(true).warning;
    assert!(paints_in(&app.rt, "usage-dot", warning), "amber from 75%");
    assert!(texts(&app.rt, "usage-percent").contains(&"78%".to_owned()));

    let mut app = with_usage(Seed::new()).replay_hostless(claude_at(78, Some(92))).start();
    peek(&mut app);
    let danger = ccm_ui::tokens::palette(true).danger;
    assert!(paints_in(&app.rt, "usage-dot", danger), "red from 90%, over any amber");
    assert!(paints_in(&app.rt, "usage-claude", danger) && paints_in(&app.rt, "usage-claude", warning), "each bar in its own");
    assert!(texts(&app.rt, "usage-reset").contains(&"Resets Today 23:00".to_owned()));
}

/// Whether the bucket keyed `scope` holds a `child`.
fn holds(rt: &Runtime<WindowShell>, scope: &str, child: &str) -> bool {
    let all = rt.elements();
    let Some(outer) = all.iter().find(|e| e.key.as_deref() == Some(scope)) else { panic!("no {scope:?}") };
    all.iter().any(|e| e.path.starts_with(&format!("{}/", outer.path)) && e.key.as_deref() == Some(child))
}

/// `provider`'s bucket `id` draws its tick at its pace's fraction of the bar less the tick's width, so it stays inside
/// the bar at either end, centred across it, with the day flush left and the reset flush right on one line.
fn ticks_at_its_pace(rt: &Runtime<WindowShell>, app: &TestApp, provider: Provider, id: &str) {
    let Some(UsageStatus::Ready(snapshot)) = rt.state.session().data().usage.get(provider).map(|u| u.status()) else { panic!("no limits") };
    let Some(b) = snapshot.buckets.iter().find(|b| b.id == id) else { panic!("no bucket {id}") };
    let Some(pace) = weekly_pace(b, app.now_ms()) else { panic!("{id} has no pace") };
    let scope = format!("usage-bucket-{id}");
    let ([bx, by, bw, bh], [tx, ty, tw, th]) = (rect_in(rt, &scope, "usage-bar"), rect_in(rt, &scope, "usage-pace-tick"));
    assert_eq!((tw, th, bh), (2.0, 10.0, 4.0));
    let want = bx + pace.fraction * (bw - tw);
    assert!((tx - want).abs() < 0.5, "{id}: the tick at {:.3} of the bar: {tx} against {want}", pace.fraction);
    assert!(tx >= bx && tx + tw <= bx + bw, "{id}: inside the bar");
    assert!(((ty + th / 2.0) - (by + bh / 2.0)).abs() < 0.5, "{id}: centred across the bar: {ty} + {th} against {by} + {bh}");
    let ([px, py, _, ph], [rx, ry, rw, rh]) = (rect_in(rt, &scope, "usage-pace"), rect_in(rt, &scope, "usage-reset"));
    assert!(px <= bx + 0.5 && rx + rw >= bx + bw - 0.5, "{id}: the day flush left and the reset flush right");
    assert!((py + ph / 2.0 - (ry + rh / 2.0)).abs() < 0.5, "{id}: on one line");
}

#[test]
fn a_weekly_limit_marks_where_its_window_stands_now() {
    let mut app = with_usage(Seed::new().clock(pace_clock())).start();
    peek(&mut app);
    let rt = &app.rt;
    let days = ["Now: day 2 of 7", "Now: day 2 of 7", "Now: day 5 of 7", "Now: day 3 of 7"];
    assert_eq!(texts(rt, "usage-pace"), days, "Claude's two weeks, agy's Gemini weekly, Codex's");
    assert_eq!(rt.elements().iter().filter(|e| e.key.as_deref() == Some("usage-pace-tick")).count(), days.len());
    ticks_at_its_pace(rt, &app, Provider::Claude, "weekly_all");

    // An active 5-hour limit gets no pace tick or day label.
    let active_5h = claude_at(78, Some(92)).edit("2026-12-07T23:00:00+00:00", "2026-12-17T20:00:00+00:00");
    let mut five_h = with_usage(Seed::new().clock(pace_clock())).replay_hostless(active_5h).start();
    peek(&mut five_h);
    assert!(
        !holds(&five_h.rt, "usage-bucket-five_hour", "usage-pace-tick") && !holds(&five_h.rt, "usage-bucket-five_hour", "usage-pace"),
        "a 5-hour limit has no pace"
    );
}

#[test]
fn a_weekly_limit_whose_reset_has_passed_marks_nothing() {
    // Gemini's week reset at 21:52 on the 19th; Codex's resets 21:20 on the 21st (day 7 of 7 at ~0.932).
    let at = rfc3339_ms("2026-12-21T10:00:00Z").unwrap_or_else(|| panic!("a bad instant"));
    let mut app = with_usage(Seed::new().clock(at)).start();
    hover(&mut app.rt, "usage-button");
    app.pump_until("every provider's answer", |rt| {
        let board = &rt.state.session().data().usage;
        !board.refreshing() && board.shown().filter(|(_, u)| matches!(u.status(), UsageStatus::Ready(_))).count() == 3
    });
    app.rt.frame(0.0);
    let rt = &app.rt;
    let scope = "usage-bucket-gemini-weekly";
    assert!(!holds(rt, scope, "usage-pace-tick") && !holds(rt, scope, "usage-pace"), "an expired week has no pace");
    assert!(texts(rt, "usage-reset").contains(&"Reset passed".to_owned()));
    assert_eq!(texts(rt, "usage-pace"), ["Now: day 5 of 7", "Now: day 5 of 7", "Now: day 7 of 7"]);
    // Near the week's end, where the tick's width keeps it inside the bar's right edge.
    ticks_at_its_pace(rt, &app, Provider::Codex, "codex/primary");
}

#[test]
fn an_unstarted_codex_weekly_limit_shows_no_active_timer_and_no_pace() {
    let at = pace_clock();
    let idle_reset_s = at / 1000 + 10_080 * 60;
    let codex_idle = Replay::new("codex-wire/rate-limits-0.177.4")
        .edit(r#""usedPercent": 23"#, r#""usedPercent": 0"#)
        .edit(r#""resetsAt": 1797888056"#, &format!(r#""resetsAt": {idle_reset_s}"#));
    let mut app = with_usage(Seed::new().clock(at)).replay_codex(codex_idle).start();
    peek(&mut app);
    let rt = &app.rt;
    let scope = "usage-bucket-codex/primary";
    assert!(!holds(rt, scope, "usage-pace-tick") && !holds(rt, scope, "usage-pace"), "an unstarted week has no pace");
    assert!(texts(rt, "usage-reset").contains(&"Full · no active timer".to_owned()));
}

#[test]
fn at_the_narrowest_sidebar_the_count_and_the_button_share_the_footer() {
    let mut app = with_usage(Seed::new().settings(|c| c.ui.sidebar_width = SIDEBAR_MIN)).start();
    let ([fx, _, fw, _], [cx, _, cw, _], [bx, _, bw, _]) =
        (rect(&app.rt, "list-footer"), rect(&app.rt, "count"), rect(&app.rt, "usage-button"));
    assert!((fw - SIDEBAR_MIN as f32).abs() < 1.0, "the sidebar at its narrowest: {fw}");
    assert!(cx >= fx && cx + cw <= bx && bx + bw <= fx + fw, "count, then the button flush right, within the footer");
    assert_eq!(texts(&app.rt, "count").len(), 1);
    peek(&mut app);
    let [px, _, pw, _] = rect(&app.rt, "usage-popover");
    let (window_w, _) = ccm_ui::tokens::WINDOW;
    assert!(pw > fw && px >= 0.0 && px + pw <= window_w, "the card overhangs the sidebar inside the window");
}

#[test]
fn picked_rows_put_the_bulk_bar_in_the_footers_place() {
    let mut app = with_usage(Seed::new()).start();
    let rows: Vec<String> = app.rt.state.session().rows().iter().take(2).map(|r| format!("session:{}", r.id)).collect();
    for row in &rows {
        click_with(&mut app.rt, row, CMD);
    }
    assert!(app.rt.find("bulk-bar").is_some());
    assert!(app.rt.find("usage-button").is_none() && app.rt.find("count").is_none(), "the bulk bar takes the whole row");
}

#[test]
fn in_a_window_too_short_for_every_limit_the_providers_scroll_under_the_header() {
    let short = (ccm_ui::tokens::MIN_WINDOW.0, 260.0);
    let mut app = with_usage(Seed::new().size(short)).start();
    peek(&mut app);
    let (_, window_h) = short;
    let ([_, py, _, ph], [_, hy, _, _], [_, fy, _, _]) =
        (rect(&app.rt, "usage-popover"), rect(&app.rt, "usage-header"), rect(&app.rt, "list-footer"));
    assert!(py >= 0.0 && py + ph <= fy && py + ph <= window_h, "the card stays in the window above the footer: {py} + {ph}");
    assert!(hy >= py, "the header stays in view");
    let [_, cy, _, _] = rect(&app.rt, "usage-codex");
    assert!(cy > py + ph, "Codex waits below: {cy}");
    let Some((x, y)) = app.rt.find("usage-providers") else { panic!("no provider list") };
    app.rt.wheel(x, y, -2000.0);
    for _ in 0..4 {
        app.rt.frame(0.1);
    }
    let [_, cy, _, ch] = rect(&app.rt, "usage-codex");
    assert!(cy + ch <= py + ph + 1.0, "a scroll brings Codex into the card: {cy} + {ch}");
    assert!(app.rt.state.session().usage_open(), "scrolling inside keeps it open");
}

#[test]
fn an_older_local_daemon_is_asked_nothing_and_the_popover_says_an_update_is_pending() {
    let mut app = with_usage(Seed::new().remotes(vec![crate::remote::omarchy()])).start();
    let fleet = app.fleet.clone().unwrap_or_else(|| panic!("no fleet"));
    fleet.local_offers(&["attach", "barrier"]);
    app.pump_until("This Mac's capabilities", |rt| !rt.state.session().data().takes_usage());
    hover(&mut app.rt, "usage-button");
    click(&mut app.rt, "usage-refresh");
    app.rt.frame(0.0);
    assert!(app.rt.state.session().usage_open());
    assert_eq!(app.rt.state.session().data().usage.stale(app.now_ms()), Provider::ALL, "nothing asked, so nothing heard");
    assert!(!app.rt.state.session().data().usage.refreshing());
    assert_eq!(texts(&app.rt, "usage-update-pending").len(), 1);
    assert!(app.rt.find("usage-claude").is_none());
}

/// It never answers for OpenCode, whose limits would read as being fetched for good.
#[test]
fn a_local_daemon_from_before_opencode_is_asked_for_every_other_providers_limits() {
    let mut app = with_usage(Seed::new().on_fleet()).start();
    let fleet = app.fleet.clone().unwrap_or_else(|| panic!("no fleet"));
    fleet.local_offers(&["attach", "usage"]);
    app.pump_until("This Mac's capabilities", |rt| !rt.state.session().data().runs(&MachineId::Local, Provider::OpenCode));
    let heard = |app: &mut TestApp, at_ms: i64| {
        app.pump_until("every other provider's limits", |rt| {
            ANSWER.iter().all(|p| rt.state.session().data().usage.get(*p).is_some_and(|u| u.fetched_at_ms == Some(at_ms)))
        });
        app.rt.state.session().data().usage.get(Provider::OpenCode).cloned()
    };
    hover(&mut app.rt, "usage-button");
    let now = app.now_ms();
    assert_eq!(heard(&mut app, now), None, "a hover");
    app.advance_clock(1);
    click(&mut app.rt, "usage-refresh");
    assert_eq!(heard(&mut app, now + 1), None, "Refresh");
    let asks = |c: &Command| matches!(c, Command::RefreshUsage { provider: Some(Provider::OpenCode) });
    assert!(!fleet.sent_to("This Mac").iter().any(asks));
}

#[test]
fn a_fetch_cut_off_by_a_reconnect_never_strands_refreshing_and_the_next_hover_asks_again() {
    let held = Replay::new("claude-wire/get-usage").hold("cut", "rate_limits_available").then(Replay::new("claude-wire/get-usage"));
    let mut app = with_usage(Seed::new().remotes(vec![crate::remote::omarchy()])).replay_hostless(held).start();
    let fleet = app.fleet.clone().unwrap_or_else(|| panic!("no fleet"));
    hover(&mut app.rt, "usage-button");
    app.hold("cut");
    let refreshing = |rt: &Runtime<WindowShell>| rt.state.session().data().usage.get(Provider::Claude).is_some_and(|u| u.refreshing);
    assert!(refreshing(&app.rt), "Claude's fetch is out");
    escape(&mut app.rt);
    app.rt.pointer_leave();
    fleet.local_reattached();
    app.pump_until("the reconnect", |rt| !refreshing(rt));
    assert!(app.rt.state.session().data().usage.stale(app.now_ms()).contains(&Provider::Claude));
    hover(&mut app.rt, "usage-button");
    assert!(refreshing(&app.rt), "the next hover asks again");
    app.release("cut");
    app.pump_until("Claude's limits", |rt| {
        matches!(rt.state.session().data().usage.get(Provider::Claude).map(|u| u.status()), Some(UsageStatus::Ready(_)))
    });
    assert!(!refreshing(&app.rt));
}

#[test]
fn the_launchs_first_fetch_asks_every_provider_and_a_headless_capture_asks_none() {
    let mut app = with_usage(Seed::new()).start();
    app.rt.state.shared().start_usage(true);
    app.rt.frame(0.0);
    assert_eq!(app.rt.state.session().data().usage.stale(app.now_ms()), Provider::ALL, "headless: nothing asked");
    assert!(!app.rt.state.session().data().usage.refreshing());
    app.rt.state.shared().start_usage(false);
    app.rt.frame(0.0);
    assert_eq!(asked(&app), ANSWER, "a launch asks all");
    app.pump_until("every answer", |rt| {
        !rt.state.session().data().usage.refreshing() && rt.state.session().data().usage.shown().count() == 3
    });
}

#[test]
fn leaving_sessions_closes_it_so_escape_reaches_finds_suggestions() {
    let mut app = with_usage(Seed::new()).start();
    peek(&mut app);
    cmd(&mut app.rt, '3');
    app.rt.frame(0.0);
    assert!(!app.rt.state.session().usage_open(), "the footer it hangs from is gone");
    type_text(&mut app.rt, "t");
    app.rt.frame(0.0);
    assert!(app.rt.state.session().find_popup().is_some(), "Find suggests for `t`");
    escape(&mut app.rt);
    app.rt.frame(0.0);
    assert!(app.rt.state.session().find_popup().is_none(), "one Escape, inside the grace, closes the suggestions");
}

#[test]
fn a_quick_round_trip_away_from_sessions_never_brings_it_back() {
    let mut app = with_usage(Seed::new()).start();
    for (away, back) in [('2', '1'), ('b', 'b')] {
        peek(&mut app);
        hover(&mut app.rt, "usage-popover");
        assert!(app.rt.state.session().usage_open());
        cmd(&mut app.rt, away);
        app.rt.frame(0.0);
        cmd(&mut app.rt, back);
        app.rt.frame(0.0);
        assert!(!app.rt.state.session().usage_open(), "⌘{away} then ⌘{back} inside the grace: still closed");
        app.rt.frame(LEAVE_GRACE.as_secs_f64());
        assert!(!app.rt.state.session().usage_open() && app.rt.find("usage-popover").is_none(), "⌘{away} then ⌘{back}: no phantom");
        app.rt.pointer_leave();
        app.rt.frame(0.0);
    }
}
