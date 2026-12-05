//! A session row's anatomy: its name (alias, title, latest prompt), the prompt line only when it says something new,
//! tags (three, then "+N"), the note mark, lineage badges, the status dot and unread, the time since its last turn and
//! its context size and git branch; right-to-left titles inside left-to-right rows; and a long list mounting only what shows.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::SESSION_IDS;
use ccm_domain::backend::meta::SessionMeta;

use crate::support::{click, data, elements, fresh_replies, newer_turns, paints_in, rect_in, runtime, runtime_on, second_window, sid};

fn row(id: &str) -> String {
    format!("session:{id}")
}

/// A scenario session's id from its number.
pub fn ns(n: u32) -> String {
    format!("{n:08x}-5e55-4000-8000-{n:012x}")
}

#[test]
fn rows_go_by_alias_then_title_then_prompt_and_show_the_prompt_only_when_it_differs() {
    let mut idle = data("idle");
    idle.rows[1].title.clear();
    let rt = runtime_on(Arc::new(FakeBackend::from_data(idle)));
    let tree = elements(&rt);
    assert_eq!(tree.text_in(&row(SESSION_IDS[2]), "title"), Some("Discovery cache profile"), "the alias");
    assert_eq!(tree.text_in(&row(SESSION_IDS[2]), "prompt"), Some("Profile discovery."));
    assert_eq!(tree.text_in(&row(SESSION_IDS[0]), "title"), Some("Fix the flaky login test"), "the title");
    assert_eq!(tree.text_in(&row(SESSION_IDS[1]), "title"), Some("Add a dark mode toggle."), "the prompt names an untitled one");
    assert_eq!(tree.text_in(&row(SESSION_IDS[1]), "prompt"), None, "and is not said twice");
    assert_eq!(tree.text_in(&row(SESSION_IDS[0]), "updated"), Some("1h"), "the fake's clock is an hour past its newest turn");
    assert_eq!(tree.text_in(&row(SESSION_IDS[0]), "tokens"), Some("2k tok"), "floored as Tauri's compactTokens");
    assert_eq!(tree.text_in(&row(SESSION_IDS[0]), "project"), Some("web-app"), "the project heads the row");
}

#[test]
fn rows_carry_three_tag_chips_then_a_count_archived_ones_included_and_the_note_mark() {
    let rt = runtime("inbox");
    let tree = elements(&rt);
    let tagged = row(&ns(0x10b));
    let chips: Vec<&str> = tree.texts_under(&tagged).into_iter().filter(|t| ["bug", "q3", "feature"].contains(t)).collect();
    assert_eq!(chips, ["bug", "q3"], "the first three tags, the archived q3 among them");
    assert_eq!(tree.text_in(&tagged, "more-tags"), Some("+1"));
    let long = rect_in(&rt, &tagged, "tag:needs-a-long-investigation-before-the-release");
    let more = rect_in(&rt, &tagged, "more-tags");
    assert!(long[0] + long[2] <= more[0], "a long tag truncates inside its pill, before the count: {long:?} {more:?}");
    assert_eq!(tree.label_in(&row(&ns(0x104)), "note"), Some("Has a note"));
    assert_eq!(tree.label_in(&row(&ns(0x101)), "note"), None);
}

/// `SessionRow.tsx`'s third line: `compactTokens`, then the branch in the accent at `opacity-70`.
#[test]
fn the_git_branch_follows_the_context_size_in_the_soft_accent_and_only_when_known() {
    let mut idle = data("idle");
    idle.rows[1].git_branch = None;
    let rt = runtime_on(Arc::new(FakeBackend::from_data(idle)));
    let (on, off) = (row(SESSION_IDS[0]), row(SESSION_IDS[1]));
    let tree = elements(&rt);
    assert_eq!(tree.text_in(&on, "branch"), Some("main"));
    assert_eq!(tree.text_in(&off, "branch"), None, "no branch, no text");
    let [kx, ky, kw, kh] = rect_in(&rt, &on, "tokens");
    let [bx, by, _, bh] = rect_in(&rt, &on, "branch");
    assert!(bx >= kx + kw, "after the context size: {kx}+{kw} then {bx}");
    assert!((ky + kh / 2.0 - (by + bh / 2.0)).abs() < 1.0, "on its line: {ky}+{kh} and {by}+{bh}");
    let p = ccm_ui::tokens::palette(true);
    let color = found_in(&rt, &on, "branch").text_color;
    assert_eq!(color, Some(p.accent_soft), "the accent at 70%");
}

