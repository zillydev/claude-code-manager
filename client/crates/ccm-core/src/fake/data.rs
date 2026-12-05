//! Named scenario data for the fake backend: session rows, their transcripts, meta, settings and a driver script per
//! session that talks, all pure and deterministic (fixed ids and timestamps), so a view or L3 test sees the same
//! state on every run.

mod agy;
mod book;
mod build;
mod cards;
mod chat;
mod family;
mod inbox;
mod live;
mod long;
mod problems;
mod requests;
mod shell;
mod torture;

use std::collections::BTreeMap;

use ccm_domain::backend::chat::{ImageAttachment, PromptId};
use ccm_domain::backend::composer::ComposerDoc;
use ccm_domain::backend::meta::MetaDoc;
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::transcript::Transcript;
use ccm_domain::{Provider, SessionId, SessionRow};

use super::script::{DriverScript, FakeProbe};

pub use build::{BASE_MS, LIVE_CLOCK_MS};
pub(super) use build::{hands_over, latest_prompt};
pub use shell::SESSION_IDS;
pub(super) use shell::idle;

/// Every scenario `scenario_data` builds.
pub const DATA_SCENARIOS: [&str; 21] = [
    "inbox",
    "empty",
    "long-session",
    "claude-streaming",
    "agy-streaming",
    "claude-question",
    "agy-interaction-question",
    "agy-elicitation-form",
    "permission-warning",
    "queued-three",
    "error-states",
    "torture-formatting",
    "lineage-family",
    "rewound-branch",
    "cards",
    "slash-output",
    "agy-detached",
    "agy-old",
    "activity-retry",
    "agy-rekey",
    "chat-start",
];

/// One scenario: what discovery lists, what each file renders to, the user's meta and settings, and how each session's
/// CLI answers.
#[derive(Clone, Debug, PartialEq)]
pub struct ScenarioData {
    pub name: &'static str,
    /// Most recently changed first.
    pub rows: Vec<SessionRow>,
    /// Each row's file at its tip.
    pub transcripts: BTreeMap<SessionId, Transcript>,
    /// Read-only rewound-branch views (`Transcript.branch` names the leaf).
    pub branches: Vec<Transcript>,
    pub meta: MetaDoc,
    pub settings: Config,
    /// The sessions whose CLI says more than an echo.
    pub scripts: BTreeMap<SessionId, DriverScript>,
    /// Sessions the scenario shows mid-turn: their prompts go out as it loads.
    pub live: Vec<LiveStart>,
    /// The image files on the fake's disk, by path: what `Command::ReadImage` reads.
    pub images: BTreeMap<String, ImageAttachment>,
    /// What a session with no script of its own (one `NewSession` minted) plays, per provider; none echoes.
    pub fresh: BTreeMap<Provider, DriverScript>,
    /// How each provider's CLI answers a probe of what it offers; one missing answers at once.
    pub probes: BTreeMap<Provider, FakeProbe>,
    /// The stored drafts and picks (`composer.json`).
    pub composer: ComposerDoc,
    /// Prompts kept for each session's next showing (`returned.json`).
    pub returned: BTreeMap<SessionId, Vec<String>>,
    /// Prompts an earlier run sent that no CLI took (`pending.json`): the backend hands them back as a restart after a
    /// crash would.
    pub pending: BTreeMap<SessionId, Vec<(PromptId, String)>>,
}

/// A session a scenario starts on load: the held points are set first, then the first prompt is sent with nothing
/// running and the rest behind it, so the session sits mid-turn (or on its card) as the scenario opens.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveStart {
    pub session: SessionId,
    pub hold: Vec<String>,
    pub prompts: Vec<(PromptId, String)>,
}

/// The scenario `name` (the shell's `idle` and `busy`, or any of `DATA_SCENARIOS`), built fresh.
pub fn scenario_data(name: &str) -> Option<ScenarioData> {
    Some(match name {
        "idle" => shell::idle(),
        "busy" => shell::busy(),
        "inbox" => inbox::inbox(),
        "empty" => build::Scene::new("empty").finish(),
        "long-session" => long::long_session(),
        "claude-streaming" => live::claude_streaming(),
        "agy-streaming" => live::agy_streaming(),
        "claude-question" => requests::claude_question(),
        "agy-interaction-question" => requests::agy_interaction_question(),
        "agy-elicitation-form" => requests::agy_elicitation_form(),
        "permission-warning" => requests::permission_warning(),
        "queued-three" => live::queued_three(),
        "error-states" => problems::error_states(),
        "torture-formatting" => torture::torture_formatting(),
        "lineage-family" => family::lineage_family(),
        "rewound-branch" => family::rewound_branch(),
        "cards" => cards::cards(),
        "slash-output" => chat::slash_output(),
        "agy-detached" => agy::agy_detached(),
        "agy-old" => agy::agy_old(),
        "activity-retry" => chat::activity_retry(),
        "agy-rekey" => agy::agy_rekey(),
        "chat-start" => chat::chat_start(),
        _ => return None,
    })
}
