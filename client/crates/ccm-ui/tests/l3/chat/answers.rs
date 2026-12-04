//! Cards and menus answered by real keys: Agy's `interaction_` choice by a number on the focused card, its form's parts
//! (a choice, ticks, a write-in) going out in the questions' numeric order, the model menu's effort and session-only
//! scope, the refusal's Send anyway; the rows a card's keys step through sit a gap apart, and the row the keys
//! highlight (on the card or a menu) scrolls into view in a window too short for them all.

use std::sync::Arc;

use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::request::{Answer, RequestAnswer};
use ccm_ui::State;
use ccm_ui::tokens::MIN_WINDOW;
use rune::{Key, Mods, Runtime};

use super::{answer_sent, scenario};
use super::{chats, enter, past_dwell, sends, show};
use crate::session_rows::ns;
use crate::support::{SHIFT, click, press, rect, runtime_on, runtime_with, settle, sid, type_text};

fn key(rt: &mut Runtime<State>, k: Key) {
    press(rt, k, Mods::default());
}

fn digit(rt: &mut Runtime<State>, n: char) {
    key(rt, Key::Text(n.to_string()));
}

fn chose(values: &[&str]) -> Answer {
    Answer { chosen: values.iter().map(|v| (*v).to_owned()).collect(), typed: None }
}

/// The element keyed `key` lies whole inside the window's drawn area: nothing above or below it is clipped away.
fn whole(rt: &Runtime<State>, key: &str) -> bool {
    let Some(e) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting) else { return false };
    (e.visible[3] - e.rect[3]).abs() < 0.5
}

#[test]
fn a_number_on_the_focused_agy_choice_answers_with_its_option_id() {
    let backend = scenario("agy-interaction-question");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x601)));
    past_dwell(&backend, &mut rt);
    press(&mut rt, Key::Tab, SHIFT);
    digit(&mut rt, '2');
    let svelte = vec![("interaction_choose_framework".to_owned(), chose(&["opt_svelte"]))];
    assert_eq!(answer_sent(&backend), Some(RequestAnswer::Answers { answers: svelte }));
}

#[test]
fn an_agy_forms_parts_go_out_in_their_numeric_order_with_the_write_in_from_the_box() {
    let backend = scenario("agy-elicitation-form");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x701)));
    past_dwell(&backend, &mut rt);
    // q1 from the box: ↓ to production, Enter. q2 on the focused card: ticks by number, Enter. q10: typed.
    key(&mut rt, Key::Down);
    enter(&mut rt);
    press(&mut rt, Key::Tab, SHIFT);
    digit(&mut rt, '1');
    digit(&mut rt, '3');
    enter(&mut rt);
    assert_eq!(answer_sent(&backend), None, "two parts of three answered");
    type_text(&mut rt, "release manager");
    enter(&mut rt);
    let Some(RequestAnswer::Answers { answers }) = answer_sent(&backend) else { panic!("{:?}", answer_sent(&backend)) };
    let keys: Vec<&str> = answers.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["q1", "q2", "q10"], "by number, not as the fields sort");
    assert_eq!(answers[0].1, chose(&["production"]));
    assert_eq!(answers[1].1, chose(&["lint", "smoke test"]));
    assert_eq!(answers[2].1.typed.as_deref(), Some("release manager"));
    assert!(sends(&backend).is_empty(), "the write-in went to the card, not out as a prompt");
}

#[test]
fn a_cards_rows_sit_a_gap_apart() {
    for (name, id) in [("claude-question", 0x501), ("permission-warning", 0x801)] {
        let backend = scenario(name);
        let mut rt = runtime_on(backend);
        show(&mut rt, &sid(&ns(id)));
        let [_, y0, _, h0] = rect(&rt, "card-option-0");
        let [_, y1, ..] = rect(&rt, "card-option-1");
        let gap = ccm_ui::tokens::theme(rt.state.config(), true).space.xs;
        assert!((y1 - (y0 + h0) - gap).abs() < 0.5, "{name}: rows {} apart, not {gap}", y1 - (y0 + h0));
    }
}

/// How much shorter than the smallest window the `/` menu's pane is.
const SHORTER: f32 = 100.0;

