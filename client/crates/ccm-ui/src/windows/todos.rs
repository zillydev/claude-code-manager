//! A Todos window's registration: what it reopens on, and its controller's place in the shell.
use super::*;
use ccm_domain::backend::ProjectsDoc;
use serde::{Deserialize, Serialize};

use crate::state::todos::When;

/// The scope, tab, filters and place a Todos window opens on, each window its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodosSeed {
    #[serde(with = "scope_code")]
    pub scope: TodoScope,
    pub done: bool,
    pub search: String,
    pub tags: Vec<String>,
    pub when: When,
    pub selected: Option<String>,
    /// The todo has the window to itself where only one pane fits.
    pub drilled: bool,
    pub list_w: Option<u32>,
    /// The todos whose sub-todos show.
    pub unfolded: Vec<String>,
}

/// `all`, or the scope's kind and id: `repo:<id>`.
mod scope_code {
    use super::TodoScope;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(scope: &TodoScope, s: S) -> Result<S::Ok, S::Error> {
        match scope {
            TodoScope::All => s.serialize_str("all"),
            TodoScope::Space(id) => s.collect_str(&format_args!("space:{id}")),
            TodoScope::Repo(id) => s.collect_str(&format_args!("repo:{id}")),
            TodoScope::Workspace(id) => s.collect_str(&format_args!("workspace:{id}")),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<TodoScope, D::Error> {
        let code = String::deserialize(d)?;
        match code.split_once(':') {
            Some(("space", id)) => Ok(TodoScope::Space(id.to_owned())),
            Some(("repo", id)) => Ok(TodoScope::Repo(id.to_owned())),
            Some(("workspace", id)) => Ok(TodoScope::Workspace(id.to_owned())),
            None if code == "all" => Ok(TodoScope::All),
            _ => Err(D::Error::custom("unknown todo scope")),
        }
    }
}

impl WindowSpawn {
    /// What the menu and the window keys open: a Todos window lists `origin`, or everything.
    pub fn launched(kind: WindowKind, origin: Option<TodoScope>) -> Self {
        match kind {
            WindowKind::Todos => Self::todos(origin.unwrap_or_default(), None),
            kind => Self::default_for(kind),
        }
    }

    /// A Todos window straight on `scope`, at `selected`.
    pub fn todos(scope: TodoScope, selected: Option<String>) -> Self {
        Self::Todos(TodosSeed { scope, selected, ..Default::default() })
    }
}

impl Seed for TodosSeed {
    type Controller = TodosState;
    fn build(self, shared: Arc<Shared>, key: WindowKey) -> TodosState {
        TodosState::new(shared, key, self)
    }
    fn decode(state: &Value) -> Option<Self> {
        Self::deserialize(state).ok()
    }
    fn encode(&self) -> Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

impl WindowController for TodosState {
    fn view(&self, _root: &WindowShell, cx: &mut Cx<WindowShell>) -> El {
        crate::views::todos_view(self, cx)
    }
    fn setup(&mut self, wake: Waker) {
        self.wake_with(wake);
    }
    fn refresh(&mut self, _tx: &Tx) -> bool {
        self.follow()
    }
    fn poll(&mut self, _now: f64, tx: &mut Tx) -> bool {
        self.flush(tx)
    }
    fn on_event(&mut self, event: WindowEvent) {
        if let WindowEvent::TodoResult { ask, outcome } = event {
            self.answered(ask, outcome);
        }
    }
    fn close_request(&mut self, _tx: &mut Tx) -> rune::CloseResponse {
        if !self.unsaved() {
            return rune::CloseResponse::Close;
        }
        self.ask_leaving(Leaving::Close);
        rune::CloseResponse::Defer
    }
    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        self.key_pressed(ev, tx)
    }
    fn title(&self) -> Option<String> {
        Some(self.window_title())
    }
    fn relaunch_state(&self) -> Option<Value> {
        Some(self.seed().encode())
    }
    fn lightbox(&mut self) -> Option<(&mut Lightbox, [u32; 2])> {
        self.files.shown()
    }
    fn close_image(&mut self) {
        self.files.close();
    }
    fn has_drafts(&self) -> bool {
        self.unsaved()
    }
    fn resolve_drafts(&mut self, leaving: Leaving) {
        self.ask_leaving(leaving);
    }
    fn take_leaving(&mut self) -> Option<Leaving> {
        self.left.take()
    }
}

/// What a session in `cwd` works on: its workspace's repo or the repo whose main copy that is, else a workspace on no
/// repo, else the space the folder is in.
pub(crate) fn scope_at(projects: &ProjectsDoc, cwd: &str) -> Option<TodoScope> {
    let of = |repo: &ccm_domain::backend::projects::RepoRecord| TodoScope::Repo(repo.id.clone());
    if let ccm_domain::backend::projects::Place::Workspace(w) = projects.place(cwd) {
        return Some(projects.repo_of(w).map_or_else(|| TodoScope::Workspace(w.id.clone()), of));
    }
    let inside = |root: &str| !root.is_empty() && std::path::Path::new(cwd).starts_with(root);
    let space = || projects.spaces.iter().find(|s| inside(&s.root)).map(|s| TodoScope::Space(s.name.clone()));
    projects.repo_at(cwd).map(of).or_else(space)
}
