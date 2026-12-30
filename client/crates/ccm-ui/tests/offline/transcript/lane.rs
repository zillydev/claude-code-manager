//! I8: the mark lane through Rune's real input, over bookmarks the app's own ToggleBookmark set: a tick per mark down
//! the lane where its row sits, crowded ones merged and counted, a press landing on its message, ⌘] and ⌘[ stepping
//! through the drawn marks in order and wrapping (and doing nothing from the find field), dimmed while find is open,
//! a mode-hidden mark's tick leading to the hidden banner (the reader left where they were) and back, a fork origin's
//! tick sitting at and landing on its divider under a tall message, and no lane without marks.

use ccm_core::Command;
use ccm_domain::backend::MetaCommand;
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::marks::{MIN_GAP_PX, merge_ticks};
use ccm_ui::WindowShell;
use ccm_ui::tokens::opacity;
use rune::{Cursor, Key, Mods, Runtime};

use super::{long_in, opened};
use crate::support::{NARROW, Seed, TestApp, click, cmd, cursor_over, elements, press, rect, settle};
use crate::test_app::fixtures::tall_fork_origin;

/// The open session with the turns `pick` names bookmarked through ToggleBookmark, once the lane holds them all.
fn marked(mut app: TestApp, pick: impl Fn(&[Turn]) -> Vec<String>) -> TestApp {
    let Some(session) = app.rt.state.session().active_id().cloned() else { panic!("nothing open") };
    let picked = pick(app.rt.state.session().transcript_view().turns());
    for message in &picked {
        let toggle = MetaCommand::ToggleBookmark { session: session.clone(), message: message.clone() };
        app.rt.state.shared().send(Command::Meta(toggle));
    }
    app.pump_until("the bookmarks' marks", |rt| {
        rt.state.session().transcript_view().lane().iter().filter(|m| m.bookmarked).count() == picked.len()
    });
    settle(&mut app.rt);
    app
}

fn prompts(turns: &[Turn]) -> Vec<&Turn> {
    turns.iter().filter(|t| matches!(t.kind, TurnKind::User { .. })).collect()
}

/// The 2,000-turn session at `size` with an early prompt, three prompts close together mid-way (one crowded tick),
/// and the last prompt bookmarked.
fn long_marked(size: (f32, f32)) -> TestApp {
    marked(long_in(Seed::new().size(size)), |turns| {
        let p = prompts(turns);
        [10, 1000, 1001, 1002, p.len() - 1].iter().map(|&i| p[i].uuid.clone()).collect()
    })
}

fn long() -> TestApp {
    long_marked(ccm_ui::tokens::WINDOW)
}

