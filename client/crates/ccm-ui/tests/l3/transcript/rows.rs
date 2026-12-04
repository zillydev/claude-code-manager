//! The rows on the page: the mode decides which draw, and the chat's sides: a prompt's bubble at the column's right,
//! no wider than three quarters of it, and a reply full width at the left under its model and time, its ∴ and
//! narration lines drawing their Markdown; and the virtual list's version, which moves only with the rows.

use ccm_core::Command;
use ccm_domain::backend::meta::MetaCommand;
use ccm_domain::backend::transcript::{Block, PeerKind, TurnKind};

use super::{drawn_rows, first_idle, idle_with, long, opened, reply, texts_under, turn, user};
use crate::session_rows::ns;
use crate::support::{click, menu_item, rect, rect_in, settle, sid};

fn mode(rt: &mut rune::Runtime<ccm_ui::State>, name: &str) {
    click(rt, "header-mode");
    let item = menu_item(rt, name);
    click(rt, &item);
    settle(rt);
}

#[test]
fn switching_the_mode_redraws_the_rows_it_keeps() {
    let (_backend, mut rt) = long();
    let count = |rt: &rune::Runtime<ccm_ui::State>| rt.state.transcript_view().rows().len();
    let systems = |rt: &rune::Runtime<ccm_ui::State>| {
        let tv = rt.state.transcript_view();
        tv.rows().iter().filter(|r| matches!(tv.turns()[r.turn].kind, TurnKind::System { .. })).count()
    };
    let (all, shown) = (count(&rt), systems(&rt));
    assert!(shown > 0, "Default shows system lines");
    mode(&mut rt, "Conversation");
    assert_eq!(rt.state.mode().id, "conversation");
    assert!(count(&rt) < all && systems(&rt) == 0, "Conversation drops tool-only turns and system lines");
    assert!(!drawn_rows(&rt).is_empty(), "and still draws the rest");
    mode(&mut rt, "Default");
    assert_eq!(count(&rt), all);
}

