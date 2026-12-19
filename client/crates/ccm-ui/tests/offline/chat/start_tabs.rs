//! A new session's start screen chooses its provider: the panel's Tab (⇧Tab) shows the next (previous) provider's tab
//! of three, a tab whose CLI listed nothing saying so, keeping the draft
//! and each tab's own choice (`start_key`), and a start screen opens on the tab chosen last in its folder; the first
//! send names the tab's provider to core, then replays the tab's choice, then sends, and from then on the session shows
//! only its own provider's models, with no tabs.

use std::collections::BTreeMap;

use ccm_core::persist::InfoStore;
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};
use ccm_domain::backend::composer::{Pick, session_key, start_key};
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{HOSTED, box_text, enter, show};
use crate::support::{Replay, Seed, TestApp, click, elements, press, settle, type_text};

fn choice(id: &str, label: &str, resolved: Option<&str>, efforts: &[&str]) -> ModelChoice {
    ModelChoice {
        id: id.into(),
        label: label.into(),
        efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
        description: None,
        resolved: resolved.map(str::to_owned),
        default_effort: None,
        fast_description: None,
        default_fast: None,
    }
}

pub const ASTRA_EFFORTS: [&str; 7] = ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"];

/// Each provider's cached models, as its CLI last listed them: Claude's aliases, Agy's one row per model, and Codex's
/// `model/list` rows (codex-cli 0.177.1) with their default levels.
fn infos() -> [ChatInfo; 3] {
    let levels = ["low", "medium", "high", "xhigh", "max"];
    let claude = ChatInfo {
        provider: Provider::Claude,
        models: vec![
            choice("default", "Default (recommended)", Some("claude-opus-5-5"), &levels),
            choice("fable", "Fable", Some("claude-fable-5-2"), &levels),
            choice("sonnet", "Sonnet", Some("claude-sonnet-5-5"), &levels),
        ],
        default_model: Some("claude-opus-5-5".into()),
        ..ChatInfo::default()
    };
    let agy = ChatInfo {
        provider: Provider::Agy,
        models: vec![
            choice("gemini-4-neon", "Gemini 4 Neon", None, &["low", "high"]),
            choice("gemini-4-carbon", "Gemini 4 Carbon", None, &["low", "high"]),
        ],
        default_model: Some("gemini-4-neon".into()),
        ..ChatInfo::default()
    };
    let six = &ASTRA_EFFORTS[..6];
    let codex = |id: &str, label: &str, about: &str, efforts: &[&str], default: &str| ModelChoice {
        description: Some(about.into()),
        default_effort: Some(default.into()),
        ..choice(id, label, None, efforts)
    };
    let codex = ChatInfo {
        provider: Provider::Codex,
        version: Some("0.177.1".into()),
        models: vec![
            codex("gpt-6.3-astra", "GPT-6.3-Astra", "Our most capable and intuitive model.", &ASTRA_EFFORTS, "medium"),
            codex("gpt-6.2-sol", "GPT-6.2-Sol", "Fast, go-to model for coding and everyday work.", six, "low"),
            codex("gpt-6.2-astra", "GPT-6.2-Astra", "Previous generation model for complex coding and professional work.", six, "low"),
            codex("gpt-6.1-terra", "GPT-6.1 Terra", "Efficient model that excels at visual understanding and computer use.", six, "low"),
            codex("gpt-6.1-sol", "GPT-6.1-Sol", "Previous generation model for coding and everyday work.", six, "low"),
            codex("gpt-6-astra", "GPT-6-Astra", "Previous generation model for complex coding and professional work.", six, "medium"),
            codex("gpt-6-sol", "GPT-6-Sol", "Legacy model for coding and everyday work.", six, "medium"),
            codex("gpt-6-luna", "GPT-6-Luna", "Fast and affordable model for easier tasks.", &levels, "medium"),
            codex("gpt-5.6-luna", "GPT-5.6-Luna", "Legacy fast model for simpler tasks.", &levels, "medium"),
        ],
        default_model: Some("gpt-6.3-astra".into()),
        ..ChatInfo::default()
    };
    [claude, agy, codex]
}

/// Claude's and Agy's cached models; Codex has listed none.
pub fn both_cached() -> Seed {
    let [claude, agy, _] = infos();
    cached([claude, agy])
}

/// Every provider's cached models.
pub fn three_cached() -> Seed {
    cached(infos())
}