/// The lane's ticks as the window draws them: each tick key's top down the lane.
fn drawn_ticks(rt: &Runtime<WindowShell>) -> Vec<(String, f32)> {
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
fn step(rt: &mut Runtime<WindowShell>, key: char) -> String {
    press(rt, Key::Command(key), Mods { cmd: true, ..Mods::default() });
    settle(rt);
    rt.state.session().transcript_view().flashing().unwrap_or_default().to_owned()
}

/// The rows the drawn (not mode-hidden) marks sit on, top to bottom.
fn drawn_mark_rows(rt: &Runtime<WindowShell>) -> Vec<String> {
    let tv = rt.state.session().transcript_view();
    tv.lane().iter().filter(|m| !m.hidden).map(|m| tv.row_key(m.row).to_owned()).collect()
}

#[test]
fn a_tick_sits_where_its_mark_is_and_crowded_marks_merge_into_a_count() {
    let app = long_marked(NARROW);
    let rt = &app.rt;
    let tv = rt.state.session().transcript_view();
    let lane = tv.lane();
    assert_eq!(lane.len(), 5, "five bookmarks: {lane:?}");
    let ticks = tv.lane_ticks();
    let tops: Vec<f32> = (0..lane.len()).map(|i| ticks.iter().find(|t| t.marks.contains(&i)).map_or(0.0, |t| t.y)).collect();
    assert!(tops.windows(2).all(|w| w[0] <= w[1]), "down the lane in transcript order: {tops:?}");
    let groups = merge_ticks(&ticks.iter().map(|t| t.y).collect::<Vec<_>>(), MIN_GAP_PX);
    assert_eq!(groups.len(), ticks.len(), "merged ticks sit at least the gap apart");
    let drawn = drawn_ticks(rt);
    assert_eq!(drawn.len(), ticks.len());
    for ((key, y), tick) in drawn.iter().zip(ticks) {
        assert!((y - tick.y).abs() < 0.5, "{key} draws at {y}, placed at {}", tick.y);
    }
    let merged = ticks.iter().find(|t| t.marks.len() > 1).unwrap_or_else(|| panic!("no merged tick in {ticks:?}"));
    let key = format!("tick-{}", merged.marks[0]);
    assert_eq!(elements(rt).texts_under(&key), [merged.marks.len().to_string()], "a merged tick says how many");
    let last = lane.last().map(|m| m.row).unwrap_or_default();
    assert!(tv.rows().len() - last < 4, "the last prompt's mark sits at the end");
}

/// `shapes/long-line`: a one-line reply of 120 sentences near the top and its fifteenth and last of thirty prompts
/// after it bookmarked below it.
fn tall_reply_then_marks() -> TestApp {
    marked(opened(Seed::new().size(NARROW), "shapes/long-line"), |turns| {
        let p = prompts(turns);
        vec![p[15].uuid.clone(), p[p.len() - 1].uuid.clone()]
    })
}

/// Each tick's top down the lane against its row's top in the height cache's total, and where the window draws it.
fn assert_placed_by_heights(rt: &Runtime<WindowShell>) {
    let tv = rt.state.session().transcript_view();
    let summed = tv.row_tops();
    let (tops, total) = (&summed.tops, summed.total);
    let h = rect(rt, "mark-lane")[3];
    let drawn = drawn_ticks(rt);
    for tick in tv.lane_ticks() {
        let m = &tv.lane()[tick.marks[0]];
        let (want, end) = (tops[m.row] / total * h, h - ccm_ui::tokens::transcript::LANE_TICK);
        assert!((tick.y - want.min(end)).abs() < 0.5, "row {} placed at {}, its top by the cache at {want}", m.row, tick.y);
        let by_index = m.row as f32 / tv.rows().len() as f32 * h;
        // Within a gap of the end both orders put the last prompt's tick there, whatever the tall row measures.
        let at_end = want + MIN_GAP_PX >= end;
        assert!(at_end || (tick.y - by_index).abs() > MIN_GAP_PX, "the tall row parts heights from row counts: {by_index}");
        let at = drawn.iter().find(|(k, _)| *k == format!("tick-{}", tick.marks[0])).map(|d| d.1);
        assert!(at.is_some_and(|y| (y - tick.y).abs() < 0.5), "drawn at {at:?}, placed at {}", tick.y);
    }
}

#[test]
fn ticks_sit_by_measured_heights_and_move_as_a_tall_row_is_measured_without_a_rebuild() {
    let mut app = tall_reply_then_marks();
    let tall = format!("turn:{}", crate::support::reply("shapes/long-line", 0));
    let rt = &mut app.rt;
    assert_eq!(rt.state.session().transcript_view().lane().len(), 2);
    assert!(!elements(rt).has(&tall), "the tall reply is not built at the bottom");
    let before: Vec<f32> = rt.state.session().transcript_view().lane_ticks().iter().map(|t| t.y).collect();
    let version = rt.state.session().transcript_view().version();
    rt.update(|s, tx| s.session_mut().jump_top(tx));
    settle(rt);
    // The rows the last frame built report their layout on the next one, whose poll places the ticks.
    settle(rt);
    let tv = rt.state.session().transcript_view();
    assert!(elements(rt).has(&tall), "the top built and measured the tall reply");
    assert_eq!(tv.version(), version, "no rebuild placed them");
    let after: Vec<f32> = tv.lane_ticks().iter().map(|t| t.y).collect();
    assert!(
        (after[0] - before[0]).abs() < MIN_GAP_PX,
        "geometry estimate already placed the tick near its measured spot: {before:?} → {after:?}"
    );
    assert_placed_by_heights(rt);
    // Down through rows never built yet (short of the bottom, whose ↓ button runs it): each one's measure moves the
    // ticks by their live offsets alone. The first steps off the top show ↑.
    for _ in 0..2 {
        super::wheel(rt, -600.0);
    }
    app.quiet();
    let rt = &mut app.rt;
    let runs = rt.state.session().view_stats.views();
    let mut steps = 0;
    // Short of the bottom, where the ↓ button would leave and run the view.
    let left = |rt: &Runtime<WindowShell>| {
        let scroll = &rt.state.session().transcript_view().scroll;
        let (offset, content, view) =
            (scroll.offset().unwrap_or(0.0), scroll.content_h().unwrap_or(0.0), scroll.viewport_h(0.0).unwrap_or(0.0));
        content - view - offset
    };
    while steps < 8 && left(rt) > 1_200.0 {
        super::wheel(rt, -600.0);
        steps += 1;
    }
    assert!(steps >= 2, "the wheel moved through rows never built");
    assert_eq!(rt.state.session().view_stats.views() - runs, 0, "the scroll path never runs the view");
    let moved: Vec<f32> = rt.state.session().transcript_view().lane_ticks().iter().map(|t| t.y).collect();
    assert_ne!(moved, after, "the rows measured on the way moved them");
    assert_placed_by_heights(rt);
}

#[test]
fn a_tick_press_lands_on_its_message_and_flashes_it() {
    let mut app = long();
    let rt = &mut app.rt;
    let tv = rt.state.session().transcript_view();
    let Some((i, m)) = tv.lane().iter().enumerate().rfind(|(_, m)| !m.hidden && m.bookmarked) else { panic!("no bookmark") };
    let want = tv.row_key(m.row).to_owned();
    let tick = tv.lane_ticks().iter().find(|t| t.marks == [i]).map(|t| t.marks[0]);
    let Some(first) = tick else { panic!("the last bookmark merged into another tick") };
    super::wheel(rt, 4000.0);
    click(rt, &format!("tick-{first}"));
    settle(rt);
    assert_eq!(rt.state.session().transcript_view().flashing(), Some(want.as_str()));
    assert!(elements(rt).has(&want), "its row is built and shows");
}

#[test]
fn every_drawn_tick_shows_the_hand() {
    let mut app = long();
    let ticks = drawn_ticks(&app.rt);
    assert!(ticks.len() > 1, "the lane draws its ticks: {ticks:?}");
    for (key, _) in ticks {
        assert_eq!(cursor_over(&mut app.rt, &key), Cursor::Pointer, "{key}: a tick jumps to its mark, so it shows the hand");
    }
}

#[test]
fn cmd_brackets_step_through_the_drawn_marks_in_order_and_wrap() {
    let mut app = long();
    let rt = &mut app.rt;
    let rows = drawn_mark_rows(rt);
    assert!(rows.len() >= 4, "{rows:?}");
    rt.update(|s, tx| s.session_mut().jump_top(tx));
    settle(rt);
    let forward: Vec<String> = (0..=rows.len()).map(|_| step(rt, ']')).collect();
    let mut want = rows.clone();
    want.push(rows[0].clone());
    assert_eq!(forward, want, "⌘] visits every drawn mark from the top, then wraps to the first");
    let back: Vec<String> = (0..2).map(|_| step(rt, '[')).collect();
    assert_eq!(back, [rows[rows.len() - 1].clone(), rows[rows.len() - 2].clone()], "⌘[ before the first wraps to the last");
}

#[test]
fn cmd_bracket_in_the_find_field_steps_nowhere() {
    let mut app = long();
    let rt = &mut app.rt;
    cmd(rt, 'f');
    assert_eq!(step(rt, ']'), "", "the field keeps ⌘]");
    assert_eq!(rect(rt, "mark-lane")[2], ccm_ui::tokens::transcript::LANE_W);
    let lane = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("mark-lane"));
    assert_eq!(lane.map(|e| e.opacity), Some(opacity::LANE_DIMMED), "the lane dims while find is open");
}

