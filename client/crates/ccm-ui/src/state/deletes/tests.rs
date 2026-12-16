//! Two deletes asked from one window before either is answered: whichever order their answers come in, and whether
//! they fold in separate frames or in one, every refusal and warning reaches the report, and clean answers alone show
//! none.

use ccm_domain::{Event, SessionId};

use std::collections::BTreeMap;

use super::{Deletes, followed};
use crate::state::catalog::{Data, Deleted};

fn sid(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

#[derive(Clone, Copy, Debug)]
enum Answer {
    Clean,
    Refused,
    Warned,
}

/// The backend's answer to deleting `id`.
fn answer(id: &str, how: Answer) -> Event {
    let (sessions, refused, warnings) = match how {
        Answer::Clean => (vec![sid(id)], Vec::new(), Vec::new()),
        Answer::Refused => (Vec::new(), vec![(sid(id), format!("{id} is busy"))], Vec::new()),
        Answer::Warned => (vec![sid(id)], Vec::new(), vec![format!("{id}'s notes stay")]),
    };
    Event::Deleted { sessions, refused, warnings }
}

/// What a report must hold for `id` answered `how`: its refusal or warning line, nothing for a clean answer.
fn expected(id: &str, how: Answer, report: &mut Deleted) {
    match how {
        Answer::Clean => report.sessions.push(sid(id)),
        Answer::Refused => report.refused.push((sid(id), format!("{id} is busy"))),
        Answer::Warned => {
            report.sessions.push(sid(id));
            report.warnings.push(format!("{id}'s notes stay"));
        }
    }
}

/// Asks deletes of `a` then `b`, answers them in `order`, the window reading the catalog after each answer when
/// `frames`, else once after both; the report it is left with.
fn run(a: Answer, b: Answer, b_first: bool, frames: bool) -> Option<Deleted> {
    let (mut data, mut window) = (Data::default(), Deletes::default());
    window.ask_each(vec![vec![sid("a")]], Vec::new());
    window.ask_each(vec![vec![sid("b")]], Vec::new());
    let order = if b_first { [("b", b), ("a", a)] } else { [("a", a), ("b", b)] };
    for (id, how) in order {
        data.absorb(answer(id, how));
        if frames {
            window.follow(&data.deleted);
        }
    }
    window.follow(&data.deleted);
    assert!(window.pending.is_empty(), "both answers end their deletes");
    window.report().cloned()
}

#[test]
fn overlapping_deletes_keep_every_refusal_and_warning_in_either_order() {
    use Answer::{Clean, Refused, Warned};
    let cases = [(Refused, Clean), (Clean, Refused), (Warned, Clean), (Clean, Warned), (Refused, Refused), (Warned, Refused)];
    for (a, b) in cases {
        for b_first in [false, true] {
            for frames in [true, false] {
                let case = format!("a {a:?}, b {b:?}, b first {b_first}, one frame each {frames}");
                let report = run(a, b, b_first, frames).unwrap_or_else(|| panic!("{case}: no report"));
                let mut want = Deleted::default();
                let order = if b_first { [("b", b), ("a", a)] } else { [("a", a), ("b", b)] };
                order.into_iter().for_each(|(id, how)| expected(id, how, &mut want));
                assert_eq!(report, want, "{case}");
            }
        }
    }
}

#[test]
fn overlapping_clean_deletes_report_nothing() {
    for b_first in [false, true] {
        for frames in [true, false] {
            assert_eq!(run(Answer::Clean, Answer::Clean, b_first, frames), None, "b first {b_first}, frames {frames}");
        }
    }
}

#[test]
fn a_new_ask_clears_a_shown_report_and_an_answer_for_another_window_is_not_this_ones() {
    let (mut data, mut window) = (Data::default(), Deletes::default());
    window.ask_each(vec![vec![sid("a")]], Vec::new());
    data.absorb(answer("a", Answer::Refused));
    data.absorb(answer("elsewhere", Answer::Refused));
    assert_eq!(window.follow(&data.deleted), Vec::<SessionId>::new());
    assert_eq!(window.report().map(|r| r.refused.len()), Some(1), "only this window's refusal");
    window.ask_each(vec![vec![sid("b")]], Vec::new());
    assert_eq!(window.report(), None, "a new delete clears the last one's report");
    data.absorb(answer("b", Answer::Clean));
    assert_eq!(window.follow(&data.deleted), [sid("b")], "the deleted session leaves the window");
    assert_eq!(window.report(), None, "and a clean answer shows nothing");
    window.follow(&data.deleted);
    assert_eq!(window.seen, 3, "an answer read once is not read again");
}

/// Another window's delete of `a` alone, answered before or after this window's delete of `a` and `b`: it ends nothing
/// here, and this window's answer still reports both refusals.
#[test]
fn an_answer_to_an_overlapping_delete_from_elsewhere_leaves_this_windows_in_flight() {
    let refused = |ids: &[&str]| Event::Deleted {
        sessions: Vec::new(),
        refused: ids.iter().map(|id| (sid(id), format!("{id} is busy"))).collect(),
        warnings: Vec::new(),
    };
    for foreign_first in [true, false] {
        let (mut data, mut window) = (Data::default(), Deletes::default());
        window.ask_each(vec![vec![sid("a"), sid("b")]], Vec::new());
        let (first, second) = if foreign_first { (refused(&["a"]), refused(&["a", "b"])) } else { (refused(&["a", "b"]), refused(&["a"])) };
        data.absorb(first);
        window.follow(&data.deleted);
        if foreign_first {
            assert_eq!(window.pending, [vec![sid("a"), sid("b")]], "the foreign answer ends nothing here");
            assert_eq!(window.report(), None);
        }
        data.absorb(second);
        window.follow(&data.deleted);
        assert!(window.pending.is_empty(), "foreign first {foreign_first}");
        let report = window.report().unwrap_or_else(|| panic!("foreign first {foreign_first}: no report"));
        let ids: Vec<&str> = report.refused.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["a", "b"], "foreign first {foreign_first}: b's refusal stays and a's is not doubled");
    }
}

/// The open session deleted under its old id or under the new one a rekey in the same refresh gave it closes; one only
/// rekeyed is followed, and one neither touched stays.
#[test]
fn the_open_session_closes_when_deleted_under_either_id_and_follows_a_rekey_otherwise() {
    let (old, new, other) = (sid("old"), sid("new"), sid("other"));
    let rekeyed = BTreeMap::from([(old.clone(), new.clone())]);
    assert_eq!(followed(&old, std::slice::from_ref(&new), &rekeyed), Some(None), "deleted under its new id");
    assert_eq!(followed(&old, std::slice::from_ref(&old), &rekeyed), Some(None), "deleted under its old id");
    assert_eq!(followed(&old, &[], &rekeyed), Some(Some(new)), "only rekeyed");
    assert_eq!(followed(&other, &[], &rekeyed), None, "untouched");
}