#[test]
fn the_row_the_keys_highlight_scrolls_into_view_on_a_short_card_and_in_the_slash_menu() {
    let backend = scenario("claude-question");
    let mut rt = runtime_with(Arc::clone(&backend), MIN_WINDOW, true);
    show(&mut rt, &sid(&ns(0x501)));
    assert!(!whole(&rt, "card-own"), "the window is short enough that the own-answer row starts out of view");
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Down);
    settle(&mut rt);
    assert!(whole(&rt, "card-own"), "↓ from the box brought the own-answer row into view");

    // A pane shorter than the smallest window, so the menu's eight commands overflow the room above the box.
    let backend = scenario("slash-output");
    let mut rt = runtime_with(Arc::clone(&backend), (MIN_WINDOW.0, MIN_WINDOW.1 - SHORTER), true);
    show(&mut rt, &sid(&ns(0xc01)));
    type_text(&mut rt, "/");
    settle(&mut rt);
    let (ranked, _) = rt.state.slash_ranked();
    let Some(last) = ranked.last().map(|(r, _)| format!("slash:{}", r.name)) else { panic!("no commands") };
    assert!(rect(&rt, "slash-menu")[1] >= rect(&rt, "transcript")[1], "the menu stays under the header");
    assert!(!whole(&rt, &last), "the last command starts below the menu's fold");
    for _ in 1..ranked.len() {
        key(&mut rt, Key::Down);
    }
    settle(&mut rt);
    assert!(whole(&rt, &last), "↓ to the last command scrolled it into view");
}

#[test]
fn the_model_menu_steps_effort_and_tab_picks_for_this_session_at_one_height() {
    let backend = scenario("slash-output");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0xc01)));
    press(&mut rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Left);
    settle(&mut rt);
    let tall = rect(&rt, "model-menu")[3];
    key(&mut rt, Key::Tab);
    settle(&mut rt);
    assert!(rt.state.chat.model.as_ref().is_some_and(|m| m.session_button), "Tab focuses This session only");
    assert!((rect(&rt, "model-menu")[3] - tall).abs() < 0.5, "the keys line keeps the menu's height");
    enter(&mut rt);
    let set: Vec<ChatCommand> = chats(&backend)
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| matches!(c, ChatCommand::SetModel { .. } | ChatCommand::SetEffort { .. }))
        .collect();
    assert!(set.contains(&ChatCommand::SetModel { model: Some("claude-sonnet-4-5".into()) }), "{set:?}");
    assert!(set.contains(&ChatCommand::SetEffort { effort: Some("medium".into()) }), "← stepped high down to medium: {set:?}");
    let doc = backend.composer_doc();
    assert!(!doc.picks.contains_key("default:claude"), "a session-only pick saves no default: {:?}", doc.picks);
}

#[test]
fn a_command_claude_does_not_list_goes_out_by_send_anyway() {
    let backend = scenario("slash-output");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0xc01)));
    type_text(&mut rt, "/frobnicate now");
    assert!(rt.state.chat.slash.is_none(), "the caret left the command word, so the menu closed");
    enter(&mut rt);
    settle(&mut rt);
    assert!(sends(&backend).is_empty(), "refused first");
    click(&mut rt, "line-send-anyway");
    assert_eq!(sends(&backend), ["/frobnicate now"]);
}

/// A one-question card whose first option previews `preview`.
fn previewing(preview: &str) -> ccm_domain::backend::chat::ChatEvent {
    use ccm_domain::machines::request::{RawQuestion, claude_question};
    let raw = serde_json::json!({ "question": "Which schema?", "header": "Schema", "options": [
        { "label": "Wide", "preview": preview }, { "label": "Narrow" }
    ]});
    let raw: RawQuestion = serde_json::from_value(raw).unwrap_or_else(|e| panic!("{e}"));
    let Some(card) = claude_question("req-preview", vec![raw], None) else { panic!("no card") };
    ccm_domain::backend::chat::ChatEvent::Request { card }
}

#[test]
fn a_questions_preview_draws_its_code_plain_and_scrolls_in_its_own_box() {
    for lines in [2, 60] {
        let backend = scenario("claude-streaming");
        let mut rt = runtime_on(Arc::clone(&backend));
        let id = super::hosted(&rt);
        let code: String = (1..=lines).map(|n| format!("CREATE TABLE t{n} (id INTEGER);")).collect::<Vec<_>>().join("\n");
        assert!(backend.hooks().inject_event(&id, previewing(&format!("```sql\n{code}\n```"))), "the CLI runs");
        settle(&mut rt);
        show(&mut rt, &id);
        settle(&mut rt);
        if lines == 2 {
            // The code block's own box would be a fill inside the preview's, smaller than it.
            let [x, y, w, h] = rect(&rt, "card-preview").map(|v| v * crate::support::SCALE);
            let inside =
                |[ix, iy, iw, ih]: [f32; 4]| ix >= x && iy >= y && ix + iw <= x + w && iy + ih <= y + h && (iw < w - 1.0 || ih < h - 1.0);
            // A glyph is a fill too, but never wider than a few characters.
            let framed = rt.instances.iter().any(|i| inside(i.rect) && i.fill.iter().any(|c| *c > 0.0) && i.rect[2] > w / 2.0);
            assert!(!framed, "no code box framed inside the preview's own");
        } else {
            let tall = rect(&rt, "card-preview-box")[3];
            let cap = ccm_ui::tokens::transcript::scroll_box(ccm_domain::appearance::SCROLL_PX.tool_input);
            assert!(tall <= cap + 0.5, "the preview scrolls past {cap}, not {tall}");
        }
    }
}