/// `claude-subagent-badges`' task notification, bookmarked, is a mark Conversation hides.
#[test]
fn a_mode_hidden_marks_tick_leads_to_the_hidden_banner_and_back_to_default() {
    let mut app = marked(opened(Seed::new(), "claude-subagent-badges"), |turns| {
        turns.iter().filter(|t| matches!(t.kind, TurnKind::TaskNotification { .. })).map(|t| t.uuid.clone()).collect()
    });
    let rt = &mut app.rt;
    rt.update(|s, _| s.session_mut().set_mode("conversation"));
    settle(rt);
    let tv = rt.state.session().transcript_view();
    let Some((i, m)) = tv.lane().iter().enumerate().find(|(_, m)| m.hidden) else { panic!("no hidden mark") };
    let target = m.target.clone();
    let ticks = tv.lane_ticks();
    let Some(tick) = ticks.iter().find(|t| t.marks.contains(&i)) else { panic!("no tick for it") };
    if tick.marks.len() == 1 {
        assert!(tv.all_hidden(&tick.marks), "its tick is dashed");
    }
    rt.update(|s, tx| s.session_mut().jump_top(tx));
    settle(rt);
    let before = rt.state.session().transcript_view().scroll.offset();
    rt.update(|s, _| s.session_mut().jump_to_mark(target.clone()));
    settle(rt);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(elements(rt).text_in("miss-banner", "text"), Some("That message is hidden by Conversation mode."));
    let tv = rt.state.session().transcript_view();
    assert_eq!(tv.scroll.offset(), before, "a missed jump leaves the reader at the top where they were");
    click(rt, "miss-default");
    settle(rt);
    assert_eq!(rt.state.session().mode().id, "default");
    assert!(!elements(rt).has("miss-banner"));
    let tv = rt.state.session().transcript_view();
    let landed = tv.rows().iter().find(|r| Some(r.key.as_str()) == tv.flashing()).map(|r| tv.turns()[r.turn].uuid.clone());
    assert_eq!(landed, Some(target), "the jump lands on the message once Default draws it");
}

