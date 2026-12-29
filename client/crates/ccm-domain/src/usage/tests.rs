use super::*;

const NOW: i64 = 1_797_523_200_000; // 2026-12-17T16:00:00Z

fn bucket(id: &str, used: u8, resets_at_ms: Option<i64>) -> UsageBucket {
    UsageBucket { id: id.into(), label: id.into(), used_percent: used, resets_at_ms, window_ms: None }
}

/// A limit of `window_ms` that resets `ahead_ms` after `NOW`.
fn windowed(window_ms: Option<i64>, ahead_ms: i64) -> UsageBucket {
    UsageBucket { window_ms, ..bucket("w", 20, Some(NOW + ahead_ms)) }
}

fn snapshot(plan: Option<&str>, buckets: Vec<UsageBucket>) -> UsageSnapshot {
    UsageSnapshot { plan: plan.map(str::to_owned), buckets, meter: Meter::default() }
}

fn utc(_: i64) -> i32 {
    0
}

#[test]
fn severity_turns_at_the_meters_thresholds() {
    let m = Meter::default();
    let got: Vec<Severity> = [0, 74, 75, 89, 90, 100].map(|p| m.severity(p)).to_vec();
    use Severity::*;
    assert_eq!(got, [Normal, Normal, Warning, Warning, Critical, Critical]);
    let custom = Meter { warning: 50, critical: 80 };
    assert_eq!((custom.severity(49), custom.severity(50), custom.severity(80)), (Normal, Warning, Critical));
}

#[test]
fn a_snapshots_severity_is_its_worst_bucket() {
    assert_eq!(snapshot(None, vec![]).severity(NOW), Severity::Normal);
    assert_eq!(snapshot(None, vec![bucket("a", 12, None), bucket("b", 78, None)]).severity(NOW), Severity::Warning);
    assert_eq!(snapshot(None, vec![bucket("a", 92, None), bucket("b", 78, None)]).severity(NOW), Severity::Critical);
}

#[test]
fn a_partial_update_replaces_its_buckets_in_place_and_keeps_the_rest() {
    let old = snapshot(Some("Pro Lite"), vec![bucket("codex/primary", 20, Some(1)), bucket("codex/secondary", 40, Some(2))]);
    let update = snapshot(None, vec![bucket("codex/secondary", 41, Some(3)), bucket("spark/primary", 5, None)]);
    let merged = old.merged(update);
    assert_eq!(merged.plan.as_deref(), Some("Pro Lite"), "a plan the notification leaves out stays");
    let ids: Vec<(&str, u8)> = merged.buckets.iter().map(|b| (b.id.as_str(), b.used_percent)).collect();
    assert_eq!(ids, [("codex/primary", 20), ("codex/secondary", 41), ("spark/primary", 5)]);
    assert_eq!(old.merged(snapshot(Some("Pro"), vec![])).plan.as_deref(), Some("Pro"), "a named plan replaces");
}

#[test]
fn the_board_follows_a_providers_fetches() {
    let mut board = UsageBoard::default();
    assert_eq!(board.stale(NOW), Provider::ALL, "nothing heard: every provider is fetched");
    Provider::ALL.into_iter().for_each(|p| board.asking(p));
    assert!(board.stale(NOW).is_empty(), "asked: a second hover asks nothing");
    assert_eq!(board.get(Provider::Claude).map(ProviderUsage::status), Some(UsageStatus::Loading));
    board.apply(Provider::Agy, UsageUpdate::Missing);
    board.apply(Provider::OpenCode, UsageUpdate::Fetched { no_limits: true, at_ms: NOW, usage: Err("No limits".into()) });
    let ok = snapshot(Some("Max"), vec![bucket("weekly_all", 12, None)]);
    board.apply(Provider::Claude, UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(ok.clone()) });
    board.apply(Provider::Codex, UsageUpdate::Fetched { no_limits: false, at_ms: NOW - 60_000, usage: Err("Not signed in".into()) });
    let shown: Vec<Provider> = board.shown().map(|(p, _)| p).collect();
    assert_eq!(shown, [Provider::Claude, Provider::Codex, Provider::OpenCode], "a missing CLI is left out");
    assert_eq!(board.get(Provider::Codex).map(ProviderUsage::status), Some(UsageStatus::Error("Not signed in")));
    assert_eq!(board.updated_at(), Some(NOW - 60_000), "the oldest answer shown");
    assert!(board.stale(NOW + 60_000).is_empty());
    let installed = [Provider::Claude, Provider::Codex, Provider::OpenCode];
    assert_eq!(board.stale(NOW + STALE_MS + 1), installed, "stale, and never the missing one");

    board.apply(Provider::Claude, UsageUpdate::Refreshing);
    let claude = board.get(Provider::Claude).cloned().unwrap_or_default();
    assert_eq!(claude.status(), UsageStatus::Ready(&ok), "cached bars stay while it refreshes");
    assert!(claude.refreshing && board.refreshing());
}

