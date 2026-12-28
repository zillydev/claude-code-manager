use super::{config::*, cron::Cron, plan::*};
use chrono::{DateTime, Utc};
use proptest::prelude::*;
use uuid::Uuid;

mod persistence;

fn time(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn config() -> Snapshot {
    Snapshot::parse(
        "command=['date']\n[[schedule]]\ncron='* * * * *'\ntimezone='UTC'",
        DateTime::UNIX_EPOCH,
    )
    .unwrap()
}

#[test]
fn command_policy_defaults_and_overrides() {
    let manual = Snapshot::parse("command=['echo','']", DateTime::UNIX_EPOCH).unwrap();
    assert_eq!(manual.config.summary().unwrap(), "Manual runs only");
    let p = manual.config.policy;
    assert_eq!(
        (p.missed, p.overlap, p.wake),
        (Missed::Latest, Overlap::Skip, Wake::Full)
    );
    assert!(p.prevent_sleep);
    assert_eq!(
        (p.timeout_ms, p.retry_delay_ms, p.retries),
        (3600000, 900000, 0)
    );
    assert_eq!((p.max_lateness_ms, p.stale_after_ms), (None, None));
    let doc = r#"command=["run","x"]
[[schedule]]
cron="0 9 * * MON-FRI"
name="Morning"
timezone="Asia/Tokyo"
[policy]
missed="skip"
max_lateness="6h"
timeout="1h30m"
overlap="cancel_previous"
wake="any"
prevent_sleep=false
retries=2
retry_delay="30s"
stale_after="48h""#;
    let snapshot = Snapshot::parse(doc, DateTime::UNIX_EPOCH).unwrap();
    assert_eq!(snapshot.sha256, digest(doc.as_bytes()));
    assert_eq!(
        snapshot.config.summary().unwrap(),
        "Morning — At 09:00 on Mon, Tue, Wed, Thu, Fri (Asia/Tokyo)"
    );
    let p = snapshot.config.policy;
    assert_eq!(
        (p.missed, p.overlap, p.wake),
        (Missed::Skip, Overlap::CancelPrevious, Wake::Any)
    );
    assert_eq!(
        (p.timeout_ms, p.retry_delay_ms, p.retries),
        (5400000, 30000, 2)
    );
    assert_eq!(
        (p.max_lateness_ms, p.stale_after_ms),
        (Some(21600000), Some(172800000))
    );
    assert!(!p.prevent_sleep);
}

#[test]
fn invalid_fields_report_the_key_and_source_line() {
    for (doc, key, n) in [
        ("command=[]", "command", 1),
        ("command=[1]", "command", 1),
        ("command=['']", "command", 1),
        ("command=['x']\nunknown=true", "unknown", 2),
        (
            "command=['x']\n[[schedule]]\nname='a'",
            "schedule[0].cron",
            2,
        ),
        (
            "command=['x']\n[[schedule]]\ncron='* * * * *'\n[[schedule]]\ncron='0 0 31 FEB *'",
            "schedule[1].cron",
            5,
        ),
        (
            "command=['x']\n[[schedule]]\ncron='0 0 * * *'\ntimezone='Mars/Phobos'",
            "schedule[0].timezone",
            4,
        ),
        ("command=['x']\n[policy]\nretries=-1", "policy.retries", 3),
        ("command=['x']\n[policy]\ntimeout='0s'", "policy.timeout", 3),
        ("command=['x']\n[policy]\nmissed='all'", "policy.missed", 3),
        ("command=['x']\n[policy]\nwake=1", "policy.wake", 3),
        (
            "command=['x']\n[policy]\nretry_delay='999999999999999d'",
            "policy.retry_delay",
            3,
        ),
        (
            "command=['x']\n[policy]\nprevent_sleep='yes'",
            "policy.prevent_sleep",
            3,
        ),
        ("command=['x']\n[policy]\nother='yes'", "policy.other", 3),
        ("command=['x']\n[policy]\noverlap=oops", "overlap", 3),
    ] {
        let e = Snapshot::parse(doc, DateTime::UNIX_EPOCH)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains(key) && e.contains(&format!("line {n}")),
            "{doc:?} -> {e}"
        );
    }
}

