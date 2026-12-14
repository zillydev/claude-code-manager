//! Slash commands through the real session file: one carrying a prompt draws as a prompt's bubble under its `/name`
//! pill, a setting or bare one on one line with what it printed under `⎿`; Find paints a match across the pill and the
//! bubble at each one's own bytes; both kinds show the head's hover actions, with no Fork from here, and a long
//! command in a narrow pane wraps short of them.

use ccm_ui::State;
use ccm_ui::state::turn_menu::TurnAction;
use rune::{ElementInfo, Runtime};

use super::find::{find, marks};
use super::opened;
use crate::support::{NARROW, Seed, rect, rect_in, reveal_turn};
use crate::test_app::commands::{COMPACT, LINES, LONG_COMPACT_LINE, MODEL, MODEL_SET_OPENS, NAME, PLAN, SWARM, with_commands};
use crate::test_app::screenshots::uuid;

fn window() -> crate::support::TestApp {
    opened(with_commands(Seed::new()), NAME)
}

/// The row of the command echoed on line `n`.
fn row(n: u32) -> String {
    format!("turn:{}", uuid(n))
}

/// The elements drawn inside row `row`, brought into view first.
fn inside(rt: &mut Runtime<State>, row: &str) -> Vec<ElementInfo> {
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
fn a_commands_menu_offers_no_fork_where_a_replys_does() {
    let app = window();
    let rt = &app.rt;
    let [swarm, model, compact, plan] = LINES;
    for n in [swarm, model, compact, plan, LONG_COMPACT_LINE] {
        let offered = rt.state.turn_actions(&row(n));
        assert!(!offered.contains(&TurnAction::Fork), "line {n}: {offered:?}");
        assert!(offered.contains(&TurnAction::CopyImage), "line {n} keeps its other actions: {offered:?}");
    }
    assert!(rt.state.turn_actions(&row(swarm + 2)).contains(&TurnAction::Fork), "the reply under /swarm forks");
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
