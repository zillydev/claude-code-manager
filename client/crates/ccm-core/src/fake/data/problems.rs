//! `error-states`: every notice a turn or a host can end on. A rate limit with its reset, a server error, failed
//! authentication, Agy's exhausted quota and validation-required (with its URL), a crash mid-turn, and two starts that
//! fail (the CLI missing, and an Agy that exits before it opens the session).

use ccm_domain::Provider;
use ccm_domain::backend::chat::TurnFailure;

use super::ScenarioData;
use super::build::{BASE_MS, Scene, chat};
use crate::fake::script::{Beat, DriverScript, Reply, Start};

fn failure(kind: &str, status: Option<u16>, message: &str) -> TurnFailure {
    TurnFailure {
        kind: kind.into(),
        status,
        message: message.into(),
        resets_at: None,
        action_url: None,
        prompts: Vec::new(),
        texts: Vec::new(),
        stop_reason: None,
        limit: None,
    }
}

/// A reply that fails after a thought (Agy's live prompt only leaves the view once a block of its turn settles).
fn failing(failure: TurnFailure) -> Reply {
    Reply::new(vec![Beat::thinking("Let me start on that."), Beat::Fail(failure)])
}

pub(super) fn error_states() -> ScenarioData {
    let mut scene = Scene::new("error-states");
    let (c, a) = (Provider::Claude, Provider::Agy);
    let resets_at = BASE_MS / 1000 + 5 * 3600;
    let rate_limit = TurnFailure { resets_at: Some(resets_at), ..failure("rate_limit", Some(429), "You've hit your usage limit.") };
    let validation = TurnFailure {
        action_url: Some("https://example.com/validate-account".into()),
        ..failure("validation_required", Some(403), "Verify your account to keep using this model.")
    };
    let cases: [(u32, Provider, &str, DriverScript); 8] = [
        (0x901, c, "Hit the rate limit", DriverScript::claude(vec![failing(rate_limit)])),
        (0x902, c, "Server overloaded", DriverScript::claude(vec![failing(failure("server_error", Some(529), "Overloaded"))])),
        (0x903, c, "Signed out", DriverScript::claude(vec![failing(failure("authentication_failed", Some(401), "Invalid API key"))])),
        (0x904, a, "Quota gone", DriverScript::agy(vec![failing(failure("quota_exhausted", None, "The model's quota is exhausted."))])),
        (0x905, a, "Validate the account", DriverScript::agy(vec![failing(validation)])),
        (
            0x906,
            c,
            "Crashed mid-turn",
            DriverScript::claude(vec![Reply::new(vec![
                Beat::text("Starting the refactor now."),
                Beat::Crash { code: Some(134), stderr_tail: vec!["thread 'main' panicked at src/lib.rs:12".into(), "abort".into()] },
            ])]),
        ),
        (
            0x907,
            c,
            "Claude is missing",
            DriverScript::claude(Vec::new()).starting(Start::SpawnError("claude: No such file or directory".into())),
        ),
        (
            0x908,
            a,
            "Agy will not start",
            DriverScript::agy(Vec::new())
                .starting(Start::ExitAtStart { code: Some(1), stderr_tail: vec!["Error: not signed in; run `agy login`".into()] }),
        ),
    ];
    for (ns, provider, title, script) in cases {
        let book = chat(ns, &[("Start the task.", "Starting.")]);
        let id = scene.session(ns, provider, title, "web-app", book.turns());
        scene.script(&id, script);
        scene.live(ns, &[], &["Keep going."]);
    }
    scene.finish()
}
