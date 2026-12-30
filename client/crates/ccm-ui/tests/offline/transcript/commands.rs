//! Slash commands through the real session file: one carrying a prompt draws as a prompt's bubble under its `/name`
//! pill, a setting or bare one on one line with what it printed under `⎿`; Find paints a match across the pill and the
//! bubble at each one's own bytes; both kinds show the head's hover actions, and Fork from here copies a command whole
//! (its skill body or what it printed) and nothing after it; a long command in a narrow pane wraps short of them.

use ccm_core::Command;
use ccm_domain::backend::transcript::TurnKind;
use ccm_ui::WindowShell;
use ccm_ui::state::Preview;
use ccm_ui::state::transcript::RowKind;
use ccm_ui::state::turn_menu::TurnAction;
use rune::{ElementInfo, Runtime};

use super::find::{find, marks};
use super::opened;
use crate::support::{NARROW, Seed, click, rect, rect_in, reveal_turn, right_click, settle};
use crate::test_app::commands::{COMPACT, LINES, LONG_COMPACT_LINE, MODEL, MODEL_SET_OPENS, NAME, PLAN, SWARM, with_commands};
use crate::test_app::screenshots::uuid;
use crate::test_app::session_file;

fn window() -> crate::support::TestApp {
    opened(with_commands(Seed::new()), NAME)
}

/// The row of the command echoed on line `n`.
fn row(n: u32) -> String {
    format!("turn:{}", uuid(n))
}

/// The elements drawn inside row `row`, brought into view first.
fn inside(rt: &mut Runtime<WindowShell>, row: &str) -> Vec<ElementInfo> {
    reveal_turn(rt, row);
    let all = rt.elements();
    let Some(scope) = all.iter().find(|e| e.key.as_deref() == Some(row) && !e.exiting) else { panic!("no {row}") };
    let prefix = format!("{}/", scope.path);
    all.into_iter().filter(|e| e.path.starts_with(&prefix) && !e.exiting).collect()
}

fn text_of(els: &[ElementInfo], key: &str) -> Option<String> {
    els.iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.text.clone())
}

fn has(els: &[ElementInfo], key: &str) -> bool {
    els.iter().any(|e| e.key.as_deref() == Some(key))
}

#[test]
fn a_prompt_carrying_command_draws_a_bubble_under_its_name_and_a_setting_stays_on_one_line() {
    let mut app = window();
    let rt = &mut app.rt;
    let [swarm, model, compact, plan] = LINES;

    for (n, name, asked) in [(swarm, "/swarm", SWARM), (plan, "/plan", PLAN)] {
        let els = inside(rt, &row(n));
        assert_eq!(text_of(&els, "command-name").as_deref(), Some(name), "{name}'s pill");
        let bubble = els.iter().find(|e| e.key.as_deref() == Some("bubble")).map(|e| e.path.clone());
        let Some(bubble) = bubble else { panic!("{name} draws no bubble") };
        let body = els.iter().find(|e| e.path.starts_with(&bubble) && e.key.as_deref() == Some("text"));
        assert_eq!(body.and_then(|e| e.text.clone()).as_deref(), Some(asked), "{name}'s prompt, whole, in its bubble");
        assert!(!has(&els, "prompt-mark"), "{name} draws no one-line `›`");
    }

    for (n, said) in [(model, MODEL), (compact, COMPACT)] {
        let els = inside(rt, &row(n));
        assert_eq!(text_of(&els, "text").as_deref(), Some(said));
        assert!(has(&els, "prompt-mark"), "{said} on one line after `›`");
        assert!(!has(&els, "bubble") && !has(&els, "command-pill"), "{said} draws no bubble or pill");
    }
    let els = inside(rt, &row(model));
    // Markdown isolates the parenthetical's direction, so the drawn text carries bidi marks round it.
    assert!(els.iter().any(|e| e.text.as_deref().is_some_and(|t| t.starts_with(MODEL_SET_OPENS))), "/model's output under ⎿");
    assert!(has(&els, "outcome-mark"));
    let [_, line_y, _, line_h] = rect_in(rt, &row(model), "command");
    let [_, out_y, ..] = rect_in(rt, &row(model), "outcome");
    assert!(out_y >= line_y + line_h, "the output sits under the command's line");
}

#[test]
fn find_paints_a_match_across_the_pill_and_the_bubble_at_each_ones_own_bytes() {
    let mut app = window();
    let rt = &mut app.rt;
    find(rt, "swarm I want");
    let painted = marks(rt);
    let pill = painted.iter().find(|(p, _)| p.contains("command-pill")).map(|(_, t)| t.as_str());
    let body = painted.iter().find(|(p, _)| p.contains("bubble")).map(|(_, t)| t.as_str());
    assert_eq!((pill, body), (Some("swarm"), Some("I want")), "{painted:?}");

    find(rt, "cache eviction");
    let painted = marks(rt);
    assert!(painted.iter().any(|(p, t)| p.contains("bubble") && t == "cache eviction"), "{painted:?}");
    assert!(painted.iter().all(|(p, _)| !p.contains("command-pill")), "{painted:?}");
}

#[test]
fn both_kinds_of_command_show_the_heads_hover_actions() {
    let mut app = window();
    let rt = &mut app.rt;
    let [swarm, model, ..] = LINES;
    for (n, head) in [(swarm, "head"), (model, "command")] {
        let key = row(n);
        reveal_turn(rt, &key);
        let [x, y, w, _] = rect_in(rt, &key, head);
        rt.pointer_move(x + w / 2.0, y + 2.0);
        rt.frame(0.0);
        let els = inside(rt, &key);
        let Some(actions) = els.iter().find(|e| e.key.as_deref() == Some("actions")) else { panic!("no actions on {key}") };
        assert!(actions.opacity > 0.0, "{key}'s actions show while hovered");
        assert!(has(&els, "copy-id"));
        rt.pointer_leave();
        rt.frame(0.0);
    }
}

