//! A fork as the machine records it: known at once, owned, and started on what its last kept reply ran on.

use super::super::Forked;
use super::*;

fn forked(r: &mut Rig, provider: Provider, parent: Option<&str>) -> ConnId {
    let conn = r.next_conn;
    r.next_conn += 1;
    let fork = Forked {
        session: "fork".into(),
        from: "source".into(),
        provider,
        cwd: "/w".into(),
        model: Some("v/a".into()),
        effort: Some("high".into()),
        parent: parent.map(Into::into),
        turn: 2,
        turn_id: "2".into(),
        repairs: Vec::new(),
    };
    r.input(Input::Forked {
        conn,
        fork: Box::new(fork),
    });
    conn
}

fn send(r: &mut Rig, model: Option<&str>, effort: Option<&str>) {
    r.request(Request::Send {
        session: "fork".into(),
        prompt: "go".into(),
        now: false,
        model: model.map(Into::into),
        effort: effort.map(Into::into),
    });
}

/// What the last cold start was asked to run on.
fn resumed(r: &Rig) -> (Option<&str>, Option<&str>) {
    let last = r.effects.iter().rev().find_map(|e| match e {
        Effect::Host(HostCmd::Resume { model, effort, .. }) => {
            Some((model.as_deref(), effort.as_deref()))
        }
        _ => None,
    });
    last.unwrap()
}

/// The machine of a daemon started on `r`'s journal.
fn restarted(r: &Rig) -> Rig {
    let mut later = Rig::new();
    later.input(Input::Recovered(r.recovered()));
    later
}

const ALL: [Provider; 4] = [
    Provider::Claude,
    Provider::Agy,
    Provider::Codex,
    Provider::OpenCode,
];

#[test]
fn a_forks_first_prompt_starts_it_on_its_sources_model_before_and_after_a_restart() {
    for provider in ALL {
        let mut r = Rig::new();
        forked(&mut r, provider, None);
        for mut r in [restarted(&r), r] {
            send(&mut r, None, None);
            assert_eq!(resumed(&r), (Some("v/a"), Some("high")), "{provider:?}");
        }
    }
}

#[test]
fn a_model_named_on_the_first_prompt_replaces_the_sources_and_its_effort() {
    for provider in ALL {
        let mut r = Rig::new();
        forked(&mut r, provider, None);
        send(&mut r, Some("v/b"), None);
        assert_eq!(resumed(&r), (Some("v/b"), None), "{provider:?}");
        let later = restarted(&r);
        let kept = later.m.session("fork").unwrap();
        if provider != Provider::OpenCode {
            assert_eq!((kept.model.as_deref(), &kept.effort), (Some("v/b"), &None));
        }
        let mut r = Rig::new();
        forked(&mut r, provider, None);
        send(&mut r, None, Some("low"));
        assert_eq!(resumed(&r), (Some("v/a"), Some("low")), "{provider:?}");
    }
}

/// Once it has run, OpenCode's own record of what a session runs on is the one that counts.
#[test]
fn only_an_opencode_forks_first_start_names_its_sources_model() {
    let mut r = Rig::new();
    forked(&mut r, Provider::OpenCode, None);
    send(&mut r, None, None);
    r.ended("fork", "done");
    r.fact("fork", exit(true));
    for mut r in [restarted(&r), r] {
        send(&mut r, None, None);
        assert_eq!(resumed(&r), (None, None));
    }
}

#[test]
fn a_fork_nests_under_the_id_its_caller_goes_by_now() {
    let mut r = Rig::new();
    let conn = r.request(Request::Spawn {
        automation: None,
        provider: Provider::Codex,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: None,
    });
    let minted = r.started().unwrap();
    r.fact(
        &minted,
        Fact::Info {
            native: Some("codex-1".into()),
            models: Vec::new(),
        },
    );
    assert_eq!(r.replies(conn).len(), 1);
    let conn = forked(&mut r, Provider::Claude, Some(&minted));
    assert!(matches!(
        r.replies(conn).as_slice(),
        [Response::Forked { turn: 2, .. }]
    ));
    assert_eq!(
        r.m.session("fork").unwrap().parent.as_deref(),
        Some("codex-1")
    );
    send(&mut r, None, None);
    let env = r.effects.iter().rev().find_map(|e| match e {
        Effect::Host(HostCmd::Resume { env, .. }) => Some(env.clone()),
        _ => None,
    });
    let parent = (super::super::PARENT_ENV.to_owned(), "codex-1".to_owned());
    assert!(env.unwrap().contains(&parent));
}

/// The app lists the copy as soon as it is written, so its user can have sent to it by now.
#[test]
fn a_fork_already_running_keeps_its_host() {
    let mut r = Rig::new();
    r.input(Input::Known {
        session: "fork".into(),
        provider: Provider::Claude,
        cwd: "/w".into(),
    });
    send(&mut r, Some("v/b"), None);
    r.fact("fork", Fact::Running);
    forked(&mut r, Provider::Claude, Some("owner"));
    let s = r.m.session("fork").unwrap();
    assert_eq!((s.state, s.model.as_deref()), (State::Running, Some("v/b")));
    assert_eq!(s.parent.as_deref(), Some("owner"));
    let later = restarted(&r);
    let s = later.m.session("fork").unwrap();
    assert_eq!(
        (s.model.as_deref(), s.parent.as_deref()),
        (Some("v/b"), Some("owner"))
    );
}

/// A fork the app ran before the daemon recorded it, closed since: the daemon that saw it, and one started on its journal.
fn ran_before_it_was_recorded(
    provider: Provider,
    model: Option<&str>,
    effort: Option<&str>,
) -> [Rig; 2] {
    let mut r = Rig::new();
    r.input(Input::Known {
        session: "fork".into(),
        provider,
        cwd: "/w".into(),
    });
    send(&mut r, model, effort);
    r.fact("fork", Fact::Running);
    let own = Fact::Settings {
        model: Some("v/own".into()),
        effort: Some("low".into()),
    };
    r.fact("fork", own);
    forked(&mut r, provider, Some("owner"));
    r.ended("fork", "done");
    r.fact("fork", exit(true));
    [restarted(&r), r]
}

#[test]
fn a_fork_that_already_ran_keeps_the_effort_chosen_for_it_after_a_restart() {
    for mut r in ran_before_it_was_recorded(Provider::Claude, Some("v/b"), Some("low")) {
        send(&mut r, Some("v/c"), None);
        assert_eq!(resumed(&r), (Some("v/c"), Some("low")));
    }
}

#[test]
fn an_opencode_fork_that_already_ran_is_told_no_model_after_a_restart() {
    for mut r in ran_before_it_was_recorded(Provider::OpenCode, None, None) {
        send(&mut r, None, None);
        assert_eq!(resumed(&r), (None, None));
    }
}
