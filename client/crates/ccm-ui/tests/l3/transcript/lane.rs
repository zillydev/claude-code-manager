//! I8: the mark lane over `long-session` (bookmarks, two forks at one reply) through Rune's real input: a tick per
//! mark down the lane where its row sits, crowded ones merged and counted, a press landing on its message, ⌘] and ⌘[
//! stepping through the drawn marks in order and wrapping (and doing nothing from the find field), dimmed while find
//! is open, a mode-hidden mark's tick leading to the hidden banner (the reader left where they were) and back, and no
//! lane without marks.

use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::marks::{MIN_GAP_PX, merge_ticks};
use ccm_ui::State;
use ccm_ui::tokens::opacity;
use rune::{Key, Mods, Runtime};

use super::{first_idle, idle_with, long, opened, reply, user};
use crate::session_rows::ns;
use crate::support::{NARROW, click, cmd, data, elements, press, rect, settle};

/// The lane's ticks as the window draws them: each tick key's top down the lane.
fn drawn_ticks(rt: &Runtime<State>) -> Vec<(String, f32)> {
    let lane = rect(rt, "mark-lane");
    let mut ticks: Vec<(String, f32)> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("tick-")))
        .filter_map(|e| Some((e.key?, e.rect[1] - lane[1])))
        .collect();
    ticks.sort_by(|a, b| a.1.total_cmp(&b.1));
    ticks
}

/// Steps with ⌘] (`'['` for ⌘[) and gives the row it landed on and flashed.
fn step(rt: &mut Runtime<State>, key: char) -> String {
    press(rt, Key::Command(key), Mods { cmd: true, ..Mods::default() });
    settle(rt);
    rt.state.transcript_view().flashing().unwrap_or_default().to_owned()
}

/// The rows the drawn (not mode-hidden) marks sit on, top to bottom.
fn drawn_mark_rows(rt: &Runtime<State>) -> Vec<String> {
    let tv = rt.state.transcript_view();
    tv.lane().iter().filter(|m| !m.hidden).map(|m| tv.row_key(m.row).to_owned()).collect()
}

#[test]
fn a_tick_sits_where_its_mark_is_and_crowded_marks_merge_into_a_count() {
    let (_b, rt) = opened(data("long-session"), &ns(0xa01), NARROW);
    let tv = rt.state.transcript_view();
    let lane = tv.lane();
    assert_eq!(lane.len(), 5, "four bookmarks and the forks' reply: {lane:?}");
    assert_eq!(lane.iter().filter(|m| m.bookmarked).count(), 4);
    assert_eq!(lane.iter().find(|m| m.forks > 0).map(|m| m.forks), Some(2), "both forks share one mark");
    let ticks = tv.lane_ticks();
    let tops: Vec<f32> = (0..lane.len()).map(|i| ticks.iter().find(|t| t.marks.contains(&i)).map_or(0.0, |t| t.y)).collect();
    assert!(tops.windows(2).all(|w| w[0] <= w[1]), "down the lane in transcript order: {tops:?}");
    let groups = merge_ticks(&ticks.iter().map(|t| t.y).collect::<Vec<_>>(), MIN_GAP_PX);
    assert_eq!(groups.len(), ticks.len(), "merged ticks sit at least the gap apart");
    let drawn = drawn_ticks(&rt);
    assert_eq!(drawn.len(), ticks.len());
    for ((key, y), tick) in drawn.iter().zip(ticks) {
        assert!((y - tick.y).abs() < 0.5, "{key} draws at {y}, placed at {}", tick.y);
    }
    let merged = ticks.iter().find(|t| t.marks.len() > 1).unwrap_or_else(|| panic!("no merged tick in {ticks:?}"));
    let key = format!("tick-{}", merged.marks[0]);
    assert_eq!(elements(&rt).texts_under(&key), [merged.marks.len().to_string()], "a merged tick says how many");
    let last = lane.last().map(|m| m.row).unwrap_or_default();
    assert!(tv.rows().len() - last < 4, "the last prompt's mark sits at the end");
}