#[test]
fn dates_ranges_sunday_and_both_day_fields() {
    for expr in [
        "* * * *",
        "60 * * * *",
        "*/0 * * * *",
        "1 24 * * *",
        "0 0 1 13 *",
        "0 0 0 * *",
        "0 0 * * 8",
        "0 0 * * 3-1",
        "0 0 * * MON,",
    ] {
        assert!(Cron::parse(expr, None).is_err(), "{expr}");
    }
    let c = Cron::parse("0,30 9-10/2 1 JAN 7", Some("UTC")).unwrap();
    let after = time("2025-12-31T12:00:00Z");
    let dates = c.next(after, 3).unwrap();
    assert_eq!(
        dates,
        [
            "2026-01-01T09:00:00Z",
            "2026-01-01T09:30:00Z",
            "2026-01-04T09:00:00Z"
        ]
        .map(time)
    );
    assert_eq!(c.latest(after, dates[2]).unwrap(), Some(dates[2]));
    let leap = Cron::parse("0 0 29 feb *", Some("UTC")).unwrap();
    assert_eq!(
        leap.next(after, 3).unwrap()[2],
        time("2036-02-29T00:00:00Z")
    );
}

#[test]
fn daylight_saving_gaps_and_folds_use_wall_or_elapsed_hours() {
    let zone = Some("America/New_York");
    let spring = time("2026-03-08T05:00:00Z");
    let fall = time("2026-11-01T04:00:00Z");
    let next = |expr, after| Cron::parse(expr, zone).unwrap().next(after, 2).unwrap();
    assert_eq!(
        next("30 2 * * *", spring),
        ["2026-03-08T07:00:00Z", "2026-03-09T06:30:00Z"].map(time)
    );
    assert_eq!(
        next("30 1 * * *", fall),
        ["2026-11-01T05:30:00Z", "2026-11-02T06:30:00Z"].map(time)
    );
    assert_eq!(
        next("0 * * * *", fall),
        ["2026-11-01T05:00:00Z", "2026-11-01T06:00:00Z"].map(time)
    );
    for at in [spring, fall] {
        let dates = next("0 */2 * * *", at);
        assert_eq!(dates[0] - at, chrono::Duration::hours(2));
        assert_eq!(dates[1] - dates[0], chrono::Duration::hours(2));
    }
    let half = Cron::parse("15 2 * * *", Some("Australia/Lord_Howe")).unwrap();
    assert_eq!(
        half.next(time("2026-10-03T13:00:00Z"), 1).unwrap()[0],
        time("2026-10-03T15:30:00Z")
    );
}

#[test]
fn coalescing_preserves_the_first_name_and_identity() {
    let mut cfg = config().config;
    cfg.schedule[0].name = Some("first".into());
    let mut other = cfg.schedule[0].clone();
    other.name = Some("second".into());
    cfg.schedule.push(other);
    let slots = cfg
        .next_slots(Uuid::nil(), 2, DateTime::UNIX_EPOCH, 3)
        .unwrap();
    assert_eq!(slots.len(), 3);
    assert_eq!(slots[0].key(), (Uuid::nil(), 2, 60000));
    assert_eq!(slots[0].name.as_deref(), Some("first"));
    assert_eq!(slots[2].at_ms, 180000);
    let latest = cfg
        .latest_slot(
            Uuid::nil(),
            2,
            DateTime::UNIX_EPOCH,
            DateTime::from_timestamp(185, 0).unwrap(),
        )
        .unwrap();
    assert_eq!(latest.as_ref(), Some(&slots[2]));
}

fn offer(r: &mut Record, at: i64, now: i64) -> Change {
    let id = Uuid::nil();
    r.offer(
        id,
        Slot::new(id, r.generation, at, None),
        Uuid::from_u64_pair(r.generation, at as u64),
        now,
    )
    .unwrap()
}

#[test]
fn policy_order_pending_expiry_and_cancel_previous() {
    let mut r = Record::default();
    let mut cfg = config();
    cfg.config.policy.missed = Missed::Skip;
    cfg.config.policy.overlap = Overlap::CancelPrevious;
    r.apply(cfg, 0).unwrap();
    assert!(!r.enabled);
    r.enable(0).unwrap();
    assert_eq!(offer(&mut r, 1, 120001).decision, Decision::Claimed);
    let replace = offer(&mut r, 120002, 120003);
    assert_eq!(replace.superseded.unwrap().at_ms, 1);
    assert!(!r.expire_pending(240002).unwrap());
    assert!(r.expire_pending(240003).unwrap());
    assert_eq!(r.active.as_ref().unwrap().outcome, Some(Outcome::Missed));
    r.finish(240003).unwrap();
    r.manual(Uuid::nil()).unwrap();
    r.active.as_mut().unwrap().start().unwrap();
    assert_eq!(offer(&mut r, 240004, 360005).decision, Decision::Missed);
    assert_eq!(r.active.as_ref().unwrap().phase, Phase::Running);
    assert_eq!(
        offer(&mut r, 360006, 360006).decision,
        Decision::CancelPrevious
    );
    assert_eq!(
        offer(&mut r, 360007, 360007).superseded.unwrap().at_ms,
        360006
    );
    let a = r.active.as_mut().unwrap();
    assert_eq!(a.phase, Phase::Canceling);
    a.settle(Outcome::Failed).unwrap();
    assert_eq!(a.outcome, Some(Outcome::Canceled));
    assert!(
        matches!(r.finish(360008).unwrap(),Some(Replacement::Scheduled(slot)) if slot.at_ms==360007)
    );
}