/// The provider lists in the cache a new session's tabs read.
fn cached<const N: usize>(providers: [ChatInfo; N]) -> Seed {
    Seed::new().files(move |config, _| {
        let store = InfoStore::new(config.path().join("chat-info.json"));
        let infos: BTreeMap<Provider, ChatInfo> = providers.into_iter().map(|i| (i.provider, i)).collect();
        store.save(&infos).unwrap_or_else(|e| panic!("{e}"));
    })
}

/// A new session's start screen in `cwd`, the caret in its box.
fn start_in(app: &mut TestApp, cwd: &str) {
    app.rt.update(|s, _| s.new_session(cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    click(&mut app.rt, "composer");
}

fn option_p(rt: &mut Runtime<State>) {
    press(rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
    settle(rt);
}

fn key(rt: &mut Runtime<State>, key: Key) {
    press(rt, key, Mods::default());
    settle(rt);
}

fn shift_tab(rt: &mut Runtime<State>) {
    press(rt, Key::Tab, Mods { shift: true, ..Mods::default() });
    settle(rt);
}

/// The stored pick under `key`, as every window sees it now.
fn pick(rt: &Runtime<State>, key: &str) -> Option<Pick> {
    rt.state.shared().composer_doc().picks.get(key).cloned()
}

fn model(pick: Option<Pick>) -> Option<String> {
    pick.and_then(|p| p.model)
}

fn label(rt: &Runtime<State>, row: &str) -> Option<String> {
    elements(rt).text_in(row, "label").map(str::to_owned)
}

#[test]
fn tab_shows_the_other_provider_keeping_the_draft_and_each_tabs_choice() {
    let mut app = both_cached().start();
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    start_in(&mut app, &cwd);
    app.pump_until("both providers' models", |rt| rt.state.data().infos.len() == 2);
    type_text(&mut app.rt, "half a thought");
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Claude), "no tab chosen in the folder yet: the default provider");
    option_p(&mut app.rt);
    assert!(elements(&app.rt).has("model-tab-claude") && elements(&app.rt).has("model-tab-agy"), "both tabs on a start screen");
    assert_eq!(label(&app.rt, "model-row-1").as_deref(), Some("Fable 5.2"));
    key(&mut app.rt, Key::Text("2".into()));
    assert_eq!(model(pick(&app.rt, &start_key(&cwd, Provider::Claude))).as_deref(), Some("fable"), "the Claude tab's own");
    assert_eq!(pick(&app.rt, &session_key(&app.rt.state.active_id().cloned().unwrap_or_else(|| panic!("no session")))), None);

    app.advance_clock(1_000);
    option_p(&mut app.rt);
    key(&mut app.rt, Key::Tab);
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Agy));
    assert!(app.rt.state.chat.model.is_some(), "the panel stays open on the other tab");
    assert_eq!(label(&app.rt, "model-row-0").as_deref(), Some("Gemini 4 Neon"), "Agy's models");
    assert_eq!(elements(&app.rt).label_in("new-session-header", "provider"), Some("agy"), "the header follows the tab");
    assert_eq!(box_text(&app.rt), "half a thought", "the draft stays");
    assert_eq!(app.rt.state.chat_chip(false), "Gemini 4 Neon", "the chip follows the tab, at Agy's default");
    key(&mut app.rt, Key::Text("2".into()));
    assert_eq!(model(pick(&app.rt, &start_key(&cwd, Provider::Agy))).as_deref(), Some("gemini-4-carbon"));

    option_p(&mut app.rt);
    key(&mut app.rt, Key::Tab);
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Codex), "the third tab");
    let empty = elements(&app.rt).text("model-empty").map(str::to_owned);
    assert_eq!(empty.as_deref(), Some("Codex hasn't reported its models yet. Send a message, then try again."), "nothing listed");
    shift_tab(&mut app.rt);
    shift_tab(&mut app.rt);
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Claude), "⇧Tab walks back");
    assert_eq!(app.rt.state.model_shown().model.as_deref(), Some("fable"), "the earlier tab shows its earlier choice");
    assert!(app.rt.state.chat_chip(false).starts_with("Fable 5.2"), "{}", app.rt.state.chat_chip(false));
    key(&mut app.rt, Key::Escape);

    // Left unsent, the next start screen in the folder takes the draft back and opens on the tab chosen last.
    show(&mut app, HOSTED);
    start_in(&mut app, &cwd);
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Agy));
    assert_eq!(app.rt.state.model_shown().model.as_deref(), Some("gemini-4-carbon"));
    assert_eq!(box_text(&app.rt), "half a thought");
}

