//! The model chip of a session nothing has picked a model for: it names the model its CLI said it runs such a session
//! on (`ChatInfo::default_model`, cached per provider), before any host of the session runs.

use std::collections::BTreeMap;

use ccm_core::persist::InfoStore;
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};

use super::HOSTED;
use crate::support::{Seed, TestApp, click, elements};

/// Claude's cached info naming the model an unpicked session runs on, as a host or probe last said it.
pub fn cached_default() -> Seed {
    Seed::new().files(|config, _| {
        let default = ModelChoice {
            id: "default".into(),
            label: "Default (recommended)".into(),
            efforts: Vec::new(),
            description: None,
            resolved: None,
            default_effort: None,
            fast_description: None,
            default_fast: None,
        };
        let info = ChatInfo {
            provider: Provider::Claude,
            version: Some("2.1.337".into()),
            models: vec![default],
            default_model: Some("claude-opus-5-5".into()),
            ..ChatInfo::default()
        };
        let store = InfoStore::new(config.path().join("chat-info.json"));
        store.save(&BTreeMap::from([(Provider::Claude, info)])).unwrap_or_else(|e| panic!("{e}"));
    })
}

/// A new Claude session in `HOSTED`'s folder on its start screen, its cached info in, the caret in its box.
pub fn unpicked(app: &mut TestApp) {
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    app.rt.update(|s, _| s.new_session(&cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    app.pump_until("the cached info", |rt| rt.state.chat_info().is_some());
    click(&mut app.rt, "composer");
}

#[test]
fn a_new_sessions_chip_names_the_model_its_cli_runs_it_on() {
    let mut app = cached_default().start();
    unpicked(&mut app);
    assert_eq!(app.rt.state.chat_chip(false), "Opus 5.5", "not `Default model`, and by its name");
    assert_eq!(app.rt.state.model_shown().model, None, "the panel still ticks the CLI's default row");
}