/// `lineage-family/fork-a` with the reply it was cut after far taller than the window: the origin tick sits where the
/// origin divider at the reply's end does, not at the reply's top, and a press from the top lands on that divider.
#[test]
fn a_fork_origins_tick_sits_at_and_lands_on_its_divider_under_a_tall_message() {
    let mut app = opened(Seed::new().size(NARROW).copy(tall_fork_origin), "lineage-family/fork-a");
    app.pump_until("the origin's mark", |rt| rt.state.session().transcript_view().lane().iter().any(|m| m.origin));
    let rt = &mut app.rt;
    rt.update(|s, tx| s.session_mut().jump_top(tx));
    settle(rt);
    // The rows the top built report their layout on the next frame, whose poll places the ticks by them.
    settle(rt);
    let tv = rt.state.session().transcript_view();
    let Some((i, m)) = tv.lane().iter().enumerate().find(|(_, m)| m.origin) else { panic!("no origin mark") };
    let divider = tv.row_key(m.row).to_owned();
    let Some(id) = divider.strip_prefix("origin:") else { panic!("the origin tick sits on {divider}, not the origin divider") };
    let message = format!("turn:{id}");
    assert!(elements(rt).has(&message) && !elements(rt).has(&divider), "the tall reply fills the top, its divider below");
    let summed = tv.row_tops();
    let h = rect(rt, "mark-lane")[3];
    let y_of = |key: &str| tv.rows().iter().position(|r| r.key == key).map_or(0.0, |at| summed.tops[at] / summed.total * h);
    let Some(tick) = tv.lane_ticks().iter().find(|t| t.marks.contains(&i)) else { panic!("no tick for it") };
    let end = h - ccm_ui::tokens::transcript::LANE_TICK;
    assert!((tick.y - y_of(&divider).min(end)).abs() < 0.5, "at the divider: {} vs {}", tick.y, y_of(&divider));
    assert!(tick.y - y_of(&message) > MIN_GAP_PX, "well below the reply's top at {}: {}", y_of(&message), tick.y);
    let drawn = drawn_ticks(rt).into_iter().find(|(k, _)| *k == format!("tick-{}", tick.marks[0])).map(|d| d.1);
    assert!(drawn.is_some_and(|y| (y - tick.y).abs() < 0.5), "drawn at {drawn:?}, placed at {}", tick.y);
    click(rt, &format!("tick-{}", tick.marks[0]));
    settle(rt);
    assert_eq!(rt.state.session().transcript_view().flashing(), Some(divider.as_str()), "the press lands on the divider");
    let (view, row) = (rect(rt, "transcript-scroll"), rect(rt, &divider));
    assert!(row[1] >= view[1] && row[1] + row[3] <= view[1] + view[3], "the divider shows whole: {row:?} in {view:?}");
}