#[test]
fn the_first_send_runs_on_the_tab_with_its_choice_and_then_the_session_has_no_tabs() {
    let mut app = Seed::new().replay_any(Replay::new("claude-wire/turn-reply")).start();
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    start_in(&mut app, &cwd);
    app.pump_until("Claude's probed models", |rt| rt.state.chat_info().is_some_and(|i| !i.models.is_empty()));
    let fresh = app.rt.state.active_id().cloned().unwrap_or_else(|| panic!("no session"));
    option_p(&mut app.rt);
    key(&mut app.rt, Key::Text("2".into()));
    option_p(&mut app.rt);
    for _ in 0..4 {
        key(&mut app.rt, Key::Left);
    }
    key(&mut app.rt, Key::Escape);
    let chosen = pick(&app.rt, &start_key(&cwd, Provider::Claude)).unwrap_or_else(|| panic!("no start pick"));
    assert_eq!((chosen.model.as_deref(), chosen.effort.as_deref()), (Some("fable"), Some("low")));

    type_text(&mut app.rt, "hi");
    enter(&mut app.rt);
    // Core refuses a setting or a prompt to a session with no provider, so a host on the tab's choice proves the order.
    app.pump_until("the host on the tab's choice", |rt| rt.state.chat().is_some_and(|c| c.hosted() && c.settings.model.is_some()));
    let applied = app.rt.state.chat().map(|c| c.settings.clone()).unwrap_or_default();
    assert_eq!((applied.model.as_deref(), applied.effort.as_deref()), (Some("fable"), Some("low")));
    assert_eq!(app.rt.state.data().created.get(&fresh).and_then(|c| c.provider), Some(Provider::Claude));
    assert_eq!(pick(&app.rt, &session_key(&fresh)).map(|p| p.model), Some(chosen.model), "the tab's choice is the session's");
    assert_eq!(pick(&app.rt, &start_key(&cwd, Provider::Claude)), None, "spent, as the folder's draft is");

    assert_eq!(app.rt.state.start_tab(), None);
    click(&mut app.rt, "composer");
    option_p(&mut app.rt);
    assert!(app.rt.state.chat.model.is_some());
    assert!(!elements(&app.rt).has("model-tabs"), "a session that took a prompt shows no tabs");
    key(&mut app.rt, Key::Tab);
    assert_eq!(app.rt.state.chat_provider(), Some(Provider::Claude), "and Tab never moves it");
}

/// The Antigravity tab's first send finds no `agy` to run: nothing started, so the start screen comes back with the draft,
/// the Antigravity tab and its choice, and the Claude tab sends the same session on Claude.
#[test]
fn a_first_send_whose_cli_cannot_run_leaves_the_tabs_to_choose_again() {
    let seed = both_cached().replay_any(Replay::new("claude-wire/turn-reply")).replay_agy(Replay::new("agy-wire/acp-session"));
    let mut app = seed.settings(|c| c.sessions.agy.binary_path = "/nonexistent/agy".into()).start();
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    start_in(&mut app, &cwd);
    let fresh = app.rt.state.active_id().cloned().unwrap_or_else(|| panic!("no session"));
    option_p(&mut app.rt);
    key(&mut app.rt, Key::Tab);
    key(&mut app.rt, Key::Text("2".into()));
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Agy));
    type_text(&mut app.rt, "hi");
    enter(&mut app.rt);
    app.pump_until("the start screen again", |rt| rt.state.start_tab().is_some());
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Agy), "on the tab it sent from");
    app.pump_until("the prompt back in the box", |rt| box_text(rt) == "hi");
    assert_eq!(app.rt.state.model_shown().model.as_deref(), Some("gemini-4-carbon"), "with that tab's choice");
    assert_eq!(app.rt.state.data().created.get(&fresh).map(|c| c.sent), Some(false), "left now, it is forgotten");

    click(&mut app.rt, "composer");
    option_p(&mut app.rt);
    shift_tab(&mut app.rt);
    key(&mut app.rt, Key::Escape);
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Claude));
    enter(&mut app.rt);
    app.pump_until("a Claude host", |rt| rt.state.chat().is_some_and(|c| c.hosted() && c.settings.model.is_some()));
    assert_eq!(app.rt.state.data().created.get(&fresh).and_then(|c| c.provider), Some(Provider::Claude), "core took the switch");
    assert_eq!(app.rt.state.start_tab(), None);
}

