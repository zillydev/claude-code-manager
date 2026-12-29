//! A new session's model menu before its first send, through `RealBackend`: showing a session of a provider nothing
//! has cached asks its CLI (`initialize`, `agy models` and `model/list` as recorded, OpenCode's running service), whose
//! answer every window hears as `Event::ProviderInfo` and `chat-info.json` keeps, with no host started and no session file
//! written.

use ccm_core::persist::InfoStore;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent};
use ccm_domain::{Event, Provider};

use super::Rig;
use crate::MAIN;
use crate::opencode::place::Place;
use crate::opencode::stage::configure;

fn files_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.filter_map(Result::ok).flat_map(|e| if e.path().is_dir() { files_under(&e.path()) } else { vec![e.path()] }).collect()
}

#[test]
fn a_cold_snapshot_fills_each_providers_models_from_its_cli() {
    let place = Place::new();
    place.lists();
    let mut rig = Rig::with(|_, config| configure(&place, config, true));
    rig.window(MAIN);
    for provider in Provider::ALL {
        let session = rig.new_session(provider);
        rig.chat(&session, ChatCommand::Snapshot);
        let said = rig.until("the provider's info", |e| matches!(e, Event::ProviderInfo { info } if info.provider == provider));
        let Event::ProviderInfo { info } = said else { panic!() };
        assert!(!info.models.is_empty(), "{provider:?} listed its models");
        let phases = rig.chats(&session).into_iter().filter(|e| matches!(e, ChatEvent::Phase { .. })).count();
        assert_eq!(phases, 0, "no host started for {provider:?}");
    }
    let cached = InfoStore::new(rig.dirs().config.join("chat-info.json")).load().unwrap_or_else(|e| panic!("{e}"));
    assert!(cached.values().all(|i| !i.models.is_empty()) && cached.len() == Provider::ALL.len(), "{cached:?}");
    let dirs = rig.dirs();
    let written: Vec<_> = [files_under(&dirs.claude.join("projects")), files_under(&ccm_core::real::agy_store(&dirs.agy_home))].concat();
    assert_eq!(written, Vec::<std::path::PathBuf>::new(), "asking writes no session file");
    assert_eq!(place.runs(), Vec::<Vec<String>>::new(), "and starts no service");
}