/// The narrowest sidebar cuts a long branch with an ellipsis inside the row's padding; the context size before it and
/// the note mark after it stay whole.
#[test]
fn a_long_branch_gives_way_inside_the_narrowest_row() {
    let mut idle = data("idle");
    idle.settings.ui.sidebar_width = ccm_ui::tokens::layout::SIDEBAR_MIN;
    idle.rows[0].git_branch = Some("feature/rewrite-the-session-list-filters-and-their-menus".into());
    idle.meta.sessions.insert(SESSION_IDS[0].into(), SessionMeta { note: Some("Check CI.".into()), ..SessionMeta::default() });
    let rt = runtime_on(Arc::new(FakeBackend::from_data(idle)));
    let key = row(SESSION_IDS[0]);
    let t = ccm_ui::tokens::theme(rt.state.config(), true);
    let [rx, _, rw, _] = crate::support::rect(&rt, &key);
    let branch = found_in(&rt, &key, "branch");
    assert!(branch.text_cut, "the branch ends in an ellipsis: {:?}", branch.rect);
    let [nx, _, nw, _] = rect_in(&rt, &key, "note");
    assert!(branch.rect[0] + branch.rect[2] <= nx, "the branch stops before the note: {:?} {nx}", branch.rect);
    assert!(nx + nw <= rx + rw - t.space.md + 0.5, "the note keeps inside `pr-3`: {nx}+{nw} in {rx}+{rw}");
    let tokens = found_in(&rt, &key, "tokens");
    assert!(tokens.rect[0] + tokens.rect[2] <= branch.rect[0], "{:?} {:?}", tokens.rect, branch.rect);
}

fn found_in(rt: &rune::Runtime<ccm_ui::State>, scope: &str, key: &str) -> rune::ElementInfo {
    let inside = format!("/{scope}/");
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&inside) && e.key.as_deref() == Some(key));
    found.unwrap_or_else(|| panic!("no {key:?} under {scope:?}"))
}

#[test]
fn lineage_badges_name_the_parent_as_its_row_does_and_count_its_forks() {
    let mut family = data("lineage-family");
    family.meta.sessions.insert(ns(0xc01), SessionMeta { alias: Some("Storage, aliased".into()), ..SessionMeta::default() });
    let rt = runtime_on(Arc::new(FakeBackend::from_data(family)));
    let tree = elements(&rt);
    assert_eq!(tree.text_in(&row(&ns(0xc01)), "forks"), Some("3"));
    assert_eq!(tree.label_in(&row(&ns(0xc01)), "forks"), Some("3 forks or copies"));
    assert_eq!(tree.text_in(&row(&ns(0xc01)), "from"), None, "the root comes from nowhere");
    assert_eq!(tree.text_in(&row(&ns(0xc02)), "from"), Some("from Storage, aliased"), "a fork, by the parent's alias");
    assert_eq!(tree.text_in(&row(&ns(0xc02)), "forks"), Some("1"));
    assert_eq!(tree.text_in(&row(&ns(0xc04)), "from"), Some("from Storage, aliased"), "a copy");
    assert_eq!(tree.text_in(&row(&ns(0xc06)), "from"), Some("from Mobile storage"));
    assert_eq!(tree.text_in(&row(&ns(0xc07)), "from"), Some("from Loop B"), "a cycle still names each parent");
    assert_eq!(tree.text_in(&row(&ns(0xc08)), "from"), Some("from Loop A"));
}

#[test]
fn status_dots_follow_what_each_host_is_doing() {
    let status = |scenario: &str, id: &str| {
        let rt = runtime(scenario);
        elements(&rt).label_in(&row(id), "status").map(str::to_owned)
    };
    assert_eq!(status("busy", SESSION_IDS[0]).as_deref(), Some("running"));
    assert_eq!(status("claude-streaming", &ns(0x201)).as_deref(), Some("running"));
    assert_eq!(status("claude-question", &ns(0x501)).as_deref(), Some("waiting for you"));
    assert_eq!(status("claude-streaming", &ns(0x202)).as_deref(), Some("idle"), "a reply there at launch reads as read");
    let backend = Arc::new(FakeBackend::scenario("claude-streaming").unwrap_or_else(|| panic!("scenario")));
    let mut rt = runtime_on(Arc::clone(&backend));
    newer_turns(&mut rt, &backend, &[sid(&ns(0x202))]);
    assert_eq!(elements(&rt).label_in(&row(&ns(0x202)), "status"), Some("unread"), "a reply nobody has seen since it landed");
}