#[test]
fn a_session_without_marks_has_no_lane() {
    let app = opened(Seed::new(), "shapes/select");
    let rt = &app.rt;
    assert!(rt.state.session().transcript_view().lane().is_empty());
    assert!(!elements(rt).has("mark-lane"));
}

/// The transcript scroll bar's thumb rect in window points.
fn transcript_thumb(rt: &Runtime<WindowShell>) -> [f32; 4] {
    let view = rect(rt, super::SCROLL);
    rt.elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.key.as_deref() == Some("thumb")
                && e.rect[2] > 0.0
                && e.rect[3] > 0.0
                && e.rect[0] >= view[0]
                && e.rect[0] + e.rect[2] <= view[0] + view[2] + 1.0
                && e.rect[1] >= view[1]
                && e.rect[1] + e.rect[3] <= view[1] + view[3] + 1.0
        })
        .unwrap_or_else(|| panic!("no transcript scrollbar thumb inside {view:?}"))
        .rect
}

/// `shapes/long-line` with its first 10 replies grown to 35 lines each, followed by 20 short turns.
fn uneven_turns(root: &std::path::Path, ids: &mut crate::test_app::fixtures::Ids) {
    let Some(id) = ids.get("shapes/long-line") else { panic!("no shapes/long-line") };
    let file = crate::test_app::fixtures::session_file(root, id);
    let text = std::fs::read_to_string(&file).unwrap();
    let long_reply = (0..35).map(|i| format!("Line {i} of a detailed architectural explanation.")).collect::<Vec<_>>().join("\\n");
    let mut grown = String::with_capacity(text.len() + 30_000);
    let mut replies = 0usize;
    for line in text.lines() {
        if line.contains("\"type\":\"assistant\"")
            && replies < 10
            && let Ok(mut v) = serde_json::from_str::<serde_json::Value>(line)
            && let Some(arr) = v.pointer_mut("/message/content").and_then(|c| c.as_array_mut())
        {
            for item in arr {
                if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                    item["text"] = serde_json::Value::String(long_reply.replace("\\n", "\n"));
                    replies += 1;
                    break;
                }
            }
            grown.push_str(&serde_json::to_string(&v).unwrap());
            grown.push('\n');
            continue;
        }
        grown.push_str(line);
        grown.push('\n');
    }
    assert!(replies >= 5, "expected at least 5 replies grown, got {replies}");
    let dated = std::fs::metadata(&file).and_then(|m| m.modified()).unwrap();
    std::fs::write(&file, grown).unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(dated).unwrap();
}

