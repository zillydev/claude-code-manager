//! The header's right side through Rune's real input: ⇧⌘D steps the appearance mode in its order and the trigger names
//! it; `⑂ Tree` shows only for a session with a fork or copy family and opens the lineage tree, where this session is
//! `● you`, a press on another node opens it here and Escape closes the tree; and the Details popover's figures from
//! the transcript's stats, with `copy resume` saying `copied ✓` for a moment.

use std::sync::Arc;

use ccm_core::{Backend, FakeBackend};
use ccm_domain::backend::meta::MetaCommand;
use ccm_ui::State;
use ccm_ui::tokens::palette;
use rune::Runtime;

use crate::session_rows::ns;
use crate::support::{TALL, click, cmd_shift, elements, escape, rect, runtime_with, settle};
use crate::transcript::{first_idle, long, open};

fn trigger(rt: &Runtime<State>) -> Option<String> {
    elements(rt).text_in("header-mode", "value").map(str::to_owned)
}

#[test]
fn shift_command_d_steps_through_the_modes_and_the_trigger_names_each() {
    let (_backend, mut rt) = long();
    let order = ["Conversation", "Inputs", "Truncated", "Everything", "Default"];
    for name in order {
        cmd_shift(&mut rt, 'd');
        settle(&mut rt);
        assert_eq!(rt.state.mode().name, name);
        assert_eq!(trigger(&rt).as_deref(), Some(name));
        let edge = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("header-mode")).and_then(|e| e.border_color);
        let p = palette(true);
        assert_eq!(edge, Some(if name == "Default" { p.border } else { p.accent }), "{name}");
    }
}

#[test]
fn the_tree_shows_for_a_family_and_opens_on_this_session() {
    let (_backend, mut rt) = long();
    assert!(elements(&rt).has("header-tree"), "long-session has forks and a copy");
    let focus = ccm_domain::SessionId::new(ns(0xa01)).unwrap_or_else(|e| panic!("{e}"));
    assert!(rt.state.data().lineage.get(&focus).is_none(), "the backend has not answered yet");
    let listed: Vec<String> = rt.state.lineage_nodes(&focus).iter().map(|n| n.node.session.to_string()).collect();
    assert!(listed.contains(&ns(0xa02)), "until it does, the tree is the list's reading: {listed:?}");
    click(&mut rt, "header-tree");
    settle(&mut rt);
    let tree = elements(&rt);
    assert!(tree.has("lineage-scrim") && tree.has("lineage"));
    let here = format!("node:{}", ns(0xa01));
    assert_eq!(tree.text_in(&here, "you"), Some("● you"), "this session is marked");
    for child in [0xa02, 0xa03, 0xa04] {
        assert!(tree.has(&format!("node:{}", ns(child))), "{child:x} is in the family");
    }
    assert_eq!(tree.text_in(&format!("lineage:{}", ns(0xa01)), "edge"), Some("◀ origin"));
    let copy = tree.text_in(&format!("lineage:{}", ns(0xa03)), "edge").unwrap_or_default().to_owned();
    assert!(copy.starts_with("⧉ copied"), "{copy}");
    escape(&mut rt);
    assert!(!elements(&rt).has("lineage"), "Escape closes it");
    click(&mut rt, "header-tree");
    settle(&mut rt);
    click(&mut rt, &format!("node:{}", ns(0xa02)));
    settle(&mut rt);
    assert_eq!(rt.state.active_id().map(ToString::to_string), Some(ns(0xa02)), "a node's press opens its session here");
    assert!(!elements(&rt).has("lineage"), "and closes the tree");
    assert!(elements(&rt).has("header-tree"), "a fork has a family too");
}

#[test]
fn a_session_with_no_family_has_no_tree_button() {
    let mut rt = runtime_with(Arc::new(FakeBackend::scenario("idle").unwrap_or_else(|| panic!("idle"))), TALL, true);
    open(&mut rt, first_idle());
    assert!(!elements(&rt).has("header-tree"));
}

