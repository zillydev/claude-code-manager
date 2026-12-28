//! The shim's single local host. The attachment is its home for the lifetime of the CLI.

use super::{EventSink, HostStores, Hosts, Launch, Minted, Session, SessionId, launch::Wants};
use crate::driver::DriverFactory;
use crate::persist::{PendingStore, ReturnedStore};
use crate::session_lock::SessionLock;
use crate::shim::ShimLaunch;
use ccm_domain::backend::chat::{Applied, ChatCommand, HostPhase};
use ccm_domain::backend::shim::{SHIM_PROTOCOL, ShimHello};
use ccm_domain::machines::focus::RouterInput;
use ccm_domain::machines::host::Claim;
use ccm_domain::machines::queue::QueueInput;
use ccm_domain::session::{PARENT_ENV, Provider};
use ccm_domain::window::WindowKey;
use std::sync::Arc;

const HOME: &str = "shim#1";

impl Hosts {
    pub(crate) fn single(launch: ShimLaunch, held: SessionLock, events: EventSink) -> Result<Self, String> {
        let factory: Arc<dyn DriverFactory> = match launch.provider {
            Provider::Claude => Arc::new(crate::claude::ClaudeDriverFactory),
            Provider::Agy => Arc::new(crate::agy::AgyDriverFactory),
            Provider::Codex => Arc::new(crate::codex::CodexDriverFactory),
        };
        let mut stores = HostStores::returning(Arc::new(ReturnedStore::new(launch.returned)));
        if let Some(path) = launch.pending {
            stores.pending = Arc::new(PendingStore::new(path));
        }
        let hosts = Hosts::new(factory, Launch { locks: Some(launch.locks), ..Launch::default() }, events, stores);
        let spec = launch.spec;
        let id = spec.session.clone();
        let mut session = Session::new(launch.provider, spec.cwd.clone());
        session.wants = Wants {
            model: spec.model.clone(),
            effort: spec.effort.clone(),
            mode: spec.mode.clone(),
            ultracode: spec.ultracode,
            fast: spec.fast,
        };
        session.settings = session.wants.applied(launch.provider);
        session.env = spec.env.iter().filter(|(key, _)| key == PARENT_ENV).cloned().collect();
        if let Some(ctx) = launch.automation {
            session.env.extend(ctx.env());
        }
        let window = WindowKey::parse(HOME).ok_or("invalid shim window")?;
        hosts.step(|step| {
            let Claim::Spawn { host, .. } = step.st.registry.claim(&id) else { return Err("duplicate shim launch".to_string()) };
            step.window_opened(HOME, None);
            step.router(RouterInput::HostStarted { session: id.clone(), window });
            step.st.generations.insert(host, id.clone());
            let cwd = spec.cwd.display().to_string();
            step.st.catalog.insert(id.clone(), (launch.provider, Some(cwd.clone())));
            if launch.minted {
                step.st.minted.insert(id.clone(), Minted { cwd, hosted: true });
            }
            step.st.sessions.insert(id, session);
            step.start_local(host, launch.provider, spec, Some(held))
        })?;
        Ok(hosts)
    }

    pub(crate) fn shim_command(&self, launch: &SessionId, command: ChatCommand, owner: Option<u64>) -> Applied {
        self.step(|step| {
            let id = step.current(launch);
            if step.st.registry.slot(&id).is_some() {
                step.chat(&id, HOME, command, owner);
            }
            step.st.sessions.get(&id).map(|s| s.wants.applied(s.provider)).unwrap_or_default()
        })
    }

    pub(crate) fn reap_idle(&self, launch: &SessionId) {
        self.step(|step| {
            let id = step.current(launch);
            if step.st.sessions.get(&id).is_some_and(|s| !s.state().is_busy() && s.queue.prompts().is_empty()) {
                step.close(&id, QueueInput::Close);
            }
        });
    }

    /// Queue Hello under the same lock that publishes event batches so a delta belongs to exactly one side of it.
    pub(crate) fn shim_hello(&self, launch: &SessionId, started_ms: i64, send: impl FnOnce(ShimHello)) {
        let st = self.inner.lock();
        let id = st.forwards.get(launch).unwrap_or(launch);
        let Some(s) = st.sessions.get(id) else { return };
        let phase = st.registry.phase(id);
        if phase == HostPhase::None {
            return;
        }
        send(ShimHello {
            protocol: SHIM_PROTOCOL,
            capabilities: vec![],
            launch_id: launch.clone(),
            canonical_id: id.clone(),
            provider: s.provider,
            cwd: s.cwd.display().to_string(),
            pid: std::process::id(),
            pgid: s.driver.as_ref().and_then(|d| d.pgid()),
            phase,
            state: s.state(),
            waiting_since_ms: s.waiting_since_ms,
            started_ms,
            last_wire_ms: started_ms,
            parent: s.env.iter().find(|(k, _)| k == PARENT_ENV).map(|(_, value)| value.clone()),
            automation: ccm_domain::backend::run::Attempt::from_vars(|key| s.env.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()))
                .ok()
                .flatten(),
            minted: st.minted.contains_key(id),
            waiting: s.withdrawable.1,
            turn_active: Some(s.queue.turn_active()),
            answering: s.lock.in_flight().map(str::to_owned),
            wants: s.wants.applied(s.provider),
            snapshot: s.snapshot(phase, None),
            buffered: Vec::new(),
            overflowed: false,
        });
    }
}
