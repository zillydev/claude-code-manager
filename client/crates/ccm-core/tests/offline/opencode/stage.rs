//! A service that plays a recording of ccm's own driver, for a test of the hosts or of the backend: how their `opencode`
//! reaches it, and when the rest of the user's machine does what the recording holds.

use std::path::Path;

use ccm_core::hosts::{Cli, Launch};
use ccm_core::persist::{ConfigStore, InfoStore};
use ccm_core::real::{RealConfig, scrubbed};
use ccm_core::store::{DiscoverCache, Generating, Roots, SessionFile, Store};
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};
use ccm_domain::machines::host::{LiveTurn, ViewItem};
use ccm_domain::{Provider, SessionId, SessionRow};
use claude_code_manager_core::store::opencode::sessions;
use claude_code_manager_core::store::opencode::testkit::{FakeService, Hold, next_state_file, state_file, trace};

use super::place::Place;
use crate::sid;

pub struct Stage {
    pub place: Place,
    service: FakeService,
}

impl Stage {
    /// The service runs, and one that crashed or was stopped runs again once `opencode service start` was.
    pub fn new(recording: &str) -> Stage {
        let place = Place::new();
        let service = FakeService::play(&trace(recording), &place.root).unwrap();
        let [next, file] = [next_state_file(&place.db.home), state_file(&place.db.home)].map(|p| p.display().to_string());
        place.opencode(&format!("mv '{next}' '{file}'"));
        Stage { place, service }
    }

    /// The service does not run until it is started.
    pub fn down(recording: &str) -> Stage {
        let stage = Stage::new(recording);
        std::fs::rename(state_file(&stage.place.db.home), next_state_file(&stage.place.db.home)).unwrap();
        stage
    }

    /// Another OpenCode window sends `text` once this is dropped.
    pub fn terminal(&self, text: &str) -> Hold {
        self.service.hold(text)
    }

    /// The service says nothing from what holds `text` on until this is dropped.
    pub fn hold(&self, text: &str) -> Hold {
        self.service.hold(text)
    }

    /// The connection drops, or the service crashes or is stopped, as the recording has it, once this is dropped.
    pub fn end(&self) -> Hold {
        self.service.hold_end()
    }

    /// How often `opencode` ran, which only starts the service.
    pub fn starts(&self) -> usize {
        let runs = self.place.runs();
        assert!(runs.iter().all(|run| run[0].ends_with(" service start")), "{runs:?}");
        runs.len()
    }

    /// The session that was there when the recording began.
    pub fn stored(&self) -> SessionId {
        sid(&sessions(&self.place.db.home.db)[0].id)
    }

    /// What a window reads of that session, or of the first one made since.
    pub fn transcript(&self, generating: Generating) -> Transcript {
        let home = &self.place.db.home;
        let path = sessions(&home.db)[0].path();
        let store = Store::new(Roots { opencode: Some(home.clone()), ..Roots::default() }, DiscoverCache::in_memory());
        let file = SessionFile { id: self.stored(), provider: Provider::OpenCode, path, project: "app".to_owned() };
        store.open(&file, None, generating).unwrap().transcript
    }

    /// `stored` as discovery lists it.
    pub fn row(&self) -> SessionRow {
        crate::hosts::row(&self.stored(), Provider::OpenCode, &self.place.root.join("work"))
    }

    /// Hosts this service's sessions.
    pub fn launch(&self, auto_approve: bool) -> impl FnOnce(&mut Launch, &Path) + 'static {
        let (spec, home) = (self.place.spec(), self.place.db.home.clone());
        let own = self.place.root.join("home");
        move |launch, _| {
            let env_remove = spec.env_remove.into_iter().chain(scrubbed(std::env::vars().map(|(key, _)| key))).collect();
            launch.opencode = Cli { program: spec.program, args: Vec::new(), env: spec.env, env_remove };
            (launch.home, launch.opencode_home) = (Some(own), Some(home));
            launch.opencode_config.auto_approve = auto_approve;
        }
    }

    /// All that was recorded was asked, and nothing else.
    pub fn done(self) {
        assert_eq!(self.service.verdict(), Ok(()));
    }
}

/// A backend on the `opencode` and the database of `place`.
pub fn configure(place: &Place, config: &mut RealConfig, auto_approve: bool) {
    config.opencode = Some(place.db.home.clone());
    let store = ConfigStore::new(config.config_dir.config_json());
    let mut settings = store.load();
    settings.sessions.opencode.binary_path = place.spec().program.display().to_string();
    settings.sessions.opencode.auto_approve = auto_approve;
    store.save(settings).unwrap();
}

/// An earlier run listed what OpenCode offers, so choosing it asks nothing and starts nothing.
pub fn known(infos: &Path) {
    let models = vec![ModelChoice { id: "stub/m".into(), ..ModelChoice::default() }];
    let info = ChatInfo { provider: Provider::OpenCode, models, ..ChatInfo::default() };
    InfoStore::new(infos).save(&[(Provider::OpenCode, info)].into()).unwrap();
}

/// What a window that heard `live` still shows of it beside `stored`.
pub fn unsettled(live: &LiveTurn, stored: &Transcript) -> Vec<String> {
    live.view(&stored.turns).into_iter().filter(|i| !matches!(i, ViewItem::Turn(_))).map(|i| format!("{i:?}")).collect()
}

/// What a transcript's prompts, replies and calls say.
pub fn said(transcript: &Transcript) -> Vec<String> {
    let mut out = Vec::new();
    for turn in &transcript.turns {
        match &turn.kind {
            TurnKind::User { text, .. } => out.push(format!("> {text}")),
            TurnKind::Assistant { blocks, .. } => out.extend(blocks.iter().filter_map(|block| match block {
                Block::Text { text } => Some(text.trim_end().to_owned()),
                Block::ToolCall { name, result, .. } => Some(format!("{name}: {:?}", result.as_ref().map(|r| &r.text))),
                _ => None,
            })),
            _ => {}
        }
    }
    out
}