#[test]
fn a_prompt_sits_right_in_a_bubble_and_a_reply_runs_full_width_at_the_left() {
    let long_prompt = "A prompt long enough to wrap: ".repeat(12);
    let turns = vec![user("u1", "Short."), reply("a1", "A reply."), user("u2", &long_prompt)];
    let (_backend, rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    let [cx, _, cw, _] = rect(&rt, "reading-column");
    let column_right = cx + cw;
    let [bx, _, bw, _] = rect_in(&rt, "turn:u1", "bubble");
    assert!((bx + bw - column_right).abs() < 1.0, "the short bubble's right edge is the column's: {} vs {column_right}", bx + bw);
    assert!(bw < cw * 0.3, "it shrinks to its text: {bw}");
    let [lx, _, lw, _] = rect_in(&rt, "turn:u2", "bubble");
    assert!((lx + lw - column_right).abs() < 1.0);
    assert!(lw <= cw * 0.75 + 0.5 && lw > cw * 0.7, "a long prompt wraps at three quarters of the column: {lw} of {cw}");
    let [rx, _, rw, _] = rect(&rt, "turn:a1");
    assert!((rx - cx).abs() < 1.0 && (rw - cw).abs() < 1.0, "the reply spans the column");
    let [mx, ..] = rect_in(&rt, "turn:a1", "model");
    assert!(mx > cx, "its head is indented");
    let says = super::texts_under(&rt, "turn:a1");
    assert_eq!(says.first().map(String::as_str), Some("opus-4-5"), "model first: {says:?}");
}

#[test]
fn a_collapsed_reasoning_line_and_a_narration_draw_their_markdown() {
    let blocks = vec![
        Block::Thinking { text: "**Checking the cache** before `editing`\nthen the rest.".into(), summarized: true },
        Block::Narration { text: "Checked **both** caches.".into() },
    ];
    let model = Some("claude-opus-4-5".into());
    let turns = vec![user("u1", "Go."), turn("a1", TurnKind::Assistant { model, effort: None, blocks })];
    let (_backend, rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    let drawn = texts_under(&rt, "turn:a1").join("\n");
    assert!(!drawn.contains("**") && !drawn.contains('`'), "no Markdown source shows: {drawn}");
    assert!(drawn.contains("Checking the cache before") && !drawn.contains("then the rest"), "one line of the summary: {drawn}");
    assert!(drawn.contains("Checked both caches. · summary"), "{drawn}");
}

#[test]
fn the_rows_version_moves_only_when_the_open_sessions_rows_change() {
    let (_backend, mut rt) = long();
    let version = |rt: &rune::Runtime<ccm_ui::State>| rt.state.transcript_view().version();
    let send = |rt: &mut rune::Runtime<ccm_ui::State>, meta: MetaCommand| {
        rt.state.shared().send(Command::Meta(meta));
        rt.frame(0.0);
        rt.frame(0.0);
    };
    let Some(message) = rt.state.transcript().and_then(|t| t.turns.iter().find(|t| !t.uuid.is_empty())).map(|t| t.uuid.clone()) else {
        panic!("a turn with a uuid")
    };
    let before = version(&rt);
    send(&mut rt, MetaCommand::ToggleBookmark { session: sid(&ns(0xa02)), message: "elsewhere".into() });
    send(&mut rt, MetaCommand::SetNote { session: sid(&ns(0xa02)), note: Some("Not drawn here.".into()) });
    assert_eq!(version(&rt), before, "another session's bookmark and note change nothing drawn here");

    send(&mut rt, MetaCommand::SetAlias { session: sid(&ns(0xa03)), alias: Some("Mobile copy".into()) });
    assert!(version(&rt) > before, "a copy's chip took its new name");
    let renamed = version(&rt);
    send(&mut rt, MetaCommand::ToggleBookmark { session: sid(&ns(0xa01)), message });
    assert!(version(&rt) > renamed, "a turn here took a bookmark");
}

#[test]
fn a_replys_time_and_a_peers_draw_in_tabular_numerals() {
    let peer = |uuid: &str| {
        let kind = PeerKind::Teammate;
        turn(uuid, TurnKind::PeerMessage { kind, from: "greeter".into(), color: None, tag: None, text: "Hi.".into() })
    };
    // A minute apart, so the drawn times run through every last digit.
    let mut turns = Vec::new();
    for i in 0..10 {
        for mut t in [reply(&format!("r{i}"), "Done."), peer(&format!("p{i}"))] {
            t.at_ms = t.at_ms.map(|ms| ms + i64::from(i) * MINUTE_MS);
            turns.push(t);
        }
    }
    let (_, rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    for kind in ["turn:r", "turn:p"] {
        let widths: Vec<(String, f32)> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some("time") && e.path.contains(&format!("/{kind}")))
            .map(|e| (e.text.unwrap_or_default(), e.text_size.map_or(0.0, |[w, _]| w)))
            .collect();
        let digits: std::collections::BTreeSet<char> = widths.iter().filter_map(|(t, _)| t.chars().nth(4)).collect();
        assert!(digits.len() >= 5, "{kind}: the drawn times end in several digits: {widths:?}");
        assert!(widths.iter().all(|(_, w)| (w - widths[0].1).abs() < 0.01), "{kind}: one width for every time: {widths:?}");
    }
}

const MINUTE_MS: i64 = 60_000;

#[test]
fn a_reasoning_lines_chevron_starts_where_the_replys_text_does_and_its_mark_follows_the_slot() {
    let blocks = vec![Block::Thinking { text: "Checking the cache.".into(), summarized: true }, Block::Text { text: "Done.".into() }];
    let turns = vec![user("u1", "Go."), turn("a1", TurnKind::Assistant { model: None, effort: None, blocks })];
    let (_backend, rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    let x = |child: &str| rect_in(&rt, "turn:a1", child)[0];
    let text = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Done.") && e.path.contains("/turn:a1/"));
    let Some(text) = text else { panic!("no reply text") };
    let slot = rect_in(&rt, "turn:a1", "chevron")[2];
    assert!((x("chevron") - text.rect[0]).abs() < 0.5, "▸ at {} under the text at {}", x("chevron"), text.rect[0]);
    assert!((x("therefore") - (x("chevron") + slot)).abs() < 0.5, "∴ right after the ▸'s slot");
    assert!(x("thinking") < x("chevron"), "the row's hover fill bleeds left of the ▸");
}
