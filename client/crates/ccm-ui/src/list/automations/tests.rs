use std::collections::BTreeSet;

use ccm_domain::backend::automations::{AppliedView, AttemptView, AutomationView, RunStatus, RunView, SessionAutomation, SessionRun};
use ccm_domain::{Provider, SessionId, SessionRow};

use super::*;
use crate::list::tests::{id, row};
use crate::list::time::{DAY_MS, HOUR_MS, MINUTE_MS};

/// 28 December 2026, 09:12 UTC.
const NOW: i64 = 1_798_449_120_000;
const UTC: Clock<'static> = Clock { now_ms: NOW, zone: &|_| 0 };

fn run(number: u64, status: RunStatus) -> RunView {
    let days = 30 - i64::try_from(number).unwrap_or_default();
    let slot = NOW - 12 * MINUTE_MS - days * DAY_MS;
    let ended = status.settled().then_some(slot + 2_000);
    let attempt = AttemptView { number: 1, started_ms: Some(slot), ended_ms: ended, status, ..AttemptView::default() };
    RunView { id: number.to_string(), number, status, slot_ms: Some(slot), at_ms: slot, attempts: vec![attempt], ..RunView::default() }
}

fn automation(enabled: bool) -> AutomationView {
    let applied = Some(AppliedView { brief: "daily 09:00".into(), schedule: vec!["Daily at 09:00".into()], ..AppliedView::default() });
    AutomationView { enabled, ever_enabled: true, applied, ..AutomationView::default() }
}

#[test]
fn only_conversations_at_rest_past_the_newest_three_fold() {
    let rows: Vec<SessionRow> = (0..7).map(|n| row(n, "yabai", None, Provider::Claude, i64::from(n) * DAY_MS)).collect();
    let folds = |busy: &[usize]| {
        let at_rest = |r: &SessionRow| !busy.iter().any(|at| rows[*at].id == r.id);
        let at = |of: Vec<&SessionRow>| of.iter().filter_map(|r| rows.iter().position(|row| row.id == r.id)).collect::<Vec<_>>();
        let (shown, older) = folded(rows.iter().collect(), at_rest);
        (at(shown), at(older))
    };
    assert_eq!(folds(&[]), (vec![0, 1, 2], vec![3, 4, 5, 6]));
    assert_eq!(folds(&[0, 5]), (vec![0, 1, 2, 3, 5], vec![4, 6]));
    assert_eq!(folds(&[3, 4, 5, 6]), ((0..7).collect(), vec![]));
}

#[test]
fn an_automation_needs_the_user_until_each_thing_it_asks_is_settled() {
    let failed = RunView { status: RunStatus::Failed, ..run(3, RunStatus::Failed) };
    let busy = |status| AutomationView { active: Some(run(9, status)), ..automation(true) };
    let stuck = RunView { stuck_cancel: true, ..run(9, RunStatus::Canceling) };
    let table = [
        (automation(true), Group::Active),
        (automation(false), Group::Paused),
        (busy(RunStatus::Running), Group::Active),
        (busy(RunStatus::Waiting), Group::NeedsYou),
        (AutomationView { active: Some(stuck), ..automation(true) }, Group::NeedsYou),
        (AutomationView { unresolved: vec![failed.clone()], ..automation(false) }, Group::NeedsYou),
        (AutomationView { stale: true, ..automation(true) }, Group::NeedsYou),
        (AutomationView { clock_error: true, ..automation(true) }, Group::NeedsYou),
        (AutomationView { history_error: Some("bad row".into()), ..automation(false) }, Group::NeedsYou),
        (AutomationView::default(), Group::Paused),
    ];
    for (a, group) in table {
        assert_eq!(Group::of(&a, &Asks::new()), group, "{a:?}");
    }
    let unresolved = vec![failed, run(5, RunStatus::Attention)];
    let both = AutomationView { active: Some(run(9, RunStatus::Waiting)), unresolved, stale: true, ..automation(true) };
    let numbers: Vec<_> = needs(&both, &Asks::new())
        .iter()
        .map(|need| match need {
            Need::Answer(Asker::Run(r)) | Need::Unopened(r) | Need::StuckCancel(r) => r.number,
            Need::Answer(Asker::Session(_)) | Need::Clock | Need::History(_) | Need::Stale => 0,
        })
        .collect();
    assert_eq!(numbers, [9, 5, 3, 0], "a later run never hides an unopened one");
}

