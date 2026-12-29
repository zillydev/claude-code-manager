use std::collections::BTreeMap;
use std::sync::Arc;

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{Applied, ChatInfo, HostPhase, ModelChoice};
use ccm_domain::{Provider, SessionRow, SessionState};

use super::{row_model_label, status};
use crate::list::tier::Tier;
use crate::state::catalog::tests::{row, sid};
use crate::state::catalog::{Data, SessionChat};
use crate::tokens::glyphs::Status;

fn ran(provider: Provider, model: Option<&str>, effort: Option<&str>) -> SessionRow {
    SessionRow { provider, model: model.map(str::to_owned), effort: effort.map(str::to_owned), ..row("s") }
}

fn listed(id: &str, label: &str, default_effort: Option<&str>) -> ModelChoice {
    let efforts = ["low", "medium", "high"].map(str::to_owned).to_vec();
    ModelChoice { id: id.into(), label: label.into(), efforts, default_effort: default_effort.map(str::to_owned), ..ModelChoice::default() }
}

fn data(r: &SessionRow, infos: Vec<ChatInfo>, host: Option<(HostPhase, Applied)>) -> Data {
    let mut data = Data::default();
    for info in infos {
        data.absorb(ccm_domain::Event::ProviderInfo { info });
    }
    data.rows = Arc::new(vec![r.clone()]);
    if let Some((phase, settings)) = host {
        data.chat = Arc::new(BTreeMap::from([(r.id.clone(), Arc::new(SessionChat { phase, settings, ..SessionChat::default() }))]));
    }
    data
}

fn info(provider: Provider, models: Vec<ModelChoice>) -> ChatInfo {
    ChatInfo { provider, models, ..ChatInfo::default() }
}

fn label(r: &SessionRow, infos: Vec<ChatInfo>) -> Option<String> {
    row_model_label(&data(r, infos, None), r)
}

#[test]
fn a_row_names_its_model_as_the_chip_does_then_its_effort() {
    let (c, a, x) = (Provider::Claude, Provider::Agy, Provider::Codex);
    assert_eq!(label(&ran(c, Some("claude-opus-5-5"), Some("high")), vec![]).as_deref(), Some("Opus 5.5 · high"));
    assert_eq!(label(&ran(c, Some("claude-opus-5-5"), None), vec![]).as_deref(), Some("Opus 5.5"), "no effort recorded");
    assert_eq!(label(&ran(c, None, Some("high")), vec![]), None, "nothing names a model");
    assert_eq!(label(&ran(c, Some(""), None), vec![]), None);
    let codex = || vec![info(x, vec![listed("gpt-6.2-sol", "GPT-6.2-Sol", Some("low"))])];
    assert_eq!(label(&ran(x, Some("gpt-6.2-sol"), Some("xhigh")), codex()).as_deref(), Some("GPT-6.2-Sol · xhigh"), "its CLI's label");
    assert_eq!(label(&ran(x, Some("gpt-6.2-sol"), Some("xhigh")), vec![]).as_deref(), Some("gpt-6.2-sol · xhigh"), "before any list");
    assert_eq!(
        label(&ran(x, Some("gpt-6.2-sol"), None), codex()).as_deref(),
        Some("GPT-6.2-Sol"),
        "never the model's default as if recorded"
    );
    let agy = || vec![info(a, vec![listed("gemini-4-neon", "Gemini 4 Neon", None)])];
    assert_eq!(label(&ran(a, Some("gemini-4-neon"), Some("high")), agy()).as_deref(), Some("Gemini 4 Neon · high"));
    assert_eq!(label(&ran(a, Some("gemini-4-neon-high"), None), agy()).as_deref(), Some("Gemini 4 Neon · high"), "a leveled id split");
    let o = Provider::OpenCode;
    let opencode = || vec![info(o, vec![listed("moonshotai/kimi-k3", "Kimi K3", Some("default"))])];
    assert_eq!(label(&ran(o, Some("moonshotai/kimi-k3"), Some("default")), opencode()).as_deref(), Some("Kimi K3"), "no level picked");
    assert_eq!(label(&ran(o, Some("moonshotai/kimi-k3"), Some("thinking")), opencode()).as_deref(), Some("Kimi K3 · thinking"));
    let other = vec![info(c, vec![listed("gemini-4-neon", "Not Agy's", None)])];
    assert_eq!(label(&ran(a, Some("gemini-4-neon"), None), other).as_deref(), Some("gemini-4-neon"), "only its own provider's list");
}

