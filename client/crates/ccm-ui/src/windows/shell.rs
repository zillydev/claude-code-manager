use super::*;
use crate::{
    RelaunchWindow,
    state::{Closing, Guard},
};
use rune::{WindowPlacement, WindowSpec};
use std::sync::atomic::AtomicUsize;

pub(crate) struct Restore {
    pub spawn: WindowSpawn,
    pub placement: Option<WindowPlacement>,
    pub space: Option<u64>,
}

impl Restore {
    pub(crate) fn decode(w: RelaunchWindow) -> Option<Self> {
        Some(Self {
            spawn: WindowSpawn::decode(w.kind, &w.state)?,
            placement: w.placement.filter(crate::update::valid_placement),
            space: w.space,
        })
    }
    pub(crate) fn fresh(spawn: WindowSpawn) -> Self {
        Self { spawn, placement: None, space: None }
    }
}

pub struct WindowShell {
    pub(crate) shared: Arc<Shared>,
    pub(crate) key: WindowKey,
    pub(crate) body: WindowBody,
    pub(crate) guard: Option<Guard>,
    pub(crate) scheme: Option<rune::ColorScheme>,
    pub(crate) number: Option<u32>,
    pub(crate) title: Option<String>,
    mounted: bool,
    extras: Vec<Restore>,
}

impl WindowShell {
    pub(crate) fn new(shared: Arc<Shared>, key: WindowKey, spawn: WindowSpawn, extras: Vec<Restore>) -> Self {
        let body = spawn.build(shared.clone(), key.clone());
        Self { shared, key, body, extras, guard: None, scheme: None, number: None, title: None, mounted: false }
    }
    pub fn shutdown(&self) {
        self.shared.backend().shutdown();
    }

    pub fn color_scheme(&self) -> Option<rune::ColorScheme> {
        self.scheme
    }
    pub fn key(&self) -> &WindowKey {
        &self.key
    }
    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }
    pub fn kind(&self) -> WindowKind {
        self.body.kind()
    }
    pub fn open_window_keys(&self) -> Vec<WindowKey> {
        self.shared.open_keys()
    }
    pub fn open_kind(&self, kind: WindowKind) -> WindowKey {
        spawn(&self.shared, WindowSpawn::launched(kind, self.body.controller().todo_origin()))
    }
    /// What the native titlebar says, once the controller names it.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }
    pub fn mounted(&mut self, tx: &mut Tx) {
        if !self.mounted {
            self.mounted = true;
            if self.kind().capabilities().hosts_sessions {
                self.shared.send(ccm_domain::Command::WindowListening { key: self.key.to_string() });
            }
            self.shared.mounted(&self.key);
            self.body.controller_mut().mounted(tx);
            let remaining = Arc::new(AtomicUsize::new(self.extras.len()));
            for extra in std::mem::take(&mut self.extras) {
                open(&self.shared, extra, Some((remaining.clone(), self.key.clone())));
            }
        }
        tx.live_only();
    }
    pub(crate) fn dispatch(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::SpawnWindow { spawn: seed, then } => {
                let key = spawn(&self.shared, *seed);
                if let Some(event) = then {
                    self.shared.deliver(&key, *event);
                }
            }
            WindowEvent::AskQuit(reason, remotes) => {
                self.guard = Some(Guard { closing: Closing::App(remotes), reason, stop_failed: false })
            }
            WindowEvent::ResolveDrafts(leaving) => self.body.controller_mut().resolve_drafts(leaving),
            other => self.body.controller_mut().on_event(other),
        }
    }

    pub fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        tx.focused().is_none() && self.preview(ev, tx)
    }

    pub fn preview(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if self.guard.is_some() {
            if matches!(ev.key, rune::Key::Escape) {
                self.cancel_guard();
                return true;
            }
            return false;
        }
        if let Some(kind) = crate::state::keys::window_shortcut(ev, tx.key_base()) {
            self.open_kind(kind);
            return true;
        }
        self.body.controller_mut().on_key(ev, tx)
    }
}

pub(crate) fn spawn(shared: &Arc<Shared>, spawn: WindowSpawn) -> WindowKey {
    open(shared, Restore::fresh(spawn), None)
}

fn open(shared: &Arc<Shared>, restored: Restore, refocus: Option<(Arc<AtomicUsize>, WindowKey)>) -> WindowKey {
    let (key, app) = crate::another_kind(shared, restored.spawn);
    if let Some((remaining, active)) = refocus {
        shared.restoring(&key, remaining, active);
    }
    let owner = shared.clone();
    let ready = key.clone();
    let space = restored.space;
    let app = app.on_ready(move |handle| owner.finish_window_ready(ready.clone(), handle.clone(), space));
    let mut spec = WindowSpec::from_app(key.to_string(), app);
    if let Some(p) = restored.placement {
        spec = spec.window_placement(p);
    }
    let handle = rune::open_window(spec);
    if space.is_none() {
        shared.set_handle(&key, handle);
    }
    key
}
