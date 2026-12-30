use super::{Registry, Shared, Slot, WindowEvent, WindowKey, WindowSpawn, lock};

use ccm_domain::SessionId;
use ccm_domain::window::{DeepLinkTarget, WindowKind};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

impl Registry {
    fn best(&self, eligible: impl Fn(&Slot) -> bool, guard: bool) -> Option<WindowKey> {
        self.windows
            .iter()
            .filter(|(_, s)| eligible(s))
            .max_by_key(|(k, s)| {
                let rank = if guard { s.kind.guard_rank(s.focus_seq) } else { (0, s.focus_seq) };
                (rank, std::cmp::Reverse(k.nonce()))
            })
            .map(|(k, _)| k.clone())
    }

    fn quit_target(&self) -> Option<WindowKey> {
        self.quit_owner.clone().or_else(|| self.best(|s| s.waker.is_some(), true))
    }

    fn claim_quit_guard(&mut self) -> Option<WindowKey> {
        let owner = self.quit_target()?;
        self.quit_owner = Some(owner.clone());
        Some(owner)
    }

    pub(super) fn release_quit_guard(&mut self, key: &WindowKey) {
        if self.quit_owner.as_ref() == Some(key) {
            self.quit_owner = None;
            // A repeated request can still be queued when the user answers the visible prompt.
            if let Some(slot) = self.windows.get_mut(key) {
                slot.inbox.retain(|event| !matches!(event, WindowEvent::AskQuit(..)));
            }
        }
    }

    pub(super) fn host(&self) -> Option<WindowKey> {
        self.best(|s| s.kind.capabilities().hosts_sessions, false)
    }

    pub(super) fn mounted_host(&self) -> Option<WindowKey> {
        self.best(|s| s.mounted && s.kind.capabilities().hosts_sessions, false)
    }

    fn oldest(&self) -> Option<WindowKey> {
        self.windows.iter().filter(|(_, s)| s.mounted).map(|(k, _)| k).min_by_key(|k| k.nonce()).cloned()
    }

    pub(super) fn external(&self, named: Option<WindowKey>, event: WindowEvent) -> Option<(WindowKey, WindowEvent)> {
        let eligible =
            |s: &Slot| s.kind.capabilities().hosts_sessions && s.kind.capabilities().deep_link_target == Some(DeepLinkTarget::Session);
        let host = named
            .filter(|k| self.windows.get(k).is_some_and(eligible))
            .or_else(|| self.best(|s| s.mounted && eligible(s), false))
            .or_else(|| self.best(eligible, false));
        if !matches!(event, WindowEvent::OpenSession { new_window: true, .. })
            && let Some(key) = host
        {
            return Some((key, event));
        }
        let to = self.oldest().or_else(|| self.windows.keys().min_by_key(|k| k.nonce()).cloned())?;
        let (session, then) = match event {
            WindowEvent::OpenSession { session, .. } => (Some(session), None),
            other => (None, Some(Box::new(other))),
        };
        Some((to, WindowEvent::SpawnWindow { spawn: Box::new(WindowSpawn::showing(session)), then }))
    }
}

impl Shared {
    pub fn kind(&self, key: &WindowKey) -> Option<WindowKind> {
        Some(lock(&self.registry).windows.get(key)?.kind)
    }

    pub fn session_window_keys(&self) -> Vec<WindowKey> {
        let registry = lock(&self.registry);
        let mut keys: Vec<_> =
            registry.windows.iter().filter(|(_, s)| s.kind.capabilities().hosts_sessions).map(|(k, _)| k.clone()).collect();
        keys.sort_by_key(WindowKey::nonce);
        keys
    }

    pub fn is_oldest(&self, key: &WindowKey) -> bool {
        lock(&self.registry).oldest().as_ref() == Some(key)
    }

    pub(in crate::state) fn set_drafts(&self, key: &WindowKey, drafts: bool) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.drafts = drafts;
        }
    }

    /// The window to ask about its drafts: `first` when it holds any, else the oldest that does.
    pub(in crate::state) fn draft_window(&self, first: &WindowKey) -> Option<WindowKey> {
        let registry = lock(&self.registry);
        let holding = registry.windows.iter().filter(|(_, s)| s.drafts).map(|(k, _)| k);
        holding.min_by_key(|k| (*k != first, k.nonce())).cloned()
    }

    pub fn best_quit_guard_window(&self) -> Option<WindowKey> {
        lock(&self.registry).quit_target()
    }

    pub(in crate::state) fn claim_quit_guard(&self) -> Option<WindowKey> {
        lock(&self.registry).claim_quit_guard()
    }

    pub(in crate::state) fn release_quit_guard(&self, key: &WindowKey) {
        lock(&self.registry).release_quit_guard(key);
    }

    pub(crate) fn mounted(&self, key: &WindowKey) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.mounted = true;
        }
        self.advance_first_sends();
    }

    pub(crate) fn restoring(&self, key: &WindowKey, remaining: Arc<AtomicUsize>, active: WindowKey) {
        self.begin_restoring_focus(key);
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.placement = Some((remaining, active));
        }
    }

    pub(super) fn placed(&self, placement: Option<(Arc<AtomicUsize>, WindowKey)>) {
        if let Some((remaining, active)) = placement
            && remaining.fetch_sub(1, Ordering::AcqRel) == 1
        {
            self.finish_relaunch_placement(&active);
        }
    }

    pub fn route_notification(&self, session: SessionId) {
        self.reassign(WindowEvent::OpenSession { session, new_window: false });
    }

    pub(super) fn reassign(&self, event: WindowEvent) {
        let wake = {
            let mut r = lock(&self.registry);
            let Some((key, event)) = (match event {
                WindowEvent::OpenSession { .. } | WindowEvent::LinkRefused { .. } => r.external(None, event),
                WindowEvent::SpawnWindow { .. } => r.oldest().map(|key| (key, event)),
                WindowEvent::AskQuit(..) => r.claim_quit_guard().map(|key| (key, event)),
                _ => None,
            }) else {
                return;
            };
            let Some(slot) = r.windows.get_mut(&key) else { return };
            slot.inbox.push(event);
            slot.waker.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn activate(&self, key: &WindowKey) {
        let handle = {
            let mut r = lock(&self.registry);
            r.focus_asked = Some(key.clone());
            r.windows.get(key).and_then(|s| s.handle.clone())
        };
        if let Some(handle) = handle {
            handle.open();
        }
    }

    pub(crate) fn config(&self) -> Arc<ccm_domain::backend::Config> {
        lock(&self.catalog).settings.clone().unwrap_or_default()
    }
    pub(crate) fn guard_data(&self) -> super::Data {
        lock(&self.catalog).clone()
    }
}
