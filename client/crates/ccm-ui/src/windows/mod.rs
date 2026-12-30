//! One registration binds a seed codec, native menu action, boxed body and typed projections.
pub(crate) mod codec;
#[cfg(debug_assertions)]
mod counter;
#[cfg(debug_assertions)]
mod inspector;
mod session;
mod shell;
mod todos;

use crate::{
    Shared,
    state::{Leaving, Lightbox, State, TodosState, WindowEvent},
};
use ccm_domain::backend::todos::TodoScope;
use ccm_domain::{SessionId, SessionKey, WindowKey, window::WindowKind};
pub use codec::SessionSeed;
use rune::{Cx, El, KeyEvent, Tx, Waker};
use serde_json::Value;
pub use shell::WindowShell;
pub(crate) use shell::{Restore, spawn};
use std::sync::Arc;
pub use todos::TodosSeed;
pub(crate) use todos::scope_at;

pub trait WindowController {
    fn view(&self, root: &WindowShell, cx: &mut Cx<WindowShell>) -> El;
    // Bring shared data current before consuming private replies, then flush both in this frame.
    fn refresh(&mut self, _tx: &Tx) -> bool {
        false
    }
    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool;
    fn setup(&mut self, _wake: Waker) {}
    fn mounted(&mut self, _tx: &mut Tx) {}
    fn on_event(&mut self, _event: WindowEvent) {}
    fn on_focus(&mut self, _focused: bool, _tx: &mut Tx) {}
    fn close_request(&mut self, _tx: &mut Tx) -> rune::CloseResponse {
        rune::CloseResponse::Close
    }
    fn on_close(&mut self) {}
    fn on_quit(&mut self) {}
    fn on_key(&mut self, _ev: &KeyEvent, _tx: &mut Tx) -> bool {
        false
    }
    fn title(&self) -> Option<String> {
        None
    }
    fn relaunch_state(&self) -> Option<Value> {
        None
    }
    /// The image shown over the window and its size in pixels, which the shared lightbox zooms and pans.
    fn lightbox(&mut self) -> Option<(&mut Lightbox, [u32; 2])> {
        None
    }
    fn close_image(&mut self) {}
    /// Text a close, a quit or an update restart would lose.
    fn has_drafts(&self) -> bool {
        false
    }
    /// Asks what becomes of the drafts; `take_leaving` hands `leaving` back once none is left.
    fn resolve_drafts(&mut self, _leaving: Leaving) {}
    fn take_leaving(&mut self) -> Option<Leaving> {
        None
    }
    /// The scope a Todos window opened from here offers first.
    fn todo_origin(&self) -> Option<TodoScope> {
        None
    }
}

trait Seed: Default {
    type Controller: WindowController;
    fn build(self, shared: Arc<Shared>, key: WindowKey) -> Self::Controller;
    fn decode(state: &Value) -> Option<Self>;
    fn encode(&self) -> Value;
    fn opened_for(&self) -> Option<SessionId> {
        None
    }
    fn locate(&self, _shared: &Shared) {}
    fn with_hosts(&mut self, _session: Option<SessionKey>, _hosted: Vec<SessionKey>) {}
}

macro_rules! controllers {
    ($($(#[$attr:meta])* $kind:ident($seed:ty, $body:ty, $get:ident, $get_mut:ident)),+ $(,)?) => {
        #[derive(Clone, Debug, PartialEq)]
        pub enum WindowSpawn { $($(#[$attr])* $kind($seed)),+ }
        pub enum WindowBody { $($(#[$attr])* $kind(Box<$body>)),+ }

        impl WindowSpawn {
            pub fn default_for(kind: WindowKind) -> Self {
                match kind { $($(#[$attr])* WindowKind::$kind => Self::$kind(Default::default())),+ }
            }

            pub fn decode(kind: WindowKind, state: &Value) -> Option<Self> {
                match kind { $($(#[$attr])* WindowKind::$kind => <$seed as Seed>::decode(state).map(Self::$kind)),+ }
            }

            pub fn encode(&self) -> Value {
                match self { $($(#[$attr])* Self::$kind(s) => Seed::encode(s)),+ }
            }

            pub fn kind(&self) -> WindowKind {
                match self { $($(#[$attr])* Self::$kind(_) => WindowKind::$kind),+ }
            }

            pub(crate) fn opened_for(&self) -> Option<SessionId> {
                match self { $($(#[$attr])* Self::$kind(s) => s.opened_for()),+ }
            }

            pub(crate) fn with_hosts(&mut self, session: Option<SessionKey>, hosted: Vec<SessionKey>) {
                match self { $($(#[$attr])* Self::$kind(s) => s.with_hosts(session, hosted)),+ }
            }

            pub(crate) fn locate(&self, shared: &Shared) {
                match self { $($(#[$attr])* Self::$kind(s) => s.locate(shared)),+ }
            }

            fn build(self, shared: Arc<Shared>, key: WindowKey) -> WindowBody {
                match self { $($(#[$attr])* Self::$kind(s) => WindowBody::$kind(Box::new(s.build(shared, key)))),+ }
            }
        }

        // Native menu items require a distinct capture-free function pointer for each kind.
        pub(crate) fn menu_handler(kind: WindowKind) -> fn(&mut WindowShell, &mut Tx) {
            match kind { $($(#[$attr])* WindowKind::$kind => |shell, _| { shell.open_kind(WindowKind::$kind); }),+ }
        }

        impl WindowBody {
            pub fn kind(&self) -> WindowKind {
                match self { $($(#[$attr])* Self::$kind(_) => WindowKind::$kind),+ }
            }

            pub(crate) fn controller(&self) -> &dyn WindowController {
                match self { $($(#[$attr])* Self::$kind(s) => s.as_ref()),+ }
            }

            pub(crate) fn controller_mut(&mut self) -> &mut dyn WindowController {
                match self { $($(#[$attr])* Self::$kind(s) => s.as_mut()),+ }
            }
        }

        // A window never changes kind. Rune invokes each callback on the shell that rendered it.
        impl WindowShell {
            $(
                $(#[$attr])*
                #[allow(unreachable_patterns)]
                pub fn $get(&self) -> &$body {
                    match &self.body {
                        WindowBody::$kind(s) => s,
                        _ => unreachable!("callback belongs to its mounted controller"),
                    }
                }

                $(#[$attr])*
                #[allow(unreachable_patterns)]
                pub fn $get_mut(&mut self) -> &mut $body {
                    match &mut self.body {
                        WindowBody::$kind(s) => s,
                        _ => unreachable!("callback belongs to its mounted controller"),
                    }
                }
            )+
        }
    }
}

controllers! {
    Session(SessionSeed, State, session, session_mut),
    Todos(TodosSeed, TodosState, todos, todos_mut),
    #[cfg(debug_assertions)]
    Inspector(inspector::InspectorSeed, inspector::Inspector, inspector, inspector_mut),
    #[cfg(debug_assertions)]
    Counter(counter::Counter, counter::Counter, counter, counter_mut),
}