/// OpenCode answers its limits only while its service runs, which starts and stops by itself.
#[test]
fn opencode_is_asked_again_while_its_service_does_not_run_and_shows_nothing_of_it() {
    let mut board = UsageBoard::default();
    Provider::ALL.into_iter().for_each(|p| board.apply(p, UsageUpdate::Missing));
    assert_eq!(board.stale(NOW), [Provider::OpenCode]);
    let shows = |board: &UsageBoard| board.shown().map(|(p, _)| p).collect::<Vec<_>>();
    board.asking(Provider::OpenCode);
    assert!(board.stale(NOW).is_empty(), "one ask while it is out");
    board.apply(Provider::OpenCode, UsageUpdate::Refreshing);
    assert_eq!((shows(&board), board.refreshing()), (vec![], false));
    board.apply(Provider::Agy, UsageUpdate::Refreshing);
    assert_eq!(shows(&board), [Provider::Agy], "a CLI may have been installed meanwhile");
    let limits = snapshot(None, vec![bucket("go/weekly", 30, None)]);
    board.apply(Provider::OpenCode, UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(limits) });
    assert_eq!(shows(&board), [Provider::Agy, Provider::OpenCode]);
    board.apply(Provider::OpenCode, UsageUpdate::Missing);
    assert_eq!(shows(&board), [Provider::Agy], "stopped: what it said no longer shows");
}

#[test]
fn a_fetch_without_a_plan_keeps_the_known_plan_until_replaced_or_cleared() {
    let mut board = UsageBoard::default();
    let initial = snapshot(Some("Google AI Ultra"), vec![bucket("gemini-weekly", 2, None)]);
    board.apply(Provider::Agy, UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(initial) });

    // A refresh whose optional tier lookup missed still keeps the last known plan beside the new buckets.
    let no_plan = snapshot(None, vec![bucket("gemini-weekly", 5, None)]);
    board.apply(Provider::Agy, UsageUpdate::Fetched { no_limits: false, at_ms: NOW + 1_000, usage: Ok(no_plan) });
    let Some(UsageStatus::Ready(got)) = board.get(Provider::Agy).map(ProviderUsage::status) else { panic!("no snapshot") };
    assert_eq!(got.plan.as_deref(), Some("Google AI Ultra"));
    assert_eq!(got.buckets[0].used_percent, 5);

    // A named plan replaces the old one.
    let changed = snapshot(Some("Google AI Pro"), vec![bucket("gemini-weekly", 7, None)]);
    board.apply(Provider::Agy, UsageUpdate::Fetched { no_limits: false, at_ms: NOW + 2_000, usage: Ok(changed) });
    let Some(UsageStatus::Ready(got)) = board.get(Provider::Agy).map(ProviderUsage::status) else { panic!("no snapshot") };
    assert_eq!(got.plan.as_deref(), Some("Google AI Pro"));

    // A sign-in with no limits (signed out) clears the previous snapshot and plan.
    board.apply(Provider::Agy, UsageUpdate::Fetched { no_limits: true, at_ms: NOW + 3_000, usage: Err("Not signed in".into()) });
    let no_plan_again = snapshot(None, vec![bucket("gemini-weekly", 1, None)]);
    board.apply(Provider::Agy, UsageUpdate::Fetched { no_limits: false, at_ms: NOW + 4_000, usage: Ok(no_plan_again) });
    let Some(UsageStatus::Ready(got)) = board.get(Provider::Agy).map(ProviderUsage::status) else { panic!("no snapshot") };
    assert_eq!(got.plan, None);
}

