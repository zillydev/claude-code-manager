use super::*;
use crate::{RelaunchFilters, RelaunchSidebar, state};

impl WindowSpawn {
    pub fn showing(session: Option<SessionId>) -> Self {
        Self::Session(SessionSeed {
            session: session.map(|id| SessionKey { machine: ccm_domain::MachineId::Local, id }),
            ..Default::default()
        })
    }
}

impl Seed for SessionSeed {
    type Controller = State;
    fn build(self, shared: Arc<Shared>, key: WindowKey) -> State {
        State::new_restored(shared, key, self.session.map(|s| s.id), self.sidebar, self.filters, self.hosted)
    }
    fn decode(state: &Value) -> Option<Self> {
        Self::decode(state)
    }
    fn encode(&self) -> Value {
        self.encode()
    }
    fn opened_for(&self) -> Option<SessionId> {
        self.session.as_ref().map(|s| s.id.clone())
    }
    fn locate(&self, shared: &Shared) {
        for s in self.session.iter().chain(&self.hosted).filter(|s| s.machine != ccm_domain::MachineId::Local) {
            shared.locate(s);
        }
    }
    fn with_hosts(&mut self, session: Option<SessionKey>, hosted: Vec<SessionKey>) {
        self.session = session;
        self.hosted = hosted;
    }
}

impl Shared {
    fn session_seed(&self, key: &WindowKey) -> Option<SessionSeed> {
        SessionSeed::decode(&self.relaunch_state(key)?)
    }
    pub fn sidebar_of(&self, key: &WindowKey) -> Option<RelaunchSidebar> {
        self.session_seed(key)?.sidebar
    }
    pub fn filters_of(&self, key: &WindowKey) -> Option<RelaunchFilters> {
        self.session_seed(key)?.filters
    }
}

impl WindowController for State {
    fn view(&self, root: &WindowShell, cx: &mut Cx<WindowShell>) -> El {
        crate::views::session_view(root, cx)
    }
    fn setup(&mut self, wake: Waker) {
        state::session_setup(self, wake);
    }
    fn refresh(&mut self, tx: &Tx) -> bool {
        self.prepare_frame(tx)
    }
    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        state::session_poll(self, now, tx)
    }
    fn on_event(&mut self, event: WindowEvent) {
        self.heard(event);
    }
    fn on_focus(&mut self, focused: bool, tx: &mut Tx) {
        self.session_focus(focused, tx);
    }
    fn on_close(&mut self) {
        self.session_close();
    }
    fn on_quit(&mut self) {
        self.session_quit();
    }
    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        state::keys::on_preview(self, ev, tx)
    }
    fn lightbox(&mut self) -> Option<(&mut Lightbox, [u32; 2])> {
        self.lightbox_shown()
    }
    fn close_image(&mut self) {
        State::close_image(self);
    }
    fn todo_origin(&self) -> Option<TodoScope> {
        self.session_scope()
    }
}