/// A long one-line reply near the top, which the cache guesses at one line until it is built, and bookmarked prompts
/// below it.
fn tall_reply_then_marks() -> ccm_core::fake::ScenarioData {
    let mut turns = vec![user("u0", "Tell me everything."), reply("a0", &"Every word of it, on one long line. ".repeat(400))];
    for i in 1..=30 {
        turns.extend([user(&format!("u{i}"), "And then?"), reply(&format!("a{i}"), "Then this.")]);
    }
    let mut d = idle_with(turns);
    let meta = SessionMeta { bookmarks: vec!["u15".into(), "u30".into()], ..SessionMeta::default() };
    d.meta.sessions.insert(first_idle().to_owned(), meta);
    d
}

/// Each tick's top down the lane against its row's top in the height cache's total, and where the window draws it.
fn assert_placed_by_heights(rt: &Runtime<State>) {
    let tv = rt.state.transcript_view();
    let summed = tv.heights.tops(tv.rows(), tv.turns(), tv.version());
    let (tops, total) = (&summed.tops, summed.total);
    let h = rect(rt, "mark-lane")[3];
    let drawn = drawn_ticks(rt);
    for tick in tv.lane_ticks() {
        let m = &tv.lane()[tick.marks[0]];
        let (want, end) = (tops[m.row] / total * h, h - ccm_ui::tokens::transcript::LANE_TICK);
        assert!((tick.y - want.min(end)).abs() < 0.5, "row {} placed at {}, its top by the cache at {want}", m.row, tick.y);
        let by_index = m.row as f32 / tv.rows().len() as f32 * h;
        assert!(want >= end || (tick.y - by_index).abs() > MIN_GAP_PX, "the tall row parts heights from row counts: {by_index}");
        let at = drawn.iter().find(|(k, _)| *k == format!("tick-{}", tick.marks[0])).map(|d| d.1);
        assert!(at.is_some_and(|y| (y - tick.y).abs() < 0.5), "drawn at {at:?}, placed at {}", tick.y);
    }
}

#[test]
fn ticks_sit_by_measured_heights_and_move_as_a_tall_row_is_measured_without_a_rebuild() {
    let (_b, mut rt) = opened(tall_reply_then_marks(), first_idle(), NARROW);
    assert_eq!(rt.state.transcript_view().lane().len(), 2);
    assert!(!elements(&rt).has("turn:a0"), "the tall reply is not built at the bottom");
    let before: Vec<f32> = rt.state.transcript_view().lane_ticks().iter().map(|t| t.y).collect();
    let version = rt.state.transcript_view().version();
    rt.update(|s, tx| s.jump_top(tx));
    settle(&mut rt);
    // The rows the last frame built report their layout on the next one, whose poll places the ticks.
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    assert!(elements(&rt).has("turn:a0"), "the top built and measured the tall reply");
    assert_eq!(tv.version(), version, "no rebuild placed them");
    let after: Vec<f32> = tv.lane_ticks().iter().map(|t| t.y).collect();
    assert!(after[0] - before[0] > MIN_GAP_PX && after[1] >= before[1], "its measure pushed the ticks down: {before:?} → {after:?}");
    assert_placed_by_heights(&rt);
    // Down through rows never built yet (short of the bottom, whose ↓ button runs it): each one's measure moves the
    // ticks by their live offsets alone. The first steps off the top show ↑.
    for _ in 0..2 {
        super::wheel(&mut rt, -600.0);
    }
    let runs = rt.state.view_stats.views();
    for _ in 0..8 {
        super::wheel(&mut rt, -600.0);
    }
    assert_eq!(rt.state.view_stats.views() - runs, 0, "the scroll path never runs the view");
    let moved: Vec<f32> = rt.state.transcript_view().lane_ticks().iter().map(|t| t.y).collect();
    assert_ne!(moved, after, "the rows measured on the way moved them");
    assert_placed_by_heights(&rt);
}