#[test]
fn heard_limits_fold_into_the_cached_snapshot() {
    let mut board = UsageBoard::default();
    let first = snapshot(Some("Plus"), vec![bucket("codex/primary", 10, Some(5)), bucket("codex/secondary", 30, Some(9))]);
    board.apply(Provider::Codex, UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(first) });
    board.apply(Provider::Codex, UsageUpdate::Heard { usage: snapshot(None, vec![bucket("codex/primary", 77, Some(6))]) });
    let Some(UsageStatus::Ready(now)) = board.get(Provider::Codex).map(ProviderUsage::status) else { panic!("no snapshot") };
    let used: Vec<u8> = now.buckets.iter().map(|b| b.used_percent).collect();
    assert_eq!((now.plan.as_deref(), used), (Some("Plus"), vec![77, 30]));
    assert_eq!(board.severity(0), Severity::Warning, "before either limit's reset");

    let mut fresh = UsageBoard::default();
    fresh.apply(Provider::Codex, UsageUpdate::Heard { usage: snapshot(None, vec![]) });
    assert_eq!(fresh.get(Provider::Codex), None, "an empty notification says nothing");
    fresh.apply(Provider::Codex, UsageUpdate::Heard { usage: snapshot(None, vec![bucket("codex/primary", 95, None)]) });
    assert_eq!(fresh.severity(NOW), Severity::Critical, "a notification before any fetch is the snapshot");
}

#[test]
fn the_boards_severity_is_the_worst_installed_provider() {
    let mut board = UsageBoard::default();
    board.apply(
        Provider::Claude,
        UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(snapshot(None, vec![bucket("a", 80, None)])) },
    );
    board.apply(
        Provider::Agy,
        UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(snapshot(None, vec![bucket("b", 40, None)])) },
    );
    assert_eq!(board.severity(NOW), Severity::Warning);
    board.apply(Provider::Claude, failed(NOW));
    assert_eq!(board.severity(NOW), Severity::Warning, "a failed fetch leaves the last known limits to warn of");
    board.apply(Provider::Claude, UsageUpdate::Fetched { no_limits: true, at_ms: NOW, usage: Err("Not signed in".into()) });
    assert_eq!(board.severity(NOW), Severity::Normal, "a signed-out provider has no limits to warn of");
}

fn failed(at_ms: i64) -> UsageUpdate {
    UsageUpdate::Fetched { at_ms, usage: Err("No answer within 15s".into()), no_limits: false }
}

#[test]
fn a_failed_fetch_keeps_the_last_known_limits_until_the_provider_answers() {
    let mut board = UsageBoard::default();
    let first = snapshot(Some("Max"), vec![bucket("weekly_all", 80, Some(NOW + 60_000))]);
    board.apply(Provider::Claude, UsageUpdate::Fetched { at_ms: NOW, usage: Ok(first.clone()), no_limits: false });
    let later = NOW + 2 * STALE_MS;
    board.apply(Provider::Claude, failed(later));
    let outdated = Some(UsageStatus::Outdated(&first, "No answer within 15s"));
    assert_eq!(board.get(Provider::Claude).map(ProviderUsage::status), outdated);
    assert_eq!(board.updated_at(), Some(NOW), "the bars are as old as the fetch that gave them");
    assert!(!board.stale(later).contains(&Provider::Claude), "just asked: a hover waits, though a reset has passed");
    assert!(board.stale(later + STALE_MS + 1).contains(&Provider::Claude));
    board.asking(Provider::Claude);
    assert_eq!(board.get(Provider::Claude).map(ProviderUsage::status), outdated, "while Retry runs");

    let heard = snapshot(None, vec![bucket("weekly_all", 81, None)]);
    board.apply(Provider::Claude, UsageUpdate::Heard { usage: heard });
    assert!(matches!(board.get(Provider::Claude).map(ProviderUsage::status), Some(UsageStatus::Ready(_))), "a running CLI answered");

    board.apply(Provider::Claude, failed(later));
    let next = snapshot(None, vec![bucket("weekly_all", 82, None)]);
    board.apply(Provider::Claude, UsageUpdate::Fetched { at_ms: later, usage: Ok(next), no_limits: false });
    let Some(UsageStatus::Ready(got)) = board.get(Provider::Claude).map(ProviderUsage::status) else { panic!("no snapshot") };
    assert_eq!((got.plan.as_deref(), got.buckets[0].used_percent), (Some("Max"), 82), "the plan outlives the failure too");
    assert_eq!(board.updated_at(), Some(later));
}