#[test]
fn a_running_hosts_settings_win_over_what_the_file_says() {
    let r = ran(Provider::Claude, Some("claude-opus-5-5"), Some("high"));
    let applied = |model: Option<&str>, effort: Option<&str>| Applied {
        model: model.map(str::to_owned),
        effort: effort.map(str::to_owned),
        ..Applied::default()
    };
    let hosted = |phase, settings| row_model_label(&data(&r, vec![], Some((phase, settings))), &r);
    let sonnet = applied(Some("claude-sonnet-5-5"), Some("max"));
    assert_eq!(hosted(HostPhase::Live, sonnet.clone()).as_deref(), Some("Sonnet 5.5 · max"));
    assert_eq!(hosted(HostPhase::Starting, sonnet.clone()).as_deref(), Some("Sonnet 5.5 · max"), "a host on its way");
    assert_eq!(hosted(HostPhase::Exited, sonnet).as_deref(), Some("Opus 5.5 · high"), "an exited host's last word is stale");
    assert_eq!(hosted(HostPhase::Live, applied(None, Some("low"))).as_deref(), Some("Opus 5.5 · high"), "until it names a model");
    assert_eq!(hosted(HostPhase::Live, applied(Some("default"), None)).as_deref(), Some("Opus 5.5 · high"), "or a real one");

    let x = ran(Provider::Codex, Some("gpt-6.2-sol"), Some("high"));
    let own = info(Provider::Codex, vec![listed("gpt-6.3-astra", "GPT-6.3-Astra", Some("medium"))]);
    let mut d = data(&x, vec![], Some((HostPhase::Live, applied(Some("gpt-6.3-astra"), None))));
    let chat = Arc::make_mut(Arc::make_mut(&mut d.chat).get_mut(&sid("s")).unwrap_or_else(|| panic!("no fold")));
    chat.info = Some(own);
    assert_eq!(row_model_label(&d, &x).as_deref(), Some("GPT-6.3-Astra · medium"), "the host's list, the level it runs at unpicked");
}

#[test]
fn status_and_tiers_distinguish_waiting_unread_running_and_background() {
    let finished = SessionRow { awaiting_input: true, ..row("s") };
    let mid_turn = SessionRow { awaiting_input: false, ..row("s") };
    let host = |state| SessionActivity { waiting_since_ms: None, session: sid("s"), state, phase: HostPhase::Live, window: None };

    assert_eq!(status(&mid_turn, Some(&host(SessionState::AwaitingInput)), false), Status::Waiting);
    assert_eq!(status(&finished, Some(&host(SessionState::Idle)), true), Status::Unread);
    assert_eq!(status(&mid_turn, Some(&host(SessionState::Running)), true), Status::Running);
    assert_eq!(status(&finished, Some(&host(SessionState::Background)), false), Status::Background);
    assert_eq!(status(&mid_turn, Some(&host(SessionState::Background)), true), Status::Background);
    assert_eq!(status(&finished, Some(&host(SessionState::Background)), true), Status::Background);
    assert!(Tier::of(Status::Waiting) < Tier::of(Status::Unread));
    assert!(Tier::of(Status::Unread) < Tier::of(Status::Running));
    assert!(Tier::of(Status::Running) < Tier::of(Status::Background));
    assert!(Tier::of(Status::Background) < Tier::of(Status::Idle));
}
