//! The task chip's label by count, turn and width, and the panel's rows: newest on top, an ended task kept dimmed in
//! its place with how it ended, Stop's three states and its timeout, and the highlight's steps.

use ccm_domain::backend::chat::{BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation};

use super::*;

fn task(id: &str, started: i64, can_stop: bool) -> BackgroundTask {
    BackgroundTask {
        id: id.into(),
        kind: BackgroundTaskKind::Shell,
        title: format!("Task {id}"),
        detail: Some(format!("run {id}")),
        started_at_ms: Some(started),
        relation: BackgroundTaskRelation::Running,
        can_stop,
        tool_use_id: None,
    }
}

#[test]
fn the_chip_names_one_task_between_turns_and_counts_otherwise() {
    let one = [task("a", 0, true)];
    let named = chip(&one, false, false, 252_000).unwrap_or_else(|| panic!("a chip"));
    assert_eq!((named.mark, named.label.as_str()), (ChipMark::Kind(BackgroundTaskKind::Shell), "Task a · 4m 12s"));
    assert_eq!(named.since, Some(0), "its clock ticks");
    let mid = chip(&one, true, false, 0).map(|c| (c.mark, c.label));
    assert_eq!(mid, Some((ChipMark::Working, "1 running".into())), "mid-turn the chip never changes width with a clock");
    let three = [task("a", 0, true), task("b", 0, true), task("c", 0, true)];
    assert_eq!(chip(&three, false, false, 0).map(|c| (c.mark, c.label)), Some((ChipMark::Still, "3 running".into())));
    assert_eq!(chip(&three, true, true, 0).map(|c| c.label), Some("3".into()), "a narrow pane keeps the count alone");
    assert_eq!(chip(&[], false, false, 0), None);
}

#[test]
fn the_panel_puts_new_tasks_on_top_and_keeps_an_ended_one_in_place() {
    let mut panel = Panel::open(&[task("a", 0, true), task("b", 1_000, true)]);
    let ids = |p: &Panel| p.rows(5_000).into_iter().map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(ids(&panel), ["b", "a"], "newest first");
    panel.sync(&[task("a", 0, true), task("b", 1_000, true), task("c", 4_000, true)], 4_000);
    assert_eq!(ids(&panel), ["c", "b", "a"], "a new task grows the panel upward");
    panel.stopping("b", 4_100);
    assert_eq!(panel.rows(4_200)[1].stop, Stop::Stopping);
    panel.sync(&[task("c", 4_000, true)], 4_500);
    let rows = panel.rows(9_000);
    assert_eq!(ids(&panel), ["c", "b", "a"], "ended rows stay where they were");
    let ended: Vec<(bool, Option<Badge>, Stop, Option<String>)> =
        rows.iter().map(|r| (r.ended, r.badge, r.stop, r.elapsed.clone())).collect();
    assert_eq!(
        ended,
        [
            (false, None, Stop::Ready, Some("5s".into())),
            (true, Some(Badge::Stopped), Stop::None, Some("4s".into())),
            (true, Some(Badge::Done), Stop::None, Some("5s".into())),
        ],
        "an ended row's clock stops where it ended"
    );
    assert_eq!(panel.live(), 1);
}

#[test]
fn a_stop_waits_then_gives_its_button_back_and_a_refusal_clears_every_wait() {
    let mut panel = Panel::open(&[task("a", 0, true), task("b", 0, true)]);
    panel.stopping("a", 1_000);
    assert_eq!(panel.stop_deadline(10_000), Some(11_000));
    assert!(!panel.expire(10_999, 10_000));
    assert!(panel.expire(11_000, 10_000), "a Stop the CLI never confirmed comes back");
    assert_eq!(panel.rows(11_000)[1].stop, Stop::Ready);
    panel.stopping("b", 12_000);
    panel.stops_refused();
    assert_eq!(panel.rows(12_000)[0].stop, Stop::Ready);
}

#[test]
fn only_a_live_stoppable_highlighted_row_stops_from_the_keys() {
    let agy = BackgroundTask { relation: BackgroundTaskRelation::Waiting, ..task("w", 0, false) };
    let mut panel = Panel::open(&[task("a", 0, true), agy]);
    assert_eq!(panel.active_stoppable(), None, "the newest is Agy's: no Stop");
    assert_eq!(panel.rows(0)[0].badge, Some(Badge::Waiting));
    panel.step(true);
    assert_eq!(panel.active_stoppable().as_deref(), Some("a"));
    panel.step(true);
    assert_eq!(panel.active_stoppable().as_deref(), Some("a"), "the highlight stays at the end");
    panel.stopping("a", 0);
    assert_eq!(panel.active_stoppable(), None, "a Stop already asked");
    panel.step(false);
    assert_eq!(panel.rows(0).iter().find(|r| r.active).map(|r| r.id.clone()).as_deref(), Some("w"));
    assert!(panel.any_stoppable());
}

#[test]
fn a_running_rows_clock_rearms_and_an_ended_one_does_not() {
    let mut panel = Panel::open(&[task("a", 0, true)]);
    assert_eq!(panel.next_tick_ms(1_500), Some(501));
    panel.sync(&[], 2_000);
    assert_eq!(panel.next_tick_ms(2_500), None);
}

#[test]
fn an_agy_turn_waits_on_its_waiting_tasks_only() {
    let waiting = BackgroundTask { relation: BackgroundTaskRelation::Waiting, ..task("w", 0, false) };
    let daemon = BackgroundTask { relation: BackgroundTaskRelation::Daemon, ..task("d", 0, false) };
    assert_eq!(waiting_phrase(std::slice::from_ref(&daemon)), None);
    assert_eq!(waiting_phrase(&[waiting, daemon]).as_deref(), Some("Waiting on Task w"));
}