#[test]
fn a_patch_after_a_failed_fetch_leaves_the_limits_it_does_not_name_outdated() {
    let mut board = UsageBoard::default();
    let both = snapshot(Some("Plus"), vec![bucket("codex/primary", 10, None), bucket("codex/secondary", 30, None)]);
    board.apply(Provider::Codex, UsageUpdate::Fetched { at_ms: NOW, usage: Ok(both), no_limits: false });
    board.apply(Provider::Codex, failed(NOW + STALE_MS));
    let heard = |ids: &[&str]| UsageUpdate::Heard { usage: snapshot(None, ids.iter().map(|id| bucket(id, 50, None)).collect()) };
    let status = |board: &UsageBoard| board.get(Provider::Codex).map(|u| matches!(u.status(), UsageStatus::Outdated(..)));
    board.apply(Provider::Codex, heard(&["codex/primary"]));
    assert_eq!(status(&board), Some(true), "the secondary limit is still the old fetch's");
    board.apply(Provider::Codex, heard(&["codex/primary", "codex/secondary"]));
    assert_eq!(status(&board), Some(false), "every limit was heard anew");

    let mut unfetched = UsageBoard::default();
    unfetched.apply(Provider::Codex, failed(NOW));
    assert_eq!(unfetched.updated_at(), Some(NOW));
    unfetched.apply(Provider::Codex, heard(&["codex/primary"]));
    unfetched.apply(Provider::Codex, failed(NOW + STALE_MS));
    assert_eq!(unfetched.updated_at(), None, "no fetch gave the limits shown");
}

#[test]
fn a_limit_whose_reset_has_passed_warns_of_nothing() {
    let past = snapshot(None, vec![bucket("a", 95, Some(NOW)), bucket("b", 80, Some(NOW + 1))]);
    assert_eq!(
        (past.severity(NOW - 1), past.severity(NOW), past.severity(NOW + 1)),
        (Severity::Critical, Severity::Warning, Severity::Normal)
    );
}

#[test]
fn a_daemon_that_never_says_no_limits_reads_as_one_whose_fetch_failed() {
    let old = r#"{"kind":"fetched","at_ms":5,"usage":{"Err":"No answer within 15s"}}"#;
    let read: UsageUpdate = serde_json::from_str(old).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(read, failed(5));
    assert_eq!(serde_json::to_string(&read).unwrap_or_else(|e| panic!("{e}")), old);
}

#[test]
fn reset_labels_say_today_a_date_or_why_there_is_no_timer() {
    let today = rfc3339_ms("2026-12-17T23:00:00Z");
    let later = rfc3339_ms("2026-12-23T18:30:00Z");
    assert_eq!(reset_label(&bucket("a", 92, today), NOW, &utc), "Resets Today 23:00");
    assert_eq!(reset_label(&bucket("a", 12, later), NOW, &utc), "Resets Wed, Dec 23, 18:30");
    assert_eq!(reset_label(&bucket("a", 0, None), NOW, &utc), "Full · no active timer");
    assert_eq!(reset_label(&bucket("a", 3, None), NOW, &utc), "No active timer");
    // Two hours east, 23:00 UTC is already tomorrow's 01:00 (Friday).
    assert_eq!(reset_label(&bucket("a", 1, today), NOW, &|_| 120), "Resets Fri, Dec 18, 01:00");
}

