//! The transcript in the window: its view's life, deltas, the scroll that follows the bottom, the mode's rows, the chat
//! sides, one selection across replies, the jump buttons, where a pressed link goes and wide tables. Helpers to open a
//! session and read the drawn rows.

mod actions;
mod branches;
mod capture;
mod cards;
mod deltas;
mod diffs;
mod find;
mod find_diffs;
mod find_focus;
mod find_handoff;
mod find_marks;
mod find_reveal;
mod jump;
mod lane;
mod lifecycle;
mod links;
mod modes;
mod rows;
mod scroll;
mod select;
mod shots;
mod tables;
mod widths;

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::ScenarioData;
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_ui::State;
use rune::Runtime;

use crate::session_rows::ns;
use crate::support::{click, data, elements, reveal, runtime_with, settle, sid};

pub const SCROLL: &str = "transcript-scroll";
pub const FRAME: f64 = 1.0 / 60.0;

/// The app on `data` at `size`, dark, with session `id` opened from the list and settled.
pub fn opened(d: ScenarioData, id: &str, size: (f32, f32)) -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_with(Arc::clone(&backend), size, true);
    open(&mut rt, id);
    (backend, rt)
}

/// Presses session `id` in the list and lets its transcript land.
pub fn open(rt: &mut Runtime<State>, id: &str) {
    let key = format!("session:{id}");
    reveal(rt, &key);
    click(rt, &key);
    settle(rt);
}

/// `long-session`'s one session, open at the window's opening size.
pub fn long() -> (Arc<FakeBackend>, Runtime<State>) {
    opened(data("long-session"), &ns(0xa01), ccm_ui::tokens::WINDOW)
}

/// The first `idle` session's id, which `idle_with` fills.
pub fn first_idle() -> &'static str {
    ccm_core::fake::SESSION_IDS[0]
}

/// The drawn rows' keys, top to bottom.
pub fn drawn_rows(rt: &Runtime<State>) -> Vec<(String, [f32; 4])> {
    let mut rows: Vec<(String, [f32; 4])> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.visible[3] > 0.0)
        .filter_map(|e| Some((e.key?, e.rect)))
        .filter(|(k, _)| k.starts_with("turn:"))
        .collect();
    rows.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
    rows.dedup_by(|a, b| a.0 == b.0);
    rows
}

/// The viewport's rect.
pub fn viewport(rt: &Runtime<State>) -> [f32; 4] {
    crate::support::rect(rt, SCROLL)
}

/// Wheels the transcript by `dy` (positive scrolls up, towards older turns) and lets it rest.
pub fn wheel(rt: &mut Runtime<State>, dy: f32) {
    let [x, y, w, h] = viewport(rt);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(cx, cy);
    rt.wheel(cx, cy, dy);
    settle(rt);
}

pub fn at_bottom(rt: &Runtime<State>) -> bool {
    rt.scroll_at_bottom(SCROLL) == Some(true)
}

/// A turn of `kind` with head `uuid`.
pub fn turn(uuid: &str, kind: TurnKind) -> Turn {
    Turn {
        uuid: uuid.into(),
        uuids: vec![uuid.into()],
        sent_as: None,
        merged_uuids: vec![],
        message_ids: vec![],
        fork_uuid: Some(uuid.into()),
        at_ms: Some(1_764_720_000_000),
        kind,
    }
}

pub fn user(uuid: &str, text: &str) -> Turn {
    turn(uuid, TurnKind::User { text: text.into(), images: vec![] })
}

pub fn reply(uuid: &str, text: &str) -> Turn {
    turn(uuid, TurnKind::Assistant { model: Some("claude-opus-4-5".into()), effort: None, blocks: vec![Block::Text { text: text.into() }] })
}

/// `idle` with its first session's file replaced by `turns`.
pub fn idle_with(turns: Vec<Turn>) -> ScenarioData {
    let mut d = data("idle");
    let first = sid(ccm_core::fake::SESSION_IDS[0]);
    if let Some(t) = d.transcripts.get_mut(&first) {
        t.turns = turns;
    }
    d
}

/// The texts drawn under the element keyed `key`.
pub fn texts_under(rt: &Runtime<State>, key: &str) -> Vec<String> {
    elements(rt).texts_under(key).into_iter().map(str::to_owned).collect()
}
