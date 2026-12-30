//! The header's right side through Rune's real input on the captured fork family: ⇧⌘D steps the appearance mode in its
//! order and the trigger names it; `⑂ Tree` shows only for a session with a fork or copy family and opens the lineage
//! tree, where this session is `● you`, a press on another node opens it here, a fork's branch label opens the parent
//! at the branch point and Escape closes the tree; and the Details popover's figures from the transcript's stats, with `copy`
//! saying `copied ✓` for a moment.

use ccm_ui::WindowShell;
use ccm_ui::tokens::palette;
use rune::Runtime;

use crate::support::{Seed, TALL, TestApp, click, cmd_shift, elements, escape, rect, settle};
use crate::transcript::opened;

const ROOT: &str = "lineage-family/root";

fn trigger(rt: &Runtime<WindowShell>) -> Option<String> {
    elements(rt).text_in("header-mode", "value").map(str::to_owned)
}

fn root() -> TestApp {
    opened(Seed::new(), ROOT)
}

#[test]
fn shift_command_d_steps_through_the_modes_and_the_trigger_names_each() {
    let mut app = root();
    let order = ["Conversation", "Inputs", "Truncated", "Everything", "Default"];
    for name in order {
        cmd_shift(&mut app.rt, 'd');
        settle(&mut app.rt);
        assert_eq!(app.rt.state.session().mode().name, name);
        assert_eq!(trigger(&app.rt).as_deref(), Some(name));
        let edge = app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some("header-mode")).and_then(|e| e.border_color);
        let p = palette(true);
        assert_eq!(edge, Some(if name == "Default" { p.border } else { p.accent }), "{name}");
    }
}

#[test]
fn the_tree_shows_for_a_family_and_opens_on_this_session() {
    let mut app = root();
    assert!(elements(&app.rt).has("header-tree"), "the root has two forks");
    let focus = app.sid(ROOT);
    let listed: Vec<String> = app.rt.state.session().lineage_nodes(&focus).iter().map(|n| n.node.session.to_string()).collect();
    assert!(listed.contains(&app.id("lineage-family/fork-a").to_owned()), "the list's reading names the forks: {listed:?}");
    click(&mut app.rt, "header-tree");
    app.pump_until("the tree", |rt| elements(rt).has("lineage"));
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    assert!(tree.has("lineage-scrim"));
    let here = format!("node:{}", app.id(ROOT));
    assert_eq!(tree.text_in(&here, "you"), Some("● you"), "this session is marked");
    for fork in ["fork-a", "fork-b", "fork-a-a"] {
        assert!(tree.has(&format!("node:{}", app.id(&format!("lineage-family/{fork}")))), "{fork} is in the family");
    }
    assert_eq!(tree.text_in(&format!("lineage:{}", app.id(ROOT)), "edge"), Some("◀ origin"));
    escape(&mut app.rt);
    assert!(!elements(&app.rt).has("lineage"), "Escape closes it");
    click(&mut app.rt, "header-tree");
    settle(&mut app.rt);
    let fork_a = app.id("lineage-family/fork-a").to_owned();
    click(&mut app.rt, &format!("node:{fork_a}"));
    app.pump_until("fork-a open", |rt| rt.state.session().active_id().is_some_and(|s| s.as_str() == fork_a));
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("lineage"), "the press closes the tree");
    assert!(elements(&app.rt).has("header-tree"), "a fork has a family too");
}

#[test]
fn a_session_with_no_family_has_no_tree_button() {
    let app = opened(Seed::new().size(TALL), "inbox/login");
    assert!(!elements(&app.rt).has("header-tree"));
}

#[test]
fn a_forks_branch_label_opens_the_parent_at_the_branch_point() {
    let mut app = root();
    click(&mut app.rt, "header-tree");
    let (focus, fork_a) = (app.sid(ROOT), app.id("lineage-family/fork-a").to_owned());
    let branch = |rt: &Runtime<WindowShell>| {
        let node = rt.state.session().lineage_nodes(&focus).into_iter().find(|n| n.node.session.as_str() == fork_a);
        node.and_then(|n| n.snippet.and(n.node.branch_message))
    };
    app.pump_until("fork-a's branch point and its preview", |rt| branch(rt).is_some());
    let message = branch(&app.rt).unwrap_or_default();
    settle(&mut app.rt);
    click(&mut app.rt, &format!("lineage:{fork_a}/branch"));
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("lineage"), "the tree closes");
    let target = app.rt.state.session().scroll_target().map(|(s, m)| (s.to_string(), m.to_owned()));
    assert_eq!(target, Some((app.id(ROOT).to_owned(), message)));
}

#[test]
fn details_shows_the_transcripts_figures_and_the_note_in_its_band() {
    let mut app = opened(
        Seed::new().meta(|m, ids| {
            m.sessions.entry(ids[ROOT].clone()).or_default().note = Some("Keep the lantern fork.".into());
        }),
        ROOT,
    );
    let id = app.sid(ROOT);
    let board = rune::clipboard::memory();
    app.rt.use_clipboard(&board);
    click(&mut app.rt, "header-details");
    let ([px, _, pw, _], [hx, hy, hw, hh]) = (rect(&app.rt, "details"), rect(&app.rt, "session-header"));
    assert!(
        (hx + hw - ccm_ui::tokens::size::DETAILS_RIGHT - (px + pw)).abs() < 0.5,
        "right-3 in from the header edge: {px} {pw} {hx} {hw}"
    );
    let [lx, ..] = rect(&app.rt, "mark-lane");
    assert!(px + pw > lx, "over the mark lane");
    assert!(rect(&app.rt, "details")[1] >= hy + hh, "under the header");
    let stats = app.rt.state.session().transcript().map(|t| t.stats.clone()).unwrap_or_default();
    let tree = elements(&app.rt);
    let model = tree.text("model-0").unwrap_or_default().to_owned();
    let listed = app.rt.state.session().shown_models();
    let first = stats.models.first().map(|m| ccm_ui::chat::model::model_title(listed, &m.model)).unwrap_or_default();
    assert!(!first.is_empty() && model.starts_with(&format!("{first} ×")), "{model}");
    let life = ccm_domain::details::lifetime(&stats, ccm_domain::Provider::Claude);
    assert_eq!(tree.text("details-lifetime"), Some(life.processed.as_str()));
    assert!(tree.has("details-duration"));
    assert_eq!(tree.text("details-note"), Some("Note: Keep the lantern fork."));
    click(&mut app.rt, "details-copy-id");
    assert_eq!(elements(&app.rt).texts_under("details-copy-id").first().copied(), Some("copied ✓"));
    assert_eq!(board.text().map(|t| t.to_string()), Some(id.to_string()));
    app.rt.frame(1.3);
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).texts_under("details-copy-id").first().copied(), Some("copy"), "the note goes after a moment");
}
