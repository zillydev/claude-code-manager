//! Archive and prompt admission share the host lock, including in the embedded backend. What is reserved here ends with
//! this process; the registry's `ArchiveLease`, which `admit_session` checks, holds across a daemon's replacement.
use super::{Hosts, State};
use ccm_domain::backend::chat::HostPhase;
use claude_code_manager_core::registry::RegistryStore;
use std::path::Path;
use uuid::Uuid;

pub struct WorkspaceReservation {
    hosts: Hosts,
    workspace: Uuid,
}

impl Drop for WorkspaceReservation {
    fn drop(&mut self) {
        self.hosts.inner.lock().reserved.remove(&self.workspace);
    }
}

impl Hosts {
    pub(crate) fn use_registry(&self, store: RegistryStore) {
        self.inner.lock().workspaces = Some(store);
    }

    pub fn admit_session(&self, cwd: &Path) -> Result<(), String> {
        self.inner.lock().admit(cwd)
    }

    /// Fence archive between the scheduler's admission check and its durable claim.
    pub fn claim_workspace(&self, workspace: Uuid) -> Option<WorkspaceReservation> {
        let mut state = self.inner.lock();
        // What cannot be read here fails the claim itself, which says why.
        if state.workspaces.as_ref().is_some_and(|store| store.archiving(workspace).is_ok_and(|held| held)) {
            return None;
        }
        state.reserved.insert(workspace).then(|| WorkspaceReservation { hosts: self.clone(), workspace })
    }

    pub fn reserve_workspace<'a>(
        &self,
        workspace: &str,
        exclude: Option<&str>,
        working: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<WorkspaceReservation, String> {
        let id = Uuid::parse_str(workspace).map_err(|_| format!("invalid workspace id {workspace}"))?;
        let mut state = self.inner.lock();
        let store = state.workspaces.as_ref().ok_or("no workspace registry")?;
        let registry = store.load().map_err(|e| format!("{e:#}"))?;
        if !registry.workspaces.contains_key(&id) {
            return Err(format!("unknown workspace {id}"));
        }
        store.automations().check_idle(id).map_err(|e| format!("{e:#}"))?;
        let index = registry.session_index();
        let check = |session: &str, cwd: &Path| {
            if Some(session) != exclude && index.session_owner(cwd) == Some(id) {
                return Err(format!(
                    "session {session} is still working in {id}. Wait for it with ccm session wait or end it with ccm session close"
                ));
            }
            Ok(())
        };
        for (session, cwd) in working {
            check(session, Path::new(cwd))?;
        }
        for row in state.activity.iter().filter(|a| a.state.is_busy() || a.phase == HostPhase::Starting) {
            let session = state.sessions.get(&row.session).ok_or("a live session has no working folder")?;
            check(row.session.as_str(), &session.cwd)?;
        }
        if !state.reserved.insert(id) {
            return Err(reserved(id));
        }
        Ok(WorkspaceReservation { hosts: self.clone(), workspace: id })
    }
}

fn reserved(id: Uuid) -> String {
    format!("workspace {id} is reserved for archive")
}

impl State {
    pub(super) fn admit(&self, cwd: &Path) -> Result<(), String> {
        if let Some(store) = &self.workspaces {
            let (_, owner) = store.admit_session(cwd).map_err(|e| format!("{e:#}"))?;
            if let Some(id) = owner.filter(|id| self.reserved.contains(id)) {
                return Err(reserved(id));
            }
        }
        Ok(())
    }
}