/// The Codex tab: its `model/list` rows, its model's seven levels with the default one chosen while nothing is picked, a
/// level stored under the tab, and ⌘↵ making Codex, its model and level what new sessions start on.
#[test]
fn the_codex_tab_shows_its_default_level_and_saves_as_the_default() {
    let mut app = three_cached().start();
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    start_in(&mut app, &cwd);
    app.pump_until("every provider's models", |rt| rt.state.data().infos.len() == 3);
    option_p(&mut app.rt);
    key(&mut app.rt, Key::Tab);
    key(&mut app.rt, Key::Tab);
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Codex));
    assert!(elements(&app.rt).has("model-tab-codex"));
    assert_eq!(label(&app.rt, "model-row-0").as_deref(), Some("GPT-6.3-Astra"));
    for level in ASTRA_EFFORTS {
        assert!(elements(&app.rt).has(&format!("level-{level}")), "show every effort Codex lists, including {level}");
    }
    assert_eq!(app.rt.state.chat_chip(false), "GPT-6.3-Astra · medium", "the model's default level, unpicked");
    let tab = start_key(&cwd, Provider::Codex);
    assert_eq!(pick(&app.rt, &tab), None, "shown, never stored");

    key(&mut app.rt, Key::Right);
    assert_eq!(pick(&app.rt, &tab).and_then(|p| p.effort).as_deref(), Some("high"), "→ from the default");
    click(&mut app.rt, "level-ultra");
    key(&mut app.rt, Key::Right);
    assert_eq!(app.rt.state.chat_chip(false), "GPT-6.3-Astra · persistent");
    assert_eq!(model(pick(&app.rt, &tab)).as_deref(), Some("gpt-6.3-astra"), "replay the effort with the model that offers it");
    press(&mut app.rt, Key::Enter, Mods { cmd: true, logo: true, ..Mods::default() });
    settle(&mut app.rt);
    app.pump_until("Codex as the default", |rt| rt.state.config().ui.default_new_provider == Provider::Codex);
    option_p(&mut app.rt);
    assert_eq!(elements(&app.rt).text("default-text"), Some("GPT-6.3-Astra · persistent"));
    assert_eq!(app.rt.state.model_default(), (Provider::Codex, "GPT-6.3-Astra · persistent".to_owned()));

    click(&mut app.rt, "model-row-1");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.chat_chip(false), "GPT-6.2-Sol · ultra", "fit persistent to the destination model");
    option_p(&mut app.rt);
    assert!(!elements(&app.rt).has("level-persistent"));
}

#[test]
fn an_unsent_astra_pick_reopens_on_codex_and_follows_the_first_send_to_its_thread() {
    let play = Replay::new("codex-wire/model-list-0.177.1").then(Replay::new("codex-wire/turn-tools-0.175.0"));
    let [claude, agy, mut codex] = infos();
    codex.models.retain(|m| m.id != "gpt-6.3-astra");
    codex.default_model = Some("gpt-6.2-sol".into());
    let mut app = cached([claude, agy, codex]).with_codex().replay_codex(play).start();
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    start_in(&mut app, &cwd);
    app.pump_until("the refreshed list offers Astra", |rt| {
        rt.state.data().infos.get(&Provider::Codex).is_some_and(|i| i.models.iter().any(|m| m.id == "gpt-6.3-astra"))
    });
    option_p(&mut app.rt);
    shift_tab(&mut app.rt);
    click(&mut app.rt, "level-persistent");
    key(&mut app.rt, Key::Escape);
    type_text(&mut app.rt, "hi");
    show(&mut app, HOSTED);
    start_in(&mut app, &cwd);
    assert_eq!(app.rt.state.start_tab(), Some(Provider::Codex), "restore the last pick across every provider tab");
    assert_eq!(app.rt.state.chat_chip(false), "GPT-6.3-Astra · persistent");
    enter(&mut app.rt);
    app.pump_until("Codex's first turn", |rt| rt.state.chat().is_some_and(|c| c.hosted() && c.settings.model.is_some()));
    let applied = app.rt.state.chat().map(|c| c.settings.clone()).unwrap_or_default();
    assert_eq!((applied.model.as_deref(), applied.effort.as_deref()), (Some("gpt-6.3-astra"), Some("persistent")));
    assert_eq!(pick(&app.rt, &start_key(&cwd, Provider::Codex)), None, "spend the Codex tab's pick on first send");
}