#[test]
fn rfc3339_reads_every_form_the_clis_write() {
    assert_eq!(rfc3339_ms("2026-12-17T16:00:00Z"), Some(NOW));
    assert_eq!(rfc3339_ms("2026-12-17T16:00:00+00:00"), Some(NOW));
    assert_eq!(rfc3339_ms("2026-12-17T18:00:00+02:00"), Some(NOW));
    assert_eq!(rfc3339_ms("2026-12-17T10:30:00-05:30"), Some(NOW));
    assert_eq!(rfc3339_ms("2026-12-17T16:00:25.698541+00:00"), Some(NOW + 25_699));
    for bad in ["", "2026-12-17", "2026-13-01T00:00:00Z", "2026-12-17T16:00:00", "soon"] {
        assert_eq!(rfc3339_ms(bad), None, "{bad}");
    }
}

#[test]
fn a_reconnect_clears_every_refreshing_flag_and_keeps_what_was_fetched() {
    let mut board = UsageBoard::default();
    board.apply(
        Provider::Claude,
        UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(snapshot(None, vec![bucket("a", 5, None)])) },
    );
    Provider::ALL.into_iter().for_each(|p| board.asking(p));
    board.reconnected();
    assert!(!board.refreshing());
    assert_eq!(board.stale(NOW), [Provider::Agy, Provider::Codex, Provider::OpenCode], "the fresh one stays fresh; the unheard are asked");
    assert!(matches!(board.get(Provider::Claude).map(ProviderUsage::status), Some(UsageStatus::Ready(_))));
}

#[test]
fn a_rolling_patch_never_passes_for_a_fetch() {
    let mut board = UsageBoard::default();
    let full = snapshot(Some("Plus"), vec![bucket("codex/primary", 10, None), bucket("codex/secondary", 30, None)]);
    board.apply(Provider::Codex, UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(full.clone()) });
    board.apply(Provider::Codex, UsageUpdate::Heard { usage: snapshot(Some("Pro"), vec![]) });
    let codex = board.get(Provider::Codex).cloned().unwrap_or_default();
    assert_eq!((codex.fetched_at_ms, codex.status()), (Some(NOW), UsageStatus::Ready(&full)), "an empty patch is a no-op");

    let later = NOW + STALE_MS + 1;
    board.apply(Provider::Codex, UsageUpdate::Heard { usage: snapshot(None, vec![bucket("codex/primary", 40, None)]) });
    let codex = board.get(Provider::Codex).cloned().unwrap_or_default();
    assert_eq!(codex.fetched_at_ms, Some(NOW), "the patch shows but stands for no fetch");
    assert!(matches!(codex.status(), UsageStatus::Ready(s) if s.buckets[0].used_percent == 40));
    assert_eq!(board.stale(later), Provider::ALL, "the full fetch is stale all the same");
}

#[test]
fn a_reset_that_has_passed_says_so_and_asks_for_a_fetch() {
    let past = Some(NOW - 60_000);
    assert_eq!(reset_label(&bucket("a", 92, past), NOW, &utc), "Reset passed");
    assert_eq!(reset_label(&bucket("a", 92, Some(NOW)), NOW, &utc), "Reset passed", "at the instant itself");

    let mut board = UsageBoard::default();
    let future = snapshot(None, vec![bucket("a", 92, Some(NOW + 60_000))]);
    board.apply(Provider::Claude, UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(future) });
    assert!(!board.stale(NOW).contains(&Provider::Claude), "fresh, and its reset still ahead");
    assert!(board.stale(NOW + 60_000).contains(&Provider::Claude), "a minute on, the reset has passed: a hover fetches");
    let passed = snapshot(None, vec![bucket("b", 0, None), bucket("a", 92, past)]);
    board.apply(Provider::Agy, UsageUpdate::Fetched { no_limits: false, at_ms: NOW, usage: Ok(passed) });
    assert!(board.stale(NOW).contains(&Provider::Agy), "fetched a moment ago, but one limit has already reset");
}