#[test]
fn a_question_needs_the_user_whether_or_not_its_run_waits_for_it() {
    let asking = |n: u32, run: Option<u64>| {
        let run = run.map(|number| SessionRun { id: number.to_string(), number, attempt: 1 });
        SessionRow { automation: Some(SessionAutomation { id: "a".into(), run }), ..row(n, "web", None, Provider::Claude, 1) }
    };
    let (of_9, of_4, chat) = (asking(1, Some(9)), asking(2, Some(4)), asking(3, None));
    let asks = Asks::from([("a", vec![&of_9, &of_4, &chat])]);
    let with = |active| AutomationView { id: "a".into(), active, ..automation(false) };
    let askers = |a: &AutomationView| -> Vec<String> {
        let asker = |need: &Need<'_>| match need {
            Need::Answer(Asker::Run(run)) => format!("run {}", run.number),
            Need::Answer(Asker::Session(row)) => row.id.to_string(),
            other => panic!("{other:?}"),
        };
        needs(a, &asks).iter().map(asker).collect()
    };
    let ids = [1, 2, 3].map(|n| id(n).to_string());
    assert_eq!(askers(&with(None)), ids, "every run is over");
    assert_eq!(askers(&with(Some(run(9, RunStatus::Running)))), ids, "the scheduler has not heard of it yet");
    let waiting = with(Some(run(9, RunStatus::Waiting)));
    assert_eq!(askers(&waiting), ["run 9", &ids[1], &ids[2]], "the waiting run stands for its own session");
    assert_eq!((Group::of(&with(None), &asks), says(&with(None), &asks).as_deref()), (Group::NeedsYou, Some("waiting on your answer")));
    assert_eq!(Group::of(&AutomationView { id: "b".into(), ..with(None) }, &asks), Group::Paused, "another's question");
}

#[test]
fn a_run_starts_over_another_only_where_the_policy_cancels_it() {
    use RunStatus::{Canceling, Pending, Retrying, Running, Settling, Waiting};
    let policy = |cancels_previous| Some(AppliedView { cancels_previous, ..AppliedView::default() });
    let busy = |cancels, status| starts(&AutomationView { applied: policy(cancels), active: Some(run(9, status)), ..automation(true) });
    for status in [Pending, Running, Waiting, Retrying] {
        assert_eq!((busy(true, status), busy(false, status)), (Some(Start::Replaces), None), "{status:?}");
    }
    for status in [Settling, Canceling] {
        assert_eq!(busy(true, status), None, "{status:?} is ending already");
    }
    assert_eq!(starts(&automation(false)), Some(Start::Free), "paused or not");
    assert_eq!(starts(&AutomationView::default()), None, "nothing is applied");
}

#[test]
fn a_row_says_what_it_needs_then_does_then_did() {
    let said = |a: &AutomationView| says(a, &Asks::new()).unwrap_or_default();
    assert_eq!(said(&AutomationView::default()), "not scheduled yet");
    let ready = AutomationView { ever_enabled: false, ..automation(false) };
    assert_eq!((said(&ready), setup(&ready)), ("ready to enable".to_owned(), Some(Setup::Ready)));
    let mut failed = run(3, RunStatus::Failed);
    failed.attempts[0].reason = Some("exit 128".into());
    failed.attempts[0].summary = Some("git fetch failed".into());
    let broken = AutomationView { unresolved: vec![failed], latest: Some(run(4, RunStatus::Quiet)), ..automation(true) };
    assert_eq!(said(&broken), "git fetch failed (exit 128)");
    assert_eq!(said(&AutomationView { active: Some(run(5, RunStatus::Running)), ..automation(true) }), "running");
    assert_eq!(said(&AutomationView { latest: Some(run(4, RunStatus::Quiet)), ..automation(true) }), "nothing to report");
}