#[test]
fn status_dots_run_green_wait_amber_and_read_unread_in_the_accent_and_none_loops() {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    let mut rt = runtime_on(Arc::clone(&backend));
    fresh_replies(&mut rt, &backend);
    let p = ccm_ui::tokens::palette(true);
    let dots = |rt: &rune::Runtime<ccm_ui::State>| {
        let all = rt.elements();
        all.iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some("status") && e.path.contains("/session:"))
            .map(|e| (e.label.clone().unwrap_or_default(), e.fill, e.loop_phase.is_some(), e.opacity))
            .collect::<Vec<_>>()
    };
    let before = dots(&rt);
    for (status, color) in [("running", p.working), ("waiting for you", p.warning), ("unread", p.accent)] {
        let found: Vec<_> = before.iter().filter(|d| d.0 == status).collect();
        assert!(!found.is_empty(), "a {status} dot");
        assert!(found.iter().all(|d| d.1 == color && !d.2 && d.3 == 1.0), "{status}: {found:?}");
    }
}

#[test]
fn an_unread_row_is_bold_until_a_window_shows_it_and_a_newer_turn_makes_it_unread_again() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let (_, mut other) = second_window(&rt, None);
    let target = row(SESSION_IDS[1]);
    let weight = |rt: &rune::Runtime<ccm_ui::State>| {
        rt.elements()
            .into_iter()
            .find(|e| e.path.ends_with("/title") && e.path.contains(&target))
            .and_then(|e| e.text_style)
            .map(|s| s.weight)
    };
    let regular = weight(&rt);
    newer_turns(&mut rt, &backend, &[sid(SESSION_IDS[1])]);
    other.frame(0.0);
    let bold = weight(&rt);
    assert_ne!(bold, regular, "bold while unread");
    assert_eq!(elements(&rt).label_in(&target, "status"), Some("unread"));
    assert_eq!(elements(&other).label_in(&target, "status"), Some("unread"), "in every window");
    click(&mut rt, &target);
    rt.frame(0.0);
    other.frame(0.0);
    for window in [&rt, &other] {
        assert_eq!(elements(window).label_in(&target, "status"), Some("idle"), "read in every window");
    }
    assert_ne!(weight(&rt), bold, "no longer bold");
    click(&mut rt, &row(SESSION_IDS[0]));
    newer_turns(&mut rt, &backend, &[sid(SESSION_IDS[1])]);
    assert_eq!(elements(&rt).label_in(&target, "status"), Some("unread"), "a turn nobody has seen");
    assert_eq!(rt.state.active_id(), Some(&sid(SESSION_IDS[0])));
}

#[test]
fn a_right_to_left_title_lays_out_inside_the_rows_left_to_right_chrome() {
    let rt = runtime("inbox");
    let hebrew = row(&ns(0x108));
    assert_eq!(elements(&rt).text_in(&hebrew, "title"), Some("תיקון קישורים שבורים"));
    let [dot, provider, project, updated, title] = ["status", "provider", "project", "updated", "title"].map(|k| rect_in(&rt, &hebrew, k));
    assert!(dot[0] < provider[0] && provider[0] < project[0], "dot, mark, then project from the left: {dot:?} {provider:?} {project:?}");
    assert!(project[0] + project[2] <= updated[0], "the time stays at the right: {project:?} {updated:?}");
    assert!((title[0] - provider[0]).abs() < 1.0, "the title starts under the mark, not mirrored right: {provider:?} {title:?}");
    assert!(title[1] >= provider[1] + provider[3], "on the line under it: {provider:?} {title:?}");
    let [marker_line, prompt] = ["prompt-line", "prompt"].map(|k| rect_in(&rt, &hebrew, k));
    assert!((marker_line[0] - title[0]).abs() < 1.0 && marker_line[1] >= title[1] + title[3], "the prompt under the title");
    assert!((prompt[0] - marker_line[0]) < provider[2] * 2.0, "the prompt follows its marker: {marker_line:?} {prompt:?}");
}