#[test]
fn a_tick_press_lands_on_its_message_and_flashes_it() {
    let (_b, mut rt) = long();
    let tv = rt.state.transcript_view();
    let Some((i, m)) = tv.lane().iter().enumerate().rfind(|(_, m)| !m.hidden && m.bookmarked) else { panic!("no bookmark") };
    let want = tv.row_key(m.row).to_owned();
    let tick = tv.lane_ticks().iter().find(|t| t.marks == [i]).map(|t| t.marks[0]);
    let Some(first) = tick else { panic!("the last bookmark merged into another tick") };
    super::wheel(&mut rt, 4000.0);
    click(&mut rt, &format!("tick-{first}"));
    settle(&mut rt);
    assert_eq!(rt.state.transcript_view().flashing(), Some(want.as_str()));
    assert!(elements(&rt).has(&want), "its row is built and shows");
}

#[test]
fn cmd_brackets_step_through_the_drawn_marks_in_order_and_wrap() {
    let (_b, mut rt) = long();
    let rows = drawn_mark_rows(&rt);
    assert!(rows.len() >= 4, "{rows:?}");
    rt.update(|s, tx| s.jump_top(tx));
    settle(&mut rt);
    let forward: Vec<String> = (0..=rows.len()).map(|_| step(&mut rt, ']')).collect();
    let mut want = rows.clone();
    want.push(rows[0].clone());
    assert_eq!(forward, want, "⌘] visits every drawn mark from the top, then wraps to the first");
    let back: Vec<String> = (0..2).map(|_| step(&mut rt, '[')).collect();
    assert_eq!(back, [rows[rows.len() - 1].clone(), rows[rows.len() - 2].clone()], "⌘[ before the first wraps to the last");
}

#[test]
fn cmd_bracket_in_the_find_field_steps_nowhere() {
    let (_b, mut rt) = long();
    cmd(&mut rt, 'f');
    assert_eq!(step(&mut rt, ']'), "", "the field keeps ⌘]");
    assert_eq!(rect(&rt, "mark-lane")[2], ccm_ui::tokens::transcript::LANE_W);
    let lane = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("mark-lane"));
    assert_eq!(lane.map(|e| e.opacity), Some(opacity::LANE_DIMMED), "the lane dims while find is open");
}

#[test]
fn a_mode_hidden_marks_tick_leads_to_the_hidden_banner_and_back_to_default() {
    let (_b, mut rt) = long();
    rt.update(|s, _| s.set_mode("conversation"));
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    let Some((i, m)) = tv.lane().iter().enumerate().find(|(_, m)| m.hidden) else { panic!("no hidden mark") };
    let target = m.target.clone();
    let ticks = tv.lane_ticks();
    let Some(tick) = ticks.iter().find(|t| t.marks.contains(&i)) else { panic!("no tick for it") };
    if tick.marks.len() == 1 {
        assert!(tv.all_hidden(&tick.marks), "its tick is dashed");
    }
    rt.update(|s, tx| s.jump_top(tx));
    settle(&mut rt);
    let before = rt.state.transcript_view().scroll.offset();
    rt.update(|s, _| s.jump_to_mark(target.clone()));
    settle(&mut rt);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(elements(&rt).text_in("miss-banner", "text"), Some("That message is hidden by Conversation mode."));
    let tv = rt.state.transcript_view();
    assert_eq!(tv.scroll.offset(), before, "a missed jump leaves the reader at the top where they were");
    assert!(!tv.scroll.at_bottom());
    click(&mut rt, "miss-default");
    settle(&mut rt);
    assert_eq!(rt.state.mode().id, "default");
    assert!(!elements(&rt).has("miss-banner"));
    let tv = rt.state.transcript_view();
    let landed = tv.rows().iter().find(|r| Some(r.key.as_str()) == tv.flashing()).map(|r| tv.turns()[r.turn].uuid.clone());
    assert_eq!(landed, Some(target), "the jump lands on the message once Default draws it");
}

#[test]
fn a_session_without_marks_has_no_lane() {
    let (_b, rt) = opened(idle_with(vec![user("u1", "Hi."), reply("a1", "Hello.")]), first_idle(), ccm_ui::tokens::WINDOW);
    assert!(rt.state.transcript_view().lane().is_empty());
    assert!(!elements(&rt).has("mark-lane"));
}
