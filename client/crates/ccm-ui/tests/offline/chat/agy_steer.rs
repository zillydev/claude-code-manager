//! An Agy steer in the dock, over agy 1.5.22's recorded steer (`acp-session`'s counting turn, cut to its handshake and
//! that turn): sent mid-reply with Enter, it waits in the tray as `Steering…` with no Send now, Edit or Withdraw,
//! since agy gives none back, while the reply it steered streams on. This replay writes no steps, so no user step ever holds the
//! steer: it is never taken in, and comes back to the box when the turn ends. Taking one in where its user step lands
//! is ccm-core's (`hosts::agy_steer`, `agy::driver`).

use ccm_domain::Provider;
use ccm_ui::WindowShell;
use rune::{Key, Mods, Runtime};

use crate::support::{Replay, TALL, click, elements, inbox, new_session, press, type_text};

const FIRST: &str = "Count to sixty.";
const STEER: &str = "Stop counting and reply with exactly: steered";

/// `acp-session`'s process `a` cut to its handshake (lines 1–6) and its steered turn (38, then 41–49: the steer, the
/// handoff reply, the rest of the steered reply and the steer's own).
fn steer_trace(dir: &std::path::Path) -> String {
    let recorded = std::fs::read_to_string(format!("{}/agy-wire/acp-session.jsonl", crate::test_app::fixtures::FIXTURES))
        .unwrap_or_else(|e| panic!("{e}"));
    let lines: Vec<&str> = recorded.lines().collect();
    let kept: Vec<&str> = (1..=6).chain([38]).chain(41..=49).map(|n| lines[n - 1]).collect();
    let path = dir.join("acp-steer.jsonl");
    std::fs::write(&path, kept.join("\n") + "\n").unwrap_or_else(|e| panic!("{e}"));
    path.display().to_string()
}

fn busy(rt: &Runtime<WindowShell>) -> bool {
    rt.state.session().chat().is_some_and(|c| c.busy())
}

#[test]
fn an_agy_steer_waits_in_the_tray_as_agys_and_comes_back_if_agy_never_takes_it_in() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let play = Replay::new(&steer_trace(dir.path())).hold("handed-over", "- Color:");
    let seed = inbox().size(TALL).settings(|c| c.ui.default_new_provider = Provider::Agy);
    let mut app = seed.replay_agy(play).start();
    new_session(&mut app.rt);
    let listed =
        |rt: &Runtime<WindowShell>| rt.state.session().active_id().is_some_and(|id| rt.state.session().rows().iter().any(|r| &r.id == id));
    app.pump_until("the new session's pane", |rt| rt.state.session().active_id().is_some() && !listed(rt));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, FIRST);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the reply streaming", |rt| busy(rt) && rt.state.session().chat().is_some_and(|c| !c.live.blocks().is_empty()));
    assert!(app.rt.state.session().chat_steers(), "agy 1.5 steers");
    type_text(&mut app.rt, STEER);
    let tree = elements(&app.rt);
    let labels: Vec<Option<&str>> = ["chat-interrupt", "chat-queue", "chat-action"].iter().map(|k| tree.label(k)).collect();
    let want =
        [Some("Interrupt and send now (⌃Enter)"), Some("Queue behind the running reply (⌘Enter)"), Some("Steer the running reply (Enter)")];
    assert_eq!(labels, want, "agy 1.5 offers all three beside the box");
    press(&mut app.rt, Key::Enter, Mods::default());

    app.pump_until("the steer in the tray", |rt| rt.state.session().chat_queued().iter().any(|q| q.steering));
    // agy has handed the turn over and holds the rest of the steered reply: the steer is still agy's.
    app.hold("handed-over");
    let rows = app.rt.state.session().chat_queued();
    assert_eq!((rows.len(), rows[0].text.as_str(), rows[0].steering), (1, STEER, true), "{rows:?}");
    let tree = elements(&app.rt);
    assert_eq!(tree.text("queued-label"), Some("Steering…"));
    for action in ["queued-send-now", "queued-edit", "queued-withdraw"] {
        assert!(!tree.has(action), "agy gives no steer back, so the row offers no {action}");
    }
    assert!(app.rt.state.session().chat().is_some_and(|c| c.withdrawable().is_empty()), "↑ takes nothing back");
    assert_eq!(app.rt.state.session().chat_steered(), None, "not steered in yet");

    app.release("handed-over");
    app.pump_until("the turn's end", |rt| !busy(rt));
    assert!(app.rt.state.session().chat_queued().is_empty(), "{:?}", app.rt.state.session().chat_queued());
    assert_eq!(super::box_text(&app.rt), STEER, "no user step held it: back to the box");
}