#[test]
fn the_schedule_line_says_when_it_goes_next() {
    let at = |next| schedule(&AutomationView { next_ms: Some(next), ..automation(true) }, UTC).unwrap_or_default();
    assert_eq!(at(NOW + 23 * HOUR_MS), "daily 09:00 · next 23h");
    assert_eq!(at(NOW + 13 * HOUR_MS + 48 * MINUTE_MS), "daily 09:00 · next 23:00", "later today by its time");
    let paused = AutomationView { next_ms: Some(NOW + HOUR_MS), ..automation(false) };
    assert_eq!(schedule(&paused, UTC).as_deref(), Some("daily 09:00"));
    let retrying = RunView { retry_ms: Some(NOW + 18 * MINUTE_MS), ..run(3, RunStatus::Retrying) };
    let retrying = AutomationView { active: Some(retrying), next_ms: Some(NOW + HOUR_MS), ..automation(true) };
    assert_eq!(schedule(&retrying, UTC).as_deref(), Some("daily 09:00 · retrying in 18m"));
}

#[test]
fn days_follow_the_wall_clock() {
    let early = Clock { now_ms: NOW, zone: &|_| 15 * 60 };
    assert_eq!((UTC.moment(NOW), early.moment(NOW)), ("Today 09:12".to_owned(), "Today 00:12".to_owned()));
    assert_eq!((UTC.day(NOW - HOUR_MS), early.day(NOW - HOUR_MS)), ("Today".to_owned(), "Yesterday".to_owned()));
    assert_eq!((UTC.day(NOW - 18 * DAY_MS), UTC.day(NOW - 400 * DAY_MS)), ("10 Dec".to_owned(), "23 Nov 2025".to_owned()));
    let spans = [2_000, 60_000, 190_000, 3_600_000, 3_840_000].map(lasted);
    assert_eq!(spans, ["2s", "1m", "3m 10s", "1h", "1h 4m"]);
    assert_eq!([21_600_000, 5_400_000, 172_800_000].map(span), ["6h", "90m", "2d"]);
}

#[test]
fn a_streak_of_quiet_runs_shows_its_newest_and_folds_the_rest() {
    use RunStatus::{Attention, Quiet, Waiting};
    let runs: Vec<RunView> =
        [(9, Waiting), (8, Quiet), (7, Quiet), (6, Quiet), (5, Attention), (4, Quiet), (3, Quiet)].map(|(n, s)| run(n, s)).into();
    let runs: Vec<&RunView> = runs.iter().collect();
    let fold = |open| Line::Quiet { first: 2, count: 2, open };
    let closed = [Line::Run(0), Line::Run(1), fold(false), Line::Run(4), Line::Run(5), Line::Run(6)];
    assert_eq!(lines(&runs, true, &BTreeSet::new()), closed, "one quiet run after another folds nothing");
    let open = lines(&runs, true, &BTreeSet::from([7]));
    assert_eq!(open[2..5], [fold(true), Line::Run(2), Line::Run(3)]);
    assert_eq!(lines(&runs, false, &BTreeSet::new()).len(), 7);
    assert_eq!(quiet_says(&runs[2..4], UTC), ("2 quiet runs · 04 Dec – 05 Dec".to_owned(), "avg 2s · script".to_owned()));
}

#[test]
fn the_script_is_the_file_the_command_runs() {
    let script = |args: &[&str]| script(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>()).to_owned();
    assert_eq!(script(&["python3", "-u", "src/run.py"]), "run.py");
    assert_eq!(script(&["./backup"]), "backup");
}

#[test]
fn every_worker_below_an_automations_session_is_its_own() {
    let from =
        |n: u32, parent: Option<u32>| SessionRow { spawned_by: parent.map(id), ..row(n, "web", None, Provider::Claude, i64::from(n)) };
    // 1 is the automation's: 2 and 3 nest below it, 4 is the user's own with the worker 5; 6 and 7 are a cycle.
    let rows = [from(3, Some(2)), from(1, None), from(2, Some(1)), from(4, None), from(5, Some(4)), from(6, Some(7)), from(7, Some(6))];
    let own = |r: &SessionRow| r.id == id(1);
    assert_eq!(isolated(&rows, own), BTreeSet::<SessionId>::from([1, 2, 3].map(id)));
    assert_eq!(isolated(&rows, |r| r.id == id(5)), BTreeSet::from([id(5)]), "its supervisor stays the user's");
    assert_eq!(isolated(&rows, |r| r.id == id(6)).len(), 2, "corrupt parents end");
}