#[test]
fn the_open_row_draws_the_accent_edge_and_every_row_ends_on_a_hairline() {
    let mut rt = runtime("idle");
    let p = ccm_ui::tokens::palette(true);
    click(&mut rt, &row(SESSION_IDS[1]));
    let open = row(SESSION_IDS[1]);
    let [ox, _, _, oh] = crate::support::rect(&rt, &open);
    let edges: Vec<[f32; 4]> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains(&format!("/{open}/")) && e.fill == p.accent && e.rect[3] > oh / 2.0)
        .map(|e| e.rect)
        .collect();
    assert!(
        edges.iter().any(|r| (r[0] - ox).abs() < 1.0 && r[2] <= ccm_ui::tokens::size::ROW_RAIL),
        "an accent edge at its left: {edges:?}"
    );
    for id in SESSION_IDS {
        let [_, y, w, h] = crate::support::rect(&rt, &row(id));
        let rule = rt.elements().into_iter().any(|e| {
            e.path.contains(&format!("/session:{id}/"))
                && e.fill == p.border
                && (e.rect[1] + e.rect[3] - (y + h)).abs() < 1.0
                && e.rect[2] >= w - 1.0
        });
        assert!(rule, "{id} ends on a hairline in the border colour");
    }
    assert!(paints_in(&rt, &open, p.selection), "the open row is tinted with the accent");
}

#[test]
fn a_long_list_mounts_only_the_rows_that_show() {
    let mut many = data("idle");
    let template = many.rows[0].clone();
    many.rows = (0..200)
        .map(|n| {
            let mut r = template.clone();
            r.id = sid(&format!("v{n:04}"));
            r.title = format!("Generated session {n}");
            r.last_event_ms = r.last_event_ms.map(|t| t - i64::from(n) * 60_000);
            r
        })
        .collect();
    let mut rt = runtime_on(Arc::new(FakeBackend::from_data(many)));
    assert_eq!(rt.state.visible_len(), 200);
    let mounted = |rt: &rune::Runtime<ccm_ui::State>| elements(rt).session_rows();
    let first = mounted(&rt);
    // The viewport and the virtual list's overscan on each side: well under a third of the list.
    assert!(first.len() < 60, "{} rows mounted of 200", first.len());
    assert_eq!(first.first().map(String::as_str), Some("v0000"));
    let Some((x, y)) = rt.find("session-rows") else { panic!("no list") };
    for _ in 0..20 {
        rt.wheel(x, y, -400.0);
        rt.frame(0.1);
    }
    for _ in 0..10 {
        rt.frame(1.0);
    }
    let later = mounted(&rt);
    assert!(later.len() < 60 && !later.contains(&"v0000".to_owned()), "{} rows mounted: {later:?}", later.len());
    assert!(later.iter().any(|id| id.as_str() > "v0050"), "{later:?}");
}

/// `SessionRow.tsx`'s rhythm: the lines padded `pl-4` past the rail (the status gutter), `pr-3` and `py-2`, the name
/// `mt-0.5` under the head; the ⋯ pinned `pr-1.5` over the row's right edge, hidden until the row is hovered, so the
/// time runs to the row's own padding rather than stopping short of a button that takes its width.
#[test]
fn a_rows_lines_keep_tauris_padding_and_the_hover_more_button_takes_no_width() {
    let mut rt = runtime("inbox");
    let id = rt.state.rows()[0].id.clone();
    let key = row(id.as_str());
    let t = ccm_ui::tokens::theme(rt.state.config(), true);
    let [rx, ry, rw, _] = crate::support::rect(&rt, &key);
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let [ux, uy, uw, _] = rect_in(&rt, &key, "updated");
    assert!(near(ux + uw, rx + rw - t.space.md), "the time ends `pr-3` from the row's edge: {} in {rx}+{rw}", ux + uw);
    let [tx, ..] = rect_in(&rt, &key, "title");
    assert!(near(tx, rx + ccm_ui::tokens::size::ROW_RAIL + t.space.lg), "the name starts `pl-4` past the rail: {tx}");
    assert!(near(uy, ry + t.space.sm), "the head starts `py-2` down: {uy} in a row at {ry}");
    let more = |rt: &rune::Runtime<ccm_ui::State>| {
        let found = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(&format!("more:{id}")));
        found.map(|e| (e.rect, e.opacity)).unwrap_or_else(|| panic!("no ⋯"))
    };
    let ([mx, _, mw, _], hidden) = more(&rt);
    assert!(near(mx + mw, rx + rw - t.space.xs - t.space.xxs), "the ⋯ sits `pr-1.5` from the row's edge: {}", mx + mw);
    assert_eq!(hidden, 0.0, "the ⋯ hides at rest");
    let Some((x, y)) = rt.find(&key) else { panic!("no {key}") };
    rt.pointer_move(x, y);
    rt.frame(0.0);
    assert_eq!(more(&rt).1, 1.0, "hovering the row shows its ⋯ at once");
}