#[test]
fn a_weekly_limits_pace_counts_its_days_from_one() {
    let pace = |elapsed_ms: i64| weekly_pace(&windowed(Some(WEEK_MS), WEEK_MS - elapsed_ms), NOW);
    let day = |elapsed_ms: i64| pace(elapsed_ms).map(|p| p.day);
    assert_eq!(day(0), Some(1), "the window's first instant");
    assert_eq!(day(DAY_MS - 60_000), Some(1), "23h59m");
    assert_eq!(day(DAY_MS), Some(2), "24h");
    assert_eq!(day(6 * DAY_MS + 23 * HOUR_MS), Some(7), "6d23h");
    let Some(p) = pace(40 * HOUR_MS + 33 * 60_000) else { panic!("no pace at 40h33m") };
    assert_eq!((p.day, p.days, p.label()), (2, 7, "Now: day 2 of 7".to_owned()));
    assert!((p.fraction - 0.2414).abs() < 0.0005, "{}", p.fraction);
    assert_eq!(pace(0).map(|p| p.fraction), Some(0.0));
}

#[test]
fn only_a_weekly_limit_with_its_reset_ahead_within_a_week_has_a_pace() {
    assert_eq!(weekly_pace(&windowed(Some(WEEK_MS), 0), NOW), None, "the reset is now: expired");
    assert_eq!(weekly_pace(&windowed(Some(WEEK_MS), -HOUR_MS), NOW), None, "expired");
    assert_eq!(weekly_pace(&windowed(Some(WEEK_MS), WEEK_MS + 1), NOW), None, "the window has not begun");
    assert_eq!(weekly_pace(&windowed(Some(5 * HOUR_MS), HOUR_MS), NOW), None, "a 5-hour limit");
    assert_eq!(weekly_pace(&windowed(Some(DAY_MS), HOUR_MS), NOW), None, "a daily limit");
    assert_eq!(weekly_pace(&windowed(None, HOUR_MS), NOW), None, "an unknown window");
    let untimed = UsageBucket { window_ms: Some(WEEK_MS), ..bucket("w", 0, None) };
    assert_eq!(weekly_pace(&untimed, NOW), None, "no active timer");
}

#[test]
fn a_bucket_without_a_window_reads_and_writes_as_before() {
    let old = r#"{"id":"weekly_all","label":"Weekly","used_percent":12,"resets_at_ms":5}"#;
    let read: UsageBucket = serde_json::from_str(old).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(read, UsageBucket { label: "Weekly".into(), ..bucket("weekly_all", 12, Some(5)) });
    assert_eq!(serde_json::to_string(&read).unwrap_or_else(|e| panic!("{e}")), old, "no window: nothing new on the wire");
    let weekly = UsageBucket { window_ms: Some(WEEK_MS), ..read };
    let wire = serde_json::to_string(&weekly).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(serde_json::from_str::<UsageBucket>(&wire).ok(), Some(weekly));
}

#[test]
fn a_partial_update_without_a_window_keeps_the_known_one() {
    let weekly = UsageBucket { label: "Weekly".into(), window_ms: Some(WEEK_MS), ..bucket("codex/primary", 20, Some(1)) };
    let old = snapshot(None, vec![weekly]);
    let sparse = UsageBucket { label: "Limit".into(), ..bucket("codex/primary", 30, Some(2)) };
    let merged = old.merged(snapshot(None, vec![sparse])).buckets.remove(0);
    assert_eq!(
        (merged.used_percent, merged.resets_at_ms, merged.window_ms, merged.label.as_str()),
        (30, Some(2), Some(WEEK_MS), "Weekly"),
        "the new share and reset, with the known window and its label"
    );
    let named = UsageBucket { label: "5-hour".into(), window_ms: Some(5 * HOUR_MS), ..bucket("codex/primary", 31, Some(2)) };
    let merged = old.merged(snapshot(None, vec![named])).buckets.remove(0);
    assert_eq!((merged.window_ms, merged.label.as_str()), (Some(5 * HOUR_MS), "5-hour"), "a named window replaces both");
}