#[test]
fn details_shows_the_transcripts_figures_and_the_note_in_its_band() {
    let (backend, mut rt) = long();
    let id = ccm_domain::SessionId::new(ns(0xa01)).unwrap_or_else(|e| panic!("{e}"));
    backend.send(ccm_core::Command::Meta(MetaCommand::SetNote { session: id.clone(), note: Some("Keep the macro fork.".into()) }));
    settle(&mut rt);
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    click(&mut rt, "header-details");
    let ([px, _, pw, _], [hx, hy, hw, hh]) = (rect(&rt, "details"), rect(&rt, "session-header"));
    assert!(
        (hx + hw - ccm_ui::tokens::size::DETAILS_RIGHT - (px + pw)).abs() < 0.5,
        "right-3 in from the header edge: {px} {pw} {hx} {hw}"
    );
    let [lx, ..] = rect(&rt, "mark-lane");
    assert!(px + pw > lx, "over the mark lane, as Tauri's covers it");
    assert!(rect(&rt, "details")[1] >= hy + hh, "under the header");
    let stats = rt.state.transcript().map(|t| t.stats.clone()).unwrap_or_default();
    let tree = elements(&rt);
    let model = tree.text("model-0").unwrap_or_default().to_owned();
    let first = stats.models.first().map(|m| ccm_domain::details::short_model(&m.model)).unwrap_or_default();
    assert!(model.starts_with(&format!("{first} ×")), "{model}");
    let life = ccm_domain::details::lifetime(&stats, ccm_domain::Provider::Claude);
    assert_eq!(tree.text("details-lifetime"), Some(life.processed.as_str()));
    assert!(tree.has("details-duration"));
    if stats.context_tokens == 0 {
        assert!(!tree.has("details-context"), "no context read yet: no line");
    }
    assert_eq!(tree.text("details-note"), Some("Note: Keep the macro fork."));
    click(&mut rt, "details-copy-resume");
    assert_eq!(elements(&rt).texts_under("details-copy-resume").first().copied(), Some("copied ✓"));
    assert_eq!(board.text().map(|t| t.to_string()), Some(ccm_ui::state::resume_command(ccm_domain::Provider::Claude, &id)));
    rt.frame(1.3);
    settle(&mut rt);
    assert_eq!(elements(&rt).texts_under("details-copy-resume").first().copied(), Some("copy resume"), "the note goes after a moment");
}

/// The colour of the text in the live element keyed `key`.
fn ink(rt: &Runtime<State>, key: &str) -> Option<rune::Color> {
    let all = rt.elements();
    let Some(button) = all.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)) else { panic!("no {key}") };
    all.iter().find(|e| e.path.starts_with(&format!("{}/", button.path)) && e.text.is_some()).and_then(|e| e.text_color)
}

#[test]
fn the_banners_chips_light_up_under_the_pointer_and_open_their_session() {
    let (_backend, mut rt) = long();
    let p = palette(true);
    assert_eq!(ink(&rt, "continued-0"), Some(p.muted), "a copy of this session, dim at rest");
    let [x, y, w, h] = crate::support::rect(&rt, "continued-0");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(&mut rt);
    assert_eq!(ink(&rt, "continued-0"), Some(p.accent), "in the accent under the pointer");
    click(&mut rt, "continued-0");
    settle(&mut rt);
    assert_eq!(rt.state.active_id().map(|s| s.to_string()), Some(ns(0xa03)), "the copy opens");
    assert!(elements(&rt).has("copied-from"), "and its banner names where it came from");
    click(&mut rt, "copied-from");
    settle(&mut rt);
    assert_eq!(rt.state.active_id().map(|s| s.to_string()), Some(ns(0xa01)), "back to the session it was copied from");
}

#[test]
fn a_forks_branch_label_opens_the_parent_at_the_branch_point() {
    let (_backend, mut rt) = long();
    click(&mut rt, "header-tree");
    settle(&mut rt);
    let focus = ccm_domain::SessionId::new(ns(0xa01)).unwrap_or_else(|e| panic!("{e}"));
    let fork = rt.state.lineage_nodes(&focus).into_iter().find(|n| n.node.session.to_string() == ns(0xa02));
    let Some(message) = fork.and_then(|n| n.snippet.and(n.node.branch_message)) else { panic!("0xa02's branch point and its preview") };
    click(&mut rt, &format!("lineage:{}/branch", ns(0xa02)));
    settle(&mut rt);
    assert!(!elements(&rt).has("lineage"), "the tree closes");
    assert_eq!(rt.state.scroll_target().map(|(s, m)| (s.to_string(), m.to_owned())), Some((ns(0xa01), message)));
}