#[test]
fn retry_uses_the_attempt_snapshot_and_stays_active_during_pause() {
    let mut r = Record::default();
    let mut cfg = config();
    cfg.config.policy.retries = 1;
    cfg.config.policy.retry_delay_ms = 100;
    r.apply(cfg, 0).unwrap();
    r.enable(0).unwrap();
    offer(&mut r, 100, 100);
    r.active.as_mut().unwrap().start().unwrap();
    r.apply(config(), 110).unwrap();
    assert!(r.enabled);
    assert_eq!(r.consumed, Some(100));
    r.active.as_mut().unwrap().settle(Outcome::Failed).unwrap();
    r.finish(120).unwrap();
    assert_eq!(offer(&mut r, 121, 121).decision, Decision::Skipped);
    r.pause();
    let a = r.active.as_mut().unwrap();
    assert_eq!(a.phase, Phase::RetryWait);
    assert!(!a.retry_due(10));
    assert_eq!(a.retry_at, Some(110));
    assert!(a.retry_due(110));
    assert_eq!(a.attempt, 2);
    r.pause();
    let a = r.active.as_mut().unwrap();
    a.start().unwrap();
    a.waiting(true).unwrap();
    a.waiting(false).unwrap();
    a.settle(Outcome::Quiet).unwrap();
    r.finish(200).unwrap();
    assert!(!r.enabled && r.active.is_none());
    assert_eq!(r.last_success_at, Some(200));
}

#[test]
fn changed_schedule_rebases_cursor_and_enable_acknowledges_clock_error() {
    let mut r = Record::default();
    r.apply(config(), 100_000_000).unwrap();
    r.unarchive(1);
    assert!(r.clock_error(1));
    assert!(!r.clock_error(13_600_000));
    r.enable(1).unwrap();
    assert_eq!((r.generation, r.consumed), (2, Some(1)));
    let mut cfg = config();
    cfg.config.schedule[0].cron = "0 0 * * *".into();
    r.apply(cfg, 50).unwrap();
    assert_eq!((r.generation, r.consumed), (3, Some(50)));
    assert_eq!(offer(&mut r, 50, 50).decision, Decision::Ignored);
    offer(&mut r, 51, 51);
    r.pause();
    assert_eq!(r.active.unwrap().phase, Phase::Canceling);
}

proptest! {
    #[test]
    fn sleep_reboots_clock_moves_and_exits_never_reclaim_a_slot(
        events in prop::collection::vec((0u8..10, -100_000_000i64..200_000_000, any::<bool>()), 1..90)
    ) {
        let mut record = Record::default();
        let base = config();
        record.apply(base.clone(), 0).unwrap();
        record.enable(0).unwrap();
        let mut claimed = std::collections::HashSet::new();
        let mut started = std::collections::HashSet::new();
        let mut now = 0i64;
        for (op, delta, flag) in events {
            let before = record.clone();
            now += delta;
            match op {
                0 => record = serde_json::from_slice(&serde_json::to_vec(&record).unwrap()).unwrap(),
                1 => record.pause(),
                2 => record.enable(now).unwrap(),
                3 => {
                    let mut cfg = base.clone();
                    if flag {
                        cfg.config.policy.overlap = Overlap::CancelPrevious;
                        cfg.config.policy.retries = 2;
                    }
                    if delta < 0 { cfg.config.policy.missed = Missed::Skip; }
                    record.apply(cfg, now).unwrap();
                    prop_assert_eq!(record.enabled, before.enabled);
                }
                4 => if let Some(active) = &mut record.active {
                    match active.phase {
                        Phase::Pending => {
                            prop_assert!(started.insert((active.run_id, active.attempt)));
                            active.start().unwrap();
                        }
                        Phase::RetryWait => { active.retry_due(now); }
                        Phase::Settling => { record.finish(now).unwrap(); }
                        _ => active.settle(if flag { Outcome::Quiet } else { Outcome::Failed }).unwrap(),
                    }
                },
                5 => { record.expire_pending(now).unwrap(); }
                _ => {
                    let at = now.div_euclid(60_000) * 60_000 - if flag { 180_000 } else { 0 };
                    let decision = offer(&mut record, at, now).decision;
                    if decision != Decision::Ignored {
                        prop_assert!(before.enabled);
                        prop_assert!(claimed.insert((record.generation, at)));
                        prop_assert_eq!(offer(&mut record, at, now).decision, Decision::Ignored);
                    }
                }
            }
            if before.generation == record.generation {
                prop_assert!(record.consumed >= before.consumed);
            }
            if let Some(active) = &record.active {
                prop_assert!(active.attempt <= active.config.config.policy.retries + 1);
                if let Some(old) = before.active.as_ref().filter(|a| a.phase != Phase::Pending || a.attempt > 1) {
                    prop_assert_eq!(active.run_id, old.run_id);
                }
            }
        }
    }
}