#[test]
fn bookmark_tick_aligns_with_scrollbar_thumb_when_viewing_bookmark_in_uneven_session() {
    let mut app = marked(opened(Seed::new().copy(uneven_turns), "shapes/long-line"), |turns| {
        let p = prompts(turns);
        vec![p[12].uuid.clone(), p[3].uuid.clone()]
    });
    let rt = &mut app.rt;
    // Jump to each bookmark from the opposite end while rows outside the viewport remain unmeasured.
    for key in ["tick-1", "tick-0"] {
        click(rt, key);
        settle(rt);
        settle(rt);
        let thumb = transcript_thumb(rt);
        let tick = rect(rt, key);
        let tick_mid = tick[1] + tick[3] / 2.0;
        let thumb_mid = thumb[1] + thumb[3] / 2.0;
        assert!(
            tick_mid >= thumb[1] - 4.0 && tick_mid <= thumb[1] + thumb[3] + 4.0,
            "{key} ({tick:?}, mid {tick_mid:.1}) should sit beside the scrollbar thumb ({thumb:?}, mid {thumb_mid:.1})"
        );
    }
}

#[test]
fn bookmark_and_find_ruler_stay_accurate_before_scrolling_the_whole_chat() {
    let mut app = marked(opened(Seed::new().copy(uneven_turns), "shapes/long-line"), |turns| {
        let p = prompts(turns);
        vec![p[3].uuid.clone()]
    });
    let rt = &mut app.rt;
    let lane_h = rect(rt, "mark-lane")[3];
    let cold_y = rect(rt, "tick-0")[1];
    // Open Find on a term present across the uneven turns before scrolling the whole chat.
    super::find::find(rt, "Line 0");
    let ruler_y = |rt: &Runtime<WindowShell>| -> Vec<(String, f32)> {
        let mut out: Vec<(String, f32)> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("ruler-")))
            .map(|e| (e.key.unwrap_or_default(), e.rect[1]))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let cold_ruler = ruler_y(rt);
    assert!(cold_ruler.len() >= 5, "Find marks the tall replies: {cold_ruler:?}");
    // Scroll through the entire chat so every row measures.
    rt.update(|s, tx| s.session_mut().jump_top(tx));
    settle(rt);
    for _ in 0..40 {
        super::wheel(rt, -500.0);
    }
    settle(rt);
    settle(rt);
    let measured_y = rect(rt, "tick-0")[1];
    assert!(
        (cold_y - measured_y).abs() < lane_h * 0.05,
        "cold bookmark position ({cold_y:.1}) should match fully-scrolled position ({measured_y:.1}) within 5% of lane ({lane_h:.1})"
    );
    let measured_ruler = ruler_y(rt);
    for ((k, cy), (mk, my)) in cold_ruler.iter().zip(&measured_ruler) {
        assert_eq!(k, mk);
        assert!((cy - my).abs() < lane_h * 0.06, "cold Find marker {k} ({cy:.1}) should match fully-scrolled position ({my:.1})");
    }
    // Jumping to a Find match aligns its active ruler mark with the scrollbar thumb.
    cmd(rt, 'g');
    settle(rt);
    settle(rt);
    let thumb = transcript_thumb(rt);
    let vp = rect(rt, super::SCROLL);
    let active = rt.state.session().transcript_view().ruler_ticks().iter().find(|t| t.active).copied();
    let Some(active) = active else { panic!("active ruler tick") };
    let active_y = vp[1] + active.y;
    assert!(
        active_y >= thumb[1] - 8.0 && active_y <= thumb[1] + thumb[3] + 8.0,
        "active Find marker ({active_y:.1}) should sit beside the scrollbar thumb ({thumb:?})"
    );
}
