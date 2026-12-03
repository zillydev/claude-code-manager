//! Focus, Escape and the multi-window router: which one thing a key does in a window (`escape`), and which window a
//! link opens in, which window number the status file names and whether a window or the app may close (`router`).

pub mod escape;
pub mod router;

pub use escape::{
    EscAction, EscLayer, EscSnapshot, KeyFocus, Overlay, OverlayKind, StopChord, TurnActivity, escape_layer, resolve_escape, stop_chord,
};
pub use router::{GuardScope, REPEAT_WINDOW_MS, Router, RouterEffect, RouterInput};
