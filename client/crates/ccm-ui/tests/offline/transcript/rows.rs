//! The rows on the page: the mode decides which draw, and the chat's sides: a prompt's bubble at the column's right,
//! no wider than three quarters of it, and a reply full width at the left under its model and time, its ∴ line drawing
//! one line of its summary; and the virtual list's version, which moves only with the rows.

use ccm_core::Command;
use ccm_domain::backend::meta::MetaCommand;
use ccm_domain::backend::transcript::TurnKind;

use super::{drawn_rows, long, opened, texts_under};
use crate::support::{Seed, click, menu_item, prompt, reading_column, rect, rect_in, reply, settle};

fn mode(rt: &mut rune::Runtime<ccm_ui::WindowShell>, name: &str) {
    click(rt, "header-mode");
    let item = menu_item(rt, name);
    click(rt, &item);
    settle(rt);
}

/// `claude-subagent-badges`: the subagent's task notification, which Conversation leaves out.
#[test]
fn switching_the_mode_redraws_the_rows_it_keeps() {
    let mut app = opened(Seed::new(), "claude-subagent-badges");
    let rt = &mut app.rt;
    let count = |rt: &rune::Runtime<ccm_ui::WindowShell>| rt.state.session().transcript_view().rows().len();
    let notes = |rt: &rune::Runtime<ccm_ui::WindowShell>| {
        let tv = rt.state.session().transcript_view();
        tv.rows().iter().filter(|r| matches!(tv.turns()[r.turn].kind, TurnKind::TaskNotification { .. })).count()
    };
    let (all, shown) = (count(rt), notes(rt));
    assert!(shown > 0, "Default shows the task notification");
    mode(rt, "Conversation");
    assert_eq!(rt.state.session().mode().id, "conversation");
    assert!(count(rt) < all && notes(rt) == 0, "Conversation drops the task notification");
    assert!(!drawn_rows(rt).is_empty(), "and still draws the rest");
    mode(rt, "Default");
    assert_eq!(count(rt), all);
}

#[test]
fn a_prompt_sits_right_in_a_bubble_and_a_reply_runs_full_width_at_the_left() {
    // `rich.jsonl`'s "Run the tests" is a short prompt; `torture-formatting`'s first asks for its whole Markdown.
    let app = opened(Seed::new(), "rich");
    let rt = &app.rt;
    let [cx, _, cw, _] = reading_column(rt);
    let column_right = cx + cw;
    let short = format!("turn:{}", prompt("rich", 0));
    let [bx, _, bw, _] = rect_in(rt, &short, "bubble");
    assert!((bx + bw - column_right).abs() < 1.0, "the short bubble's right edge is the column's: {} vs {column_right}", bx + bw);
    assert!(bw < cw * 0.3, "it shrinks to its text: {bw}");
    let reply_row = format!("turn:{}", reply("rich", 0));
    let [rx, _, rw, _] = rect(rt, &reply_row);
    assert!((rx - cx).abs() < 1.0 && (rw - cw).abs() < 1.0, "the reply spans the column");
    let [mx, ..] = rect_in(rt, &reply_row, "model");
    assert!(mx > cx, "its head is indented");
    let says = texts_under(rt, &reply_row);
    assert_eq!(says.first().map(String::as_str), Some("Opus 5.5"), "model first: {says:?}");

    let mut app = opened(Seed::new(), "torture-formatting");
    let long_prompt = format!("turn:{}", prompt("torture-formatting", 0));
    crate::support::reveal_turn(&mut app.rt, &long_prompt);
    let rt = &app.rt;
    let [cx, _, cw, _] = reading_column(rt);
    let [lx, _, lw, _] = rect_in(rt, &long_prompt, "bubble");
    assert!((lx + lw - (cx + cw)).abs() < 1.0);
    assert!(lw <= cw * 0.75 + 0.5 && lw > cw * 0.7, "a long prompt wraps at three quarters of the column: {lw} of {cw}");
}

#[test]
fn a_collapsed_reasoning_line_draws_one_line_of_its_summary() {
    let app = opened(Seed::new(), "claude-reasoning");
    let thinking = app.rt.state.session().transcript_view().turns().iter().find_map(|t| match &t.kind {
        TurnKind::Assistant { blocks, .. }
            if blocks.iter().any(|b| matches!(b, ccm_domain::backend::transcript::Block::Thinking { .. })) =>
        {
            Some(format!("turn:{}", t.uuid))
        }
        _ => None,
    });
    let Some(row) = thinking else { panic!("no reasoning") };
    let inside = format!("/{row}/");
    let drawn: Vec<String> =
        app.rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&inside)).filter_map(|e| e.text).collect();
    let drawn = drawn.join("\n");
    assert!(drawn.contains("I'm working through the riddle"), "the summary's first line: {drawn}");
    let summary = drawn.lines().find(|l| l.contains("I'm working through the riddle")).unwrap_or_default();
    assert!(!summary.contains('\n') && drawn.lines().filter(|l| l.contains("riddle")).count() == 1, "one line of it while shut: {drawn}");
}