#[test]
fn every_commands_menu_offers_fork_from_here() {
    let app = window();
    let [swarm, model, compact, plan] = LINES;
    for n in [swarm, model, compact, plan, LONG_COMPACT_LINE] {
        let offered = app.rt.state.session().turn_actions(&row(n));
        assert!(offered.contains(&TurnAction::Fork) && offered.contains(&TurnAction::CopyImage), "line {n}: {offered:?}");
    }
}

/// What a fork made at a command holds: its file's uuids, its last turn, and the parent's preview of the message the
/// origin row under that turn names.
struct Forked {
    uuids: Vec<String>,
    last: TurnKind,
    origin: String,
}

/// Takes Fork from here on line `n`'s command through its menu.
fn forked_at(n: u32) -> Forked {
    let mut app = window();
    let from = app.sid(NAME);
    reveal_turn(&mut app.rt, &row(n));
    right_click(&mut app.rt, &row(n));
    click(&mut app.rt, "turn-fork");
    let opened = |rt: &Runtime<WindowShell>| {
        rt.state.session().active_id().is_some_and(|s| *s != from) && !rt.state.session().transcript_view().turns().is_empty()
    };
    app.pump_until("the fork", opened);
    settle(&mut app.rt);
    let made = app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("nothing open"));
    let text = std::fs::read_to_string(session_file(&app.root, made.as_str())).unwrap_or_else(|e| panic!("the fork's file: {e}"));
    let uuids =
        text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()?.get("uuid")?.as_str().map(str::to_owned)).collect();
    let tv = app.rt.state.session().transcript_view();
    let last = tv.turns().last().map(|t| t.kind.clone()).unwrap_or_else(|| panic!("the fork shows no turn"));

    let rows = tv.rows();
    let Some(at) = rows.iter().position(|r| matches!(r.kind, RowKind::Origin { .. })) else { panic!("no origin row: {rows:#?}") };
    let RowKind::Origin { message: Some(message), .. } = &rows[at].kind else { panic!("the origin names no message: {:?}", rows[at]) };
    let under = at.checked_sub(1).and_then(|a| rows.get(a)).map(|r| &tv.turns()[r.turn].kind);
    assert!(matches!(under, Some(TurnKind::Command { .. })), "the origin row sits under the command: {under:?}");

    let message = message.clone();
    app.rt.state.shared().send(Command::MessagePreviews { session: from.clone(), messages: vec![message.clone()] });
    let ready = |rt: &Runtime<WindowShell>| {
        matches!(rt.state.session().data().previews.get(&from).and_then(|p| p.get(&message)), Some(Preview::Ready(_)))
    };
    app.pump_until("the origin's preview", ready);
    let Some(Preview::Ready(preview)) = app.rt.state.session().data().previews.get(&from).and_then(|p| p.get(&message)).cloned() else {
        panic!("no preview of {message}")
    };
    Forked { uuids, last, origin: preview.text }
}

#[test]
fn forking_a_skill_takes_its_body_but_not_the_reply_after_it() {
    let swarm = LINES[0];
    let fork = forked_at(swarm);
    assert_eq!(fork.uuids, [uuid(swarm), uuid(swarm + 1)]);
    assert!(matches!(fork.last, TurnKind::Command { ref command, .. } if command.starts_with("/swarm")), "{:?}", fork.last);
    assert!(fork.origin.starts_with("/swarm"), "the parent's message reads as the command: {:?}", fork.origin);
}

#[test]
fn forking_a_setting_takes_what_it_printed_but_not_the_next_command() {
    let model = LINES[1];
    let fork = forked_at(model);
    assert_eq!(fork.uuids.last(), Some(&uuid(model + 1)), "ends on the printed line: {:?}", fork.uuids);
    let TurnKind::Command { command, output } = fork.last else { panic!("{:?}", fork.last) };
    assert_eq!(command, MODEL);
    assert!(output.is_some_and(|o| o.starts_with(MODEL_SET_OPENS)));
    assert_eq!(fork.origin, MODEL, "the parent's message reads as the command");
}

#[test]
fn a_long_command_in_a_narrow_pane_wraps_short_of_its_hover_actions() {
    let mut app = opened(with_commands(Seed::new().size(NARROW)), NAME);
    let rt = &mut app.rt;
    let key = row(LONG_COMPACT_LINE);
    reveal_turn(rt, &key);
    let [x, y, w, _] = rect_in(rt, &key, "command");
    rt.pointer_move(x + w / 2.0, y + 2.0);
    rt.frame(0.0);
    let [rx, _, rw, _] = rect(rt, &key);
    let [ax, _, aw, _] = rect_in(rt, &key, "actions");
    let [tx, _, _, th] = rect_in(rt, &key, "text");
    let [.., time_h] = rect_in(rt, &key, "time");
    assert!(th > 2.0 * time_h, "the instructions wrap over several lines ({th} pt tall)");
    assert!(ax >= rx && ax + aw <= rx + rw, "the actions [{ax}, {}] stay inside the row [{rx}, {}]", ax + aw, rx + rw);
    assert!(ax + aw <= tx, "the text wraps short of the actions");
}
