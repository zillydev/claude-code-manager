//! One signed-in sandbox per provider. Only the service ownership check is supplied by the harness.
use super::*;
use ccm_core::persist::ConfigStore;
use ccm_core::timing::poll_until;
use claude_code_manager_core::{
    automations::{
        config::Snapshot,
        plan::{Outcome, Phase},
    },
    registry::RegistryStore,
};
use claude_code_manager_orch::{
    protocol::AnswerSpec,
    scheduler::{self, Action},
};
use std::{fs, path::PathBuf};

struct Running(Option<daemon::Handle>);
impl Drop for Running {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.shutdown().ok();
        }
    }
}

pub(super) fn verify(provider: Provider) {
    let (sandbox, path) = guidance::automation_space();
    let _opencode = (provider == Provider::OpenCode).then(|| sandbox.opencode(Some(&json!({}))));
    let socket = tempfile::tempdir().unwrap();
    let mut cfg = OrchConfig::in_dir(&sandbox.root);
    cfg.custom_roots = true;
    cfg.runtime_dir = socket.path().join("run");
    let exe = PathBuf::from(std::env::var_os("CCM_SHIM_TEST_EXE").expect("scripts/orch-live.sh"));
    cfg.shim_exe = Some(exe.clone());
    cfg.claude_root = sandbox.claude.clone();
    cfg.claude_config_dir = Some(sandbox.claude.clone());
    cfg.codex_root = sandbox.codex_root();
    cfg.home = Some(sandbox.agy_home.clone());
    cfg.agy_home = Ok(sandbox.agy_home.clone());
    cfg.agy_root = sandbox.agy_store();
    cfg.opencode = Some(opencode_kit::home(&sandbox.opencode_home()));
    cfg.path = Some(path);
    let reg = RegistryStore::new(&cfg.config_dir);
    let (id, w) = reg.init_automation("sandbox", "ask", None).unwrap();
    let db = reg.automations();
    const MARKER: &str = "ccm-automation-approval";
    let prompt = match provider {
        Provider::OpenCode => {
            // This space was committed no harness, so its guard would refuse every tool.
            fs::remove_dir_all(w.path.join(".opencode")).unwrap();
            let option = |label: &str| json!({ "label": label, "description": "" });
            let question = json!({ "header": "Color", "question": "Which color?", "options": [option("Red"), option("Blue")] });
            let ask = Say::call("question", json!({ "questions": [question] }));
            asking(provider, "Ask me.", &[&[ask], &[Say::text("Red")]])
        }
        Provider::Codex => {
            // A write outside the workspace needs a blocking approval even outside Plan mode.
            ConfigStore::new(ConfigDir::new(&cfg.config_dir).config_json())
                .update(|settings| {
                    settings.sessions.codex.auto_approve = false;
                    settings.sessions.codex.sandbox = true;
                    Ok(())
                })
                .unwrap();
            format!(
                "Run the shell command `touch ../{MARKER} && printf ccm-tool-output` (it writes outside this folder, so it needs approval), then reply with exactly: ok"
            )
        }
        Provider::Claude | Provider::Agy => {
            let tool = if provider == Provider::Claude {
                "AskUserQuestion"
            } else {
                "ask_question"
            };
            format!(
                "Use the {tool} tool to ask the user one multiple-choice question with options Red and Blue. Wait for their answer and reply only with the chosen word."
            )
        }
    };
    let model = if provider == Provider::Agy {
        "--model gemini-4-carbon-low"
    } else {
        ""
    };
    fs::write(
        w.path.join("run.sh"),
        format!(
            r#"set -eu
id=$("$CCM" session spawn --provider {} {model} '{prompt}')
"$CCM" session wait "$id" --until-done --timeout 120s
"$CCM" automation report --summary answered --quiet
"#,
            provider.as_str()
        ),
    )
    .unwrap();
    let text = "command=['/bin/sh','run.sh']\n[policy]\ntimeout='180s'";
    fs::write(w.path.join("automation.toml"), text).unwrap();
    db.apply(id, Snapshot::parse(text, chrono::Utc::now()).unwrap(), 0)
        .unwrap();
    let mut env = vec![("PATH".to_owned(), cfg.path.clone().unwrap())];
    for (k, v) in [
        ("CCM", &exe),
        ("HOME", &sandbox.agy_home),
        ("CLAUDE_CONFIG_DIR", &cfg.claude_root),
        ("CODEX_HOME", &cfg.codex_root),
        ("CCM_OPENCODE_HOME", &sandbox.opencode_home()),
        ("CCM_ORCH_RUNTIME_DIR", &cfg.runtime_dir),
        ("CCM_ORCH_STATE_DIR", &cfg.state_dir),
        ("CLAUDE_CODE_MANAGER_CONFIG_DIR", &cfg.config_dir),
    ] {
        env.push((k.into(), v.display().to_string()));
    }
    let start = || {
        daemon::start_isolated(
            cfg.clone(),
            Arc::new(SystemClock::new()),
            None,
            scheduler::Sandbox {
                env: env.clone(),
                full_wake: Arc::new(|| true),
                controlled: false,
            },
        )
        .unwrap()
    };
    let mut daemon = Running(Some(start()));
    let call = |request| {
        client::request(&cfg, &request, None)
            .unwrap()
            .deadline(TURN)
            .next()
            .unwrap()
            .unwrap()
    };
    let run = call(Request::Automation(Action::Run { id, slot: None }));
    assert!(matches!(run, Response::Automation { .. }), "{run:?}");
    let active = || db.load().unwrap().automations[&id].active.clone();
    assert!(poll_until(TURN, || active().is_none_or(|a| a.phase == Phase::Waiting)));
    let log = reg.hook_log(1).unwrap();
    assert!(
        log.entries.is_empty(),
        "unexpected automation refusals: {}",
        serde_json::to_string(&log).unwrap()
    );
    let a = active().expect("the provider must block on a card before settling");
    assert_eq!(a.phase, Phase::Waiting);
    let link = &a.sessions[0];
    let session = link
        .canonical_id
        .clone()
        .unwrap_or_else(|| link.session.clone());
    record("sessions", std::slice::from_ref(&session));
    assert_eq!(call(Request::Reload), Response::Reloading);
    daemon.0.take().unwrap().join().unwrap();
    daemon.0 = Some(start());
    let Response::Waited(report) = call(Request::Wait(WaitSpec {
        sessions: vec![session.clone()],
        timeout_ms: Some(30000),
        ..Default::default()
    })) else {
        panic!()
    };
    let card = report.sessions[0].card.as_ref().unwrap();
    let marker = w.path.parent().unwrap().join(MARKER);
    let answer = if provider == Provider::Codex {
        assert_eq!(card.kind, "permission");
        assert!(card.text.contains(MARKER), "{card:?}");
        assert!(!marker.try_exists().unwrap(), "command ran before approval");
        AnswerSpec::Allow
    } else {
        assert_eq!(card.kind, "questions");
        AnswerSpec::Choose {
            picks: vec!["1".into()],
        }
    };
    let answer = call(Request::Answer {
        session: session.clone(),
        request: card.request.clone(),
        answer,
    });
    assert!(matches!(answer, Response::Answered { .. }), "{answer:?}");
    assert!(poll_until(TURN, || active().is_none()));
    let row = db.history(id).entries().unwrap().pop().unwrap();
    assert_eq!(row.outcome, Some(Outcome::Quiet), "{row:?}");
    assert_eq!(row.extra["reports"][0]["summary"], "answered");
    if provider == Provider::Codex {
        assert!(marker.is_file(), "the approved command must run");
    }
    assert!(matches!(
        call(Request::Close {
            sessions: vec![session],
            all: false
        }),
        Response::Closed { .. }
    ));
}