#[test]
fn the_rows_version_moves_only_when_the_open_sessions_rows_change() {
    let mut app = long();
    let (other, here) = (app.sid("inbox/login"), app.sid("long"));
    let rt = &mut app.rt;
    let version = |rt: &rune::Runtime<ccm_ui::WindowShell>| rt.state.session().transcript_view().version();
    let Some(message) = rt.state.session().transcript().and_then(|t| t.turns.iter().find(|t| !t.uuid.is_empty())).map(|t| t.uuid.clone())
    else {
        panic!("a turn with a uuid")
    };
    let before = version(rt);
    for meta in [
        MetaCommand::ToggleBookmark { session: other.clone(), message: "elsewhere".into() },
        MetaCommand::SetNote { session: other.clone(), note: Some("Not drawn here.".into()) },
        MetaCommand::SetAlias { session: other, alias: Some("Not drawn here either".into()) },
    ] {
        rt.state.shared().send(Command::Meta(meta));
    }
    app.pump_until("the other session's alias", |rt| {
        rt.state.session().data().meta.sessions.values().any(|m| m.alias.as_deref() == Some("Not drawn here either"))
    });
    assert_eq!(version(&app.rt), before, "another session's bookmark, note and alias change nothing drawn here");
    app.rt.state.shared().send(Command::Meta(MetaCommand::ToggleBookmark { session: here, message }));
    app.pump_until("a turn here taking a bookmark", |rt| version(rt) > before);
}

/// The generated session's replies, read up through a few screens so their drawn times run through several digits.
#[test]
fn a_replys_time_draws_in_tabular_numerals() {
    let mut app = long();
    let replies: std::collections::BTreeSet<String> = app
        .rt
        .state
        .session()
        .transcript_view()
        .turns()
        .iter()
        .filter(|t| matches!(t.kind, TurnKind::Assistant { .. }))
        .map(|t| format!("/turn:{}/", t.uuid))
        .collect();
    let mut widths: Vec<(String, f32)> = Vec::new();
    for _ in 0..12 {
        let times = app.rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some("time"));
        let mine = times.filter(|e| replies.iter().any(|r| e.path.contains(r.as_str())));
        widths.extend(mine.map(|e| (e.text.unwrap_or_default(), e.text_size.map_or(0.0, |[w, _]| w))));
        super::wheel(&mut app.rt, 3000.0);
    }
    let texts: std::collections::BTreeSet<&String> = widths.iter().map(|(t, _)| t).collect();
    assert!(texts.len() >= 3, "the drawn times differ: {texts:?}");
    // AM and PM differ in their letters, not their digits: one width a suffix.
    for suffix in ["AM", "PM"] {
        let same: Vec<&(String, f32)> = widths.iter().filter(|(t, _)| t.ends_with(suffix)).collect();
        assert!(same.iter().all(|(_, w)| (w - same[0].1).abs() < 0.01), "one width for every {suffix} time: {same:?}");
    }
}

#[test]
fn a_reasoning_lines_chevron_starts_where_the_replys_text_does_and_its_mark_follows_the_slot() {
    let app = opened(Seed::new(), "claude-reasoning");
    let rt = &app.rt;
    let row = rt.state.session().transcript_view().rows().iter().find(|r| {
        let all = rt.elements();
        all.iter().any(|e| e.key.as_deref() == Some("chevron") && e.path.contains(&format!("/{}/", r.key)))
    });
    let Some(row) = row.map(|r| r.key.clone()) else { panic!("no reasoning line drawn") };
    let x = |child: &str| rect_in(rt, &row, child)[0];
    let text = rt.elements().into_iter().find(|e| e.path.contains(&format!("/{row}/")) && e.path.contains("/text/") && e.text.is_some());
    let Some(text) = text else { panic!("no reply text") };
    let slot = rect_in(rt, &row, "chevron")[2];
    assert!((x("chevron") - text.rect[0]).abs() < 0.5, "▸ at {} under the text at {}", x("chevron"), text.rect[0]);
    assert!((x("therefore") - (x("chevron") + slot)).abs() < 0.5, "∴ right after the ▸'s slot");
    assert!(x("thinking") < x("chevron"), "the row's hover fill bleeds left of the ▸");
}