#[test]
fn latest_has_a_lateness_bound_and_stale_generations_cannot_advance_the_cursor() {
    let mut cfg = config();
    cfg.config.policy.max_lateness_ms = Some(300_000);
    let mut r = Record::default();
    r.apply(cfg.clone(), 0).unwrap();
    r.enable(1).unwrap();
    assert_eq!(offer(&mut r, 2, 300_003).decision, Decision::Missed);
    assert_eq!(offer(&mut r, 3, 300_003).decision, Decision::Claimed);
    let old = Slot::new(Uuid::nil(), r.generation, 600_000, None);
    cfg.config.schedule.clear();
    r.apply(cfg, 300_004).unwrap();
    let before = r.clone();
    assert_eq!(
        r.offer(Uuid::nil(), old, Uuid::nil(), 600_000)
            .unwrap()
            .decision,
        Decision::Ignored
    );
    assert_eq!(r, before);
}

#[test]
fn a_schedule_reads_in_a_few_words_and_in_a_sentence() {
    use super::cron::Cron;
    let says = |cron: &str| {
        let cron = Cron::parse(cron, None).unwrap();
        (cron.brief(), cron.sentence())
    };
    for (cron, brief, sentence) in [
        ("0 9 * * *", "daily 09:00", "Daily at 09:00"),
        ("0 11,23 * * *", "2×/day", "Daily at 11:00, 23:00"),
        ("30 9 * * SUN", "Sun 09:30", "At 09:30 on Sun"),
        ("5 * * * *", "hourly", "At minute 5 of every hour every day"),
        (
            "*/15 * * * *",
            "4×/hour",
            "At minute 0, 15, 30, 45 of every hour every day",
        ),
        (
            "0 */2 * * *",
            "every 2h",
            "At minute 0 of every 2 hours every day",
        ),
        ("* * * * *", "every minute", "Every minute every day"),
    ] {
        assert_eq!(
            says(cron),
            (brief.to_owned(), sentence.to_owned()),
            "{cron}"
        );
    }
    let tokyo = Cron::parse("0 9 * * *", Some("Asia/Tokyo")).unwrap();
    assert_eq!(tokyo.sentence(), "Daily at 09:00 (Asia/Tokyo)");
    assert_eq!(tokyo.brief(), "daily 09:00");
}

proptest! {
    #[test]
    fn manual_replacement_survives_pause_and_round_trip(
        slot in proptest::option::of("[a-z]{1,12}"),
        replace in any::<bool>(),
        phase in prop::sample::select(vec![Phase::Pending,Phase::Running,Phase::Waiting,Phase::RetryWait,Phase::Settling,Phase::Canceling]),
    ) {
        let mut r = Record::default();
        let mut cfg = config();
        r.apply(cfg.clone(), 0).unwrap();
        r.enable(0).unwrap();
        let old = Uuid::from_u128(1);
        let new = Uuid::from_u128(2);
        r.manual(old).unwrap();
        let active = r.active.as_mut().unwrap();
        active.phase = phase;
        if phase == Phase::RetryWait { active.retry_at = Some(500); }
        if replace { cfg.config.policy.overlap = Overlap::CancelPrevious; }
        r.apply(cfg, 1).unwrap();
        let before = r.clone();
        let accepted = r.manual_with_slot(new, slot.clone()).is_ok();
        prop_assert_eq!(accepted, replace && !matches!(phase, Phase::Settling | Phase::Canceling));
        if !accepted {
            prop_assert_eq!(r, before);
            return Ok(());
        }
        prop_assert_eq!(offer(&mut r, 10, 10).decision, Decision::Skipped);
        r.pause();
        r = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        let active = r.active.as_mut().unwrap();
        prop_assert_eq!(active.run_id, old);
        prop_assert_eq!(active.phase, Phase::Canceling);
        prop_assert!(active.cancel_intent && active.retry_at.is_none());
        active.settle(Outcome::Quiet).unwrap();
        prop_assert_eq!(active.outcome, Some(Outcome::Canceled));
        let Some(Replacement::Manual {run_id, slot: saved, ..}) = r.finish(11).unwrap() else {
            return Err(TestCaseError::fail("a pause must retain the manual replacement"));
        };
        prop_assert_eq!((run_id, saved), (new, slot));
    }
}
