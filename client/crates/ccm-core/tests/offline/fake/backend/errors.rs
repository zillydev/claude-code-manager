//! `error-states` through the backend: each session's turn or start ends on its own notice, as the hosts report it.

use ccm_domain::backend::chat::{ChatEvent, HostExit, TurnFailure};

use super::{Fb, sid};

fn failure(events: &[ChatEvent]) -> Option<TurnFailure> {
    events.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.clone()) } else { None })
}

fn exit(events: &[ChatEvent]) -> Option<HostExit> {
    events.iter().find_map(|e| if let ChatEvent::Exit { exit } = e { Some(exit.clone()) } else { None })
}

#[test]
fn error_states_surfaces_every_failure_kind() {
    let mut fb = Fb::new("error-states");
    let kinds = [
        (0x901, "rate_limit", Some(429)),
        (0x902, "server_error", Some(529)),
        (0x903, "authentication_failed", Some(401)),
        (0x904, "quota_exhausted", None),
        (0x905, "validation_required", Some(403)),
    ];
    for (ns, kind, status) in kinds {
        let s = sid(ns);
        let events = fb.chats(&s);
        let got = failure(&events).unwrap_or_else(|| panic!("{kind}: no failure in {events:#?}"));
        assert_eq!((got.kind.as_str(), got.status), (kind, status));
        assert_eq!(got.prompts.len(), 1, "{kind}: the failed turn names its prompt");
        assert!(events.iter().any(|e| matches!(e, ChatEvent::TurnEnded { ok: false, .. })), "{kind}");
        assert_eq!(fb.snapshot(&s).failure.map(|f| f.kind), Some(kind.to_owned()), "{kind}: a window attaching now sees it");
    }
    let rate = failure(&fb.chats(&sid(0x901))).and_then(|f| f.resets_at);
    assert!(rate.is_some(), "a rate limit says when it resets");
    let validate = failure(&fb.chats(&sid(0x905))).and_then(|f| f.action_url);
    assert_eq!(validate.as_deref(), Some("https://example.com/validate-account"));

    let crash = exit(&fb.chats(&sid(0x906))).unwrap_or_else(|| panic!("no crash"));
    assert_eq!((crash.code, crash.during_turn, crash.closed), (Some(134), true, false));
    let missing = fb.chats(&sid(0x907));
    let gone = exit(&missing).unwrap_or_else(|| panic!("no exit for the missing CLI"));
    assert!(gone.at_start && gone.stderr_tail.iter().any(|l| l.contains("No such file")), "{gone:?}");
    assert!(
        missing.iter().any(|e| matches!(e, ChatEvent::Returned { texts, .. } if *texts == ["Keep going."])),
        "the prompt goes back: {missing:#?}"
    );
    let refused = fb.chats(&sid(0x908));
    assert_eq!(failure(&refused).map(|f| f.kind), Some("session_start".to_owned()));
    let at_start = exit(&refused).unwrap_or_else(|| panic!("no exit"));
    assert_eq!((at_start.code, at_start.at_start), (Some(1), true));
}

#[test]
fn a_later_snapshot_still_draws_the_crash_and_start_notices_and_a_failures_texts() {
    let mut fb = Fb::new("error-states");
    let crash = fb.snapshot(&sid(0x906));
    assert_eq!((crash.exit.map(|e| (e.code, e.during_turn)), crash.returned), (Some((Some(134), true)), 0), "nothing was waiting");
    for ns in [0x907, 0x908] {
        let start = fb.snapshot(&sid(ns));
        assert_eq!((start.exit.map(|e| e.at_start), start.returned), (Some(true), 1), "{ns:x}: the prompt went back");
    }
    // Agy's failure goes out after its TurnEnded, so the texts must outlive the live turn's reset.
    for ns in 0x901..=0x905 {
        let failed = fb.snapshot(&sid(ns)).failure.unwrap_or_else(|| panic!("{ns:x}: a failure"));
        assert_eq!(failed.texts, ["Keep going."], "{ns:x}: Edit puts the failed prompt back");
        assert_eq!(failure(&fb.chats(&sid(ns))).map(|f| f.texts), Some(vec!["Keep going.".to_owned()]), "{ns:x}: as heard live");
    }
}
