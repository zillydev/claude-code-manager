//! A fork on each installed CLI: made while its source is live, resumed cold by a `send` that names no model, and still on
//! the model and effort its source ran on, which none of the CLIs keeps by itself.
use super::*;

/// A model and effort that are neither the CLI's defaults nor the sandbox's.
fn picks(provider: Provider) -> (&'static str, Option<&'static str>) {
    match provider {
        Provider::Claude => ("sonnet", Some("high")),
        Provider::Agy => ("gemini-4-neon-low", None),
        Provider::Codex => ("gpt-6-luna", Some("medium")),
        Provider::OpenCode => ("stub/wide", Some("high")),
    }
}

fn fork(live: &Live, session: &str, at: Option<&str>) -> Response {
    live.call(Request::Fork {
        session: session.into(),
        at: at.map(Into::into),
        before: None,
        name: Some("live fork".into()),
        parent: Some("test-owner".into()),
    })
}

/// What the session's last reply says it ran on.
fn ran(live: &Live, session: &str) -> (Option<String>, Option<String>) {
    let doc = address::open(&daemon::disk::roots(&live.cfg), session)
        .unwrap()
        .doc;
    let reply = doc.turns.iter().rev().find_map(|t| t.reply.clone());
    let reply = reply.unwrap_or_else(|| panic!("no reply in {session}"));
    (reply.model, reply.effort)
}

/// A fork whose first prompt names a model alone runs at Codex's own level (the sandbox's `low`), not its source's, which
/// Codex stores with the copy.
fn another_model(live: &Live, source: &str, note: impl Fn(&str)) {
    const OTHER: &str = "gpt-5.6-luna";
    let Response::Forked { session, .. } = fork(live, source, None) else {
        panic!("no fork")
    };
    let sent = live.call(Request::Send {
        session: session.clone(),
        prompt: "Reply with only the codeword I asked you to remember.".into(),
        now: false,
        model: Some(OTHER.into()),
        effort: None,
    });
    assert!(matches!(sent, Response::Sent { .. }), "{sent:?}");
    note(&session);
    live.wait_for_reply(&session, "tangerine");
    let on = (Some(OTHER.to_owned()), Some("low".to_owned()));
    assert_eq!(ran(live, &session), on, "its source's level went along");
}

pub(super) fn verify(provider: Provider) {
    let live = Live::start(provider);
    let (model, effort) = picks(provider);
    let spawned = live.call(Request::Spawn {
        automation: None,
        provider,
        cwd: live.sandbox.workdir(provider, "fork").display().to_string(),
        prompt: asking(
            provider,
            "Remember the codeword tangerine. Reply with only the word ready.",
            &[&[Say::text("ready")]],
        ),
        model: Some(model.into()),
        effort: effort.map(Into::into),
        parent: None,
    });
    let Response::Spawned {
        session: source, ..
    } = spawned
    else {
        panic!("{spawned:?}")
    };
    let note = |session: &str| {
        record("sessions", &[session.to_owned()]);
        let pgid = live.pgid(session).map(|pgid| pgid.to_string());
        record("groups", &pgid.into_iter().collect::<Vec<_>>());
    };
    note(&source);
    live.wait_for_reply(&source, "ready");
    let on = ran(&live, &source);

    let recalls = |session: &str| {
        let ask = "What codeword did I ask you to remember? Reply with only that word.";
        let sent = live.send(session, ask, &[&[Say::text("tangerine")]]);
        assert_eq!(sent, SendAction::Resumed, "a fork is cold");
        note(session);
        live.wait_for_reply(session, "tangerine");
        assert_eq!(ran(&live, session), on, "it goes on as its source ran");
    };
    let Response::Forked {
        session,
        from,
        turn,
        repairs,
        ..
    } = fork(&live, &source, None)
    else {
        panic!("no fork")
    };
    assert_eq!((from, turn, repairs), (source.clone(), 2, Vec::new()));
    let found = daemon::disk::find(&daemon::disk::roots(&live.cfg), &session);
    assert_eq!(
        found.unwrap().session,
        session,
        "readable before it ever runs"
    );
    recalls(&session);
    let parents = ccm_core::persist::ParentsStore::new(
        ConfigDir::new(&live.cfg.config_dir).spawn_parents_json(),
    );
    assert_eq!(parents.load().unwrap()[&session], "test-owner");

    if provider == Provider::Codex {
        another_model(&live, &source, note);
    }

    // A fork that ends on the prompt itself, where the CLI can cut there.
    match (provider, fork(&live, &source, Some("1"))) {
        (Provider::Claude | Provider::Agy, Response::Forked { session, turn, .. }) => {
            assert_eq!(turn, 1);
            let sent = live.send(
                &session,
                "Reply with only the codeword I asked you to remember.",
                &[],
            );
            assert_eq!(sent, SendAction::Resumed);
            note(&session);
            live.wait_for_reply(&session, "tangerine");
        }
        (Provider::Codex | Provider::OpenCode, Response::Error { message, .. }) => {
            assert!(message.contains("use --before"), "{message}");
        }
        (_, other) => panic!("{other:?}"),
    }
    eprintln!(
        "orch-live: {} forked {source} and went on as {on:?}",
        provider.as_str()
    );
    assert!(matches!(
        live.call(Request::Close {
            sessions: Vec::new(),
            all: true
        }),
        Response::Closed { .. }
    ));
}
