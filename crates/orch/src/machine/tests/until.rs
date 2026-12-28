use super::*;
#[test]
fn terminal_wait_never_consumes_a_note_or_wakes_for_silence_or_a_question() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let w = r.wait(&[&s], |v| {
        v.until_done = true;
        v.quiet_ms = Some(5);
    });
    assert_eq!(r.m.next_deadline(), None);
    r.advance(MIN);
    r.fact(
        &s,
        Fact::Note {
            text: "note".into(),
            questions: vec![],
        },
    );
    r.fact(&s, Fact::Card(question("which")));
    assert_eq!(r.report(w), None);
    r.fact(
        &s,
        Fact::CardGone {
            request: "which".into(),
        },
    );
    r.ended(&s, "done");
    assert_eq!(r.wakes(w), Some((0, vec![Wake::Done])));
    let regular = r.wait(&[&s], |_| {});
    assert_eq!(r.wakes(regular), Some((2, vec![Wake::Note])));
}

#[test]
fn terminal_wait_honors_timeout_all_idle_and_unsuccessful_exits() {
    for end in [
        exit(true),
        exit(false),
        Fact::TurnEnded {
            ok: false,
            interrupted: true,
            text: None,
        },
        Fact::TurnEnded {
            ok: false,
            interrupted: false,
            text: None,
        },
    ] {
        let mut r = Rig::new();
        let a = r.spawned(Provider::Claude, None);
        let b = r.spawned(Provider::Claude, None);
        let timed = r.wait(&[&a], |v| {
            v.until_done = true;
            v.timeout_ms = Some(50);
        });
        let w = r.wait(&[&a, &b], |v| {
            v.until_done = true;
            v.all = true;
            v.idle = true;
        });
        r.advance(50);
        assert_eq!(r.wakes(timed), Some((124, vec![Wake::Timeout])));
        r.fact(&b, Fact::Background(1));
        r.ended(&b, "done");
        assert!(r.report(w).is_none());
        r.fact(&a, end);
        assert_eq!(r.report(w).unwrap().code, 3);
    }
}
