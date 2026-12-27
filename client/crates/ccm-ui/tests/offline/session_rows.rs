//! A session row's anatomy: its name (alias, title, latest prompt), the prompt line only when it says something new,
//! tags (three, then "+N"), the note mark, lineage badges (the origin opening its parent), the status dot and unread, the time since its last turn and
//! its model and effort and context size, the git branch left to Session Details; right-to-left titles inside left-to-right rows; and a long list mounting only what shows.

use std::path::Path;

use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::backend::settings::{Config, FONT_SIZE_RANGE};
use ccm_ui::State;
use rune::Runtime;

use crate::support::{
    Ids, LONG_TAG, Replay, Seed, TALL, TestApp, click, cmd, elements, every_status, frames, inbox, paints_in, press, rect_in, reveal,
    settle, type_text,
};
use crate::test_app::session_file;

#[test]
fn rows_go_by_alias_then_title_and_show_the_prompt_only_when_it_differs() {
    let app = inbox().start();
    let tree = elements(&app.rt);
    let (tokens, login) = (app.row("inbox/tokens"), app.row("inbox/login"));
    assert_eq!(tree.text_in(&tokens, "title"), Some("Tokens"), "the alias");
    assert_eq!(tree.text_in(&tokens, "prompt"), Some(app.listed("inbox/tokens").title.as_str()), "and the latest prompt under it");
    assert_eq!(tree.text_in(&login, "title"), Some(app.listed("inbox/login").title.as_str()), "the CLI's title");
    assert_eq!(tree.text_in(&login, "prompt"), None, "which is its prompt, so it is not said twice");
    assert_eq!(tree.text_in(&login, "updated"), Some("12h"), "the backend's clock is past midnight, the turn the noon before");
    let tokens_text = tree.text_in(&login, "tokens").unwrap_or_default();
    assert!(tokens_text.ends_with("k tok"), "floored to whole thousands: {tokens_text}");
    assert_eq!(tree.text_in(&login, "project"), Some("web-app"), "the project heads the row");
}

#[test]
fn rows_carry_three_tag_chips_then_a_count_archived_ones_included_and_the_note_mark() {
    let app = inbox().size(TALL).start();
    let tree = elements(&app.rt);
    let tagged = app.row("inbox/long-names");
    let chips: Vec<&str> = tree.texts_under(&tagged).into_iter().filter(|t| ["bug", "q3", "feature"].contains(t)).collect();
    assert_eq!(chips, ["bug", "q3"], "the first three tags, the archived q3 among them");
    assert_eq!(tree.text_in(&tagged, "more-tags"), Some("+1"));
    let long = rect_in(&app.rt, &tagged, &format!("tag:{LONG_TAG}"));
    let more = rect_in(&app.rt, &tagged, "more-tags");
    assert!(long[0] + long[2] <= more[0], "a long tag truncates inside its pill, before the count: {long:?} {more:?}");
    assert_eq!(tree.label_in(&app.row("inbox/discovery"), "note"), Some("Has a note"));
    assert_eq!(tree.label_in(&app.row("inbox/login"), "note"), None);
}

/// A row's third line opens on the model and effort it last ran on, muted, as the composer's chip names them from each
/// provider's cached list; a session whose files name no model shows none.
#[test]
fn the_model_and_effort_open_the_facts_line_named_as_the_chip_names_them() {
    let mut app = crate::chat::start_tabs::three_cached().with_codex().size(TALL).start();
    app.pump_until("every provider's models", |rt| rt.state.data().infos.len() == 3);
    let tree = elements(&app.rt);
    let model = |name: &str| tree.text_in(&app.row(name), "model").map(str::to_owned);
    assert_eq!(model("inbox/login").as_deref(), Some("Haiku 5.5 · medium"), "a model the list lacks, read as a name");
    assert_eq!(model("codex-mixed").as_deref(), Some("GPT-6.2-Sol · xhigh"), "Codex's label; its last turn's level");
    assert_eq!(model("rich").as_deref(), Some("Opus 5.5"), "a reply that recorded no effort");
    assert_eq!(model("agy-tool-cards"), None, "steps only the database holds name no model");
    let on = app.row("inbox/login");
    let [mx, my, mw, mh] = rect_in(&app.rt, &on, "model");
    let [kx, ky, kw, kh] = rect_in(&app.rt, &on, "tokens");
    let [ux, _, uw, _] = rect_in(&app.rt, &on, "updated");
    assert!(mx + mw <= kx, "before the context size: {mx}+{mw} then {kx}");
    assert!((my + mh / 2.0 - (ky + kh / 2.0)).abs() < 1.0, "on its line: {my}+{mh} and {ky}+{kh}");
    assert!((kx + kw - (ux + uw)).abs() < 1.0, "context size aligns to the right edge under the timestamp: {kx}+{kw} vs {ux}+{uw}");
    assert_eq!(found_in(&app.rt, &on, "model").text_color, Some(ccm_ui::tokens::palette(true).muted));
}

/// The branch is a Session Details fact: a row whose session ran on one draws no branch beside its context size.
#[test]
fn a_row_leaves_the_git_branch_to_session_details() {
    let app = Seed::new().size(TALL).start();
    assert_eq!(app.listed("inbox/login").git_branch.as_deref(), Some("main"), "the seed's session ran on a branch");
    let on = app.row("inbox/login");
    let tree = elements(&app.rt);
    assert!(tree.text_in(&on, "tokens").is_some(), "the facts line is drawn");
    assert_eq!(tree.text_in(&on, "branch"), None, "but names no branch");
    assert!(!tree.texts_under(&on).contains(&"main"), "nor shows it under another key: {:?}", tree.texts_under(&on));
}

/// The narrowest sidebar keeps the model beside the fork count, the note and the right-aligned context size up to 16pt,
/// giving way before them, and drops it at the largest; the rest stays whole inside `pr-3`.
#[test]
fn the_model_keeps_the_narrowest_row_beside_every_other_fact() {
    for (font_size, shown) in [(Config::default().typography.font_size, true), (16, true), (FONT_SIZE_RANGE.1, false)] {
        let app = Seed::new()
            .copy(fork_long_names)
            .settings(move |c| {
                c.ui.sidebar_width = ccm_ui::tokens::layout::SIDEBAR_MIN;
                c.typography.font_size = font_size;
            })
            .meta(|m, ids| {
                m.sessions
                    .insert(ids["inbox/long-names"].clone(), SessionMeta { note: Some("Check CI.".into()), ..SessionMeta::default() });
            })
            .start();
        let key = app.row("inbox/long-names");
        let rt = &app.rt;
        let t = ccm_ui::tokens::theme(rt.state.config(), true);
        assert_eq!(t.row_model(ccm_ui::tokens::layout::SIDEBAR_MIN as f32, true, true, 0), shown, "{font_size}pt: the theme's budget");
        let [rx, _, rw, _] = crate::support::rect(rt, &key);
        let [ux, _, uw, _] = rect_in(rt, &key, "updated");
        let [nx, _, nw, _] = rect_in(rt, &key, "note");
        let (tokens, forks) = (found_in(rt, &key, "tokens"), found_in(rt, &key, "forks"));
        assert!(!tokens.text_cut && !forks.text_cut, "{font_size}pt: {:?} {:?}", tokens.rect, forks.rect);
        assert!(
            tokens.rect[0] + tokens.rect[2] <= rx + rw - t.space.md + 0.5,
            "{font_size}pt: tokens keep inside `pr-3`: {:?} in {rx}+{rw}",
            tokens.rect
        );
        assert!(
            (tokens.rect[0] + tokens.rect[2] - (ux + uw)).abs() < 1.0,
            "{font_size}pt: tokens align under updated: {:?} vs {ux}+{uw}",
            tokens.rect
        );
        assert!(forks.rect[0] + forks.rect[2] <= nx && nx + nw <= tokens.rect[0], "{font_size}pt: forks -> note -> tokens order");
        let model =
            rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&format!("/{key}/")) && e.key.as_deref() == Some("model"));
        assert_eq!(model.is_some(), shown, "{font_size}pt: the model shows only with room for every floor");
        if let Some(model) = model {
            assert!(model.rect[0] >= rx && model.rect[0] + model.rect[2] <= forks.rect[0], "{:?} {:?}", model.rect, forks.rect);
        }
    }
}

/// `inbox/long-names` forked once: its first prompt's line under a new id, stamped as a fork names its parent.
fn fork_long_names(root: &Path, ids: &mut Ids) {
    const CHILD: &str = "6f0c1e2a-0b7c-4d4e-9c39-1f0e5b2a7d11";
    let parent = ids["inbox/long-names"].clone();
    let file = session_file(root, &parent);
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let first = text.lines().find(|l| l.contains(r#""type":"user""#)).unwrap_or_else(|| panic!("no prompt in {}", file.display()));
    let mut line: serde_json::Value = serde_json::from_str(first).unwrap_or_else(|e| panic!("{e}"));
    line["sessionId"] = CHILD.into();
    line["forkedFrom"] = serde_json::json!({ "sessionId": parent, "messageUuid": line["uuid"] });
    let to = file.with_file_name(format!("{CHILD}.jsonl"));
    std::fs::write(&to, format!("{line}\n")).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    ids.insert("inbox/long-names-fork".into(), CHILD.into());
}

fn found_in(rt: &Runtime<State>, scope: &str, key: &str) -> rune::ElementInfo {
    let inside = format!("/{scope}/");
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&inside) && e.key.as_deref() == Some(key));
    found.unwrap_or_else(|| panic!("no {key:?} under {scope:?}"))
}

/// The captured family: root forked twice (fork-a, fork-b), fork-a forked once more (fork-a-a).
#[test]
fn lineage_badges_name_the_parent_as_its_row_does_and_count_its_forks() {
    let app = Seed::new()
        .size(TALL)
        .meta(|m, ids| {
            let alias = SessionMeta { alias: Some("Lantern, aliased".into()), ..SessionMeta::default() };
            m.sessions.insert(ids["lineage-family/root"].clone(), alias);
        })
        .start();
    let tree = elements(&app.rt);
    let row = |n: &str| app.row(&format!("lineage-family/{n}"));
    let forks = tree.text_in(&row("root"), "forks").unwrap_or_default().to_owned();
    assert!(forks.parse::<u32>().is_ok_and(|n| n >= 2), "the root's two forks at least: {forks:?}");
    assert_eq!(tree.label_in(&row("root"), "forks").map(str::to_owned), Some(format!("{forks} forks or copies")));
    assert_eq!(tree.text_in(&row("root"), "from"), None, "the root comes from nowhere");
    assert_eq!(tree.text_in(&row("fork-a"), "from"), Some("from Lantern, aliased"), "a fork, by the parent's alias");
    assert_eq!(tree.text_in(&row("fork-b"), "from"), Some("from Lantern, aliased"));
    assert_eq!(tree.text_in(&row("fork-a"), "forks"), Some("1"));
    let fork_a = app.listed("lineage-family/fork-a").title;
    assert_eq!(tree.text_in(&row("fork-a-a"), "from").map(str::to_owned), Some(format!("from {fork_a}")), "a fork of a fork");
}

/// A press at the middle of `child` inside `scope`, past the double-click interval.
fn press_in(rt: &mut Runtime<State>, scope: &str, child: &str) {
    reveal(rt, scope);
    let [x, y, w, h] = rect_in(rt, scope, child);
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

/// The colour `child`'s text inside `scope` draws in.
fn text_color_in(rt: &Runtime<State>, scope: &str, key: &str) -> Option<rune::Color> {
    let all = rt.elements();
    let outer = all.iter().find(|e| e.key.as_deref() == Some(scope) && !e.exiting)?.path.clone();
    all.into_iter().find(|e| e.path.starts_with(&format!("{outer}/")) && e.key.as_deref() == Some(key) && !e.exiting)?.text_color
}

#[test]
fn the_origin_badge_opens_the_parent_and_lights_only_under_the_pointer() {
    let mut app = Seed::new().size(TALL).start();
    let (fork, root) = (app.row("lineage-family/fork-a"), app.sid("lineage-family/root"));
    let rt = &mut app.rt;
    let p = ccm_ui::tokens::palette(true);
    reveal(rt, &fork);
    assert_eq!(elements(rt).label_in(&fork, "origin"), Some("Forked from this session: open it"));
    let [x, y, ..] = rect_in(rt, &fork, "title");
    rt.pointer_move(x + 1.0, y + 1.0);
    settle(rt);
    assert_eq!(text_color_in(rt, &fork, "from"), Some(p.muted), "hovering the row leaves the badge at rest");
    let [x, y, w, h] = rect_in(rt, &fork, "origin");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(rt);
    assert_eq!(text_color_in(rt, &fork, "from"), Some(p.accent), "the badge under the pointer takes the accent");
    press_in(rt, &fork, "origin");
    assert_eq!(rt.state.active_id(), Some(&root), "the press opens the parent, not the forked row");
}

#[test]
fn an_origin_the_list_lacks_is_dimmed_and_a_press_on_it_opens_its_own_row() {
    let seed = Seed::new().size(TALL).copy(|dir, ids| {
        let root = crate::test_app::session_file(dir, &ids["lineage-family/root"]);
        std::fs::remove_file(&root).unwrap_or_else(|e| panic!("{}: {e}", root.display()));
    });
    let mut app = seed.start();
    let (fork, fork_id, root) = (app.row("lineage-family/fork-b"), app.sid("lineage-family/fork-b"), app.sid("lineage-family/root"));
    let rt = &mut app.rt;
    reveal(rt, &fork);
    assert_eq!(elements(rt).label_in(&fork, "origin").map(str::to_owned), Some(format!("Forked from {root} (not in list)")));
    press_in(rt, &fork, "origin");
    assert_eq!(rt.state.active_id(), Some(&fork_id), "nothing to open: the row's own press");
}

#[test]
fn status_dots_follow_what_each_host_is_doing() {
    let app = every_status(inbox().size(TALL));
    let tree = elements(&app.rt);
    let status = |name: &str| tree.label_in(&app.row(name), "status");
    assert_eq!(status("inbox/login"), Some("running"));
    assert_eq!(status("inbox/dark"), Some("waiting for you"));
    assert_eq!(status("inbox/notes"), Some("unread"), "a reply nobody has seen since it landed");
    assert_eq!(status("inbox/store"), Some("idle"), "a reply there at launch reads as read");
}

#[test]
fn status_dots_run_green_wait_amber_and_read_unread_in_the_accent_and_none_loops() {
    let app = every_status(inbox().size(TALL));
    let p = ccm_ui::tokens::palette(true);
    let all = app.rt.elements();
    let dots: Vec<_> = all
        .iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some("status") && e.path.contains("/session:"))
        .map(|e| (e.label.clone().unwrap_or_default(), e.fill, e.loop_phase.is_some(), e.opacity))
        .collect();
    for (status, color) in [("running", p.working), ("waiting for you", p.warning), ("unread", p.accent)] {
        let found: Vec<_> = dots.iter().filter(|d| d.0 == status).collect();
        assert!(!found.is_empty(), "a {status} dot");
        assert!(found.iter().all(|d| d.1 == color && !d.2 && d.3 == 1.0), "{status}: {found:?}");
    }
}

#[test]
fn an_unread_row_is_bold_until_a_window_shows_it_and_a_newer_turn_makes_it_unread_again() {
    let mut app = Seed::new().copied().size(TALL).start();
    let (_, mut other) = app.second_window(None);
    let target = app.row("inbox/dark");
    let weight = |rt: &Runtime<State>| {
        rt.elements()
            .into_iter()
            .find(|e| e.path.ends_with("/title") && e.path.contains(&target))
            .and_then(|e| e.text_style)
            .map(|s| s.weight)
    };
    let regular = weight(&app.rt);
    app.land_turn("inbox/dark");
    other.frame(0.0);
    let bold = weight(&app.rt);
    assert_ne!(bold, regular, "bold while unread");
    assert_eq!(elements(&app.rt).label_in(&target, "status"), Some("unread"));
    assert_eq!(elements(&other).label_in(&target, "status"), Some("unread"), "in every window");
    reveal(&mut app.rt, &target);
    click(&mut app.rt, &target);
    let read = |rt: &Runtime<State>| elements(rt).label_in(&target, "status") == Some("idle");
    app.pump_with(&mut [&mut other], "read in every window", |rt, others| read(rt) && read(others[0]));
    for window in [&app.rt, &other] {
        assert_eq!(elements(window).label_in(&target, "status"), Some("idle"), "read in every window");
    }
    assert_ne!(weight(&app.rt), bold, "no longer bold");
    let login = app.row("inbox/login");
    reveal(&mut app.rt, &login);
    click(&mut app.rt, &login);
    app.advance_clock(60_000);
    app.land_turn("inbox/dark");
    assert_eq!(elements(&app.rt).label_in(&target, "status"), Some("unread"), "a turn nobody has seen");
    assert_eq!(app.rt.state.active_id(), Some(&app.sid("inbox/login")));
}

#[test]
fn a_reply_shown_in_a_window_without_focus_stays_unread_until_that_window_has_focus() {
    let mut app = Seed::new().copied().size(TALL).start();
    let (target, id) = (app.row("inbox/dark"), app.sid("inbox/dark"));
    let (_, mut other) = app.second_window(Some(id.clone()));
    app.pump_with(&mut [&mut other], "the other window showing it", |_, others| others[0].state.active_id() == Some(&id));
    let status = |rt: &Runtime<State>| elements(rt).label_in(&target, "status").map(str::to_owned);
    assert_eq!(status(&app.rt).as_deref(), Some("idle"));
    app.land_turn("inbox/dark");
    app.pump_with(&mut [&mut other], "the turn in both windows", |rt, others| {
        let last = |rt: &Runtime<State>| rt.state.rows().iter().find(|r| r.id == id).and_then(|r| r.last_event_ms);
        last(rt) == last(others[0])
    });
    // Each window takes what the other marked read on its next frame.
    frames(&mut [&mut app.rt, &mut other]);
    frames(&mut [&mut app.rt, &mut other]);
    let unread = |rt: &Runtime<State>| rt.state.data().row(&id).is_some_and(|r| rt.state.data().unread(r));
    assert!(unread(&app.rt) && unread(&other), "shown in a window on another Space, so nobody has read it");
    assert_eq!(status(&app.rt).as_deref(), Some("unread"));
    app.rt.window_focus(false);
    other.window_focus(true);
    app.pump_with(&mut [&mut other], "read once its window has focus", |rt, others| !unread(rt) && !unread(others[0]));
    assert_eq!(status(&app.rt).as_deref(), Some("idle"));
}

#[test]
fn a_right_to_left_title_lays_out_inside_the_rows_left_to_right_chrome() {
    let app = inbox().size(TALL).start();
    let rt = &app.rt;
    let hebrew = app.row("inbox/links");
    assert_eq!(elements(rt).text_in(&hebrew, "title"), Some("תיקון קישורים שבורים"));
    let [dot, provider, project, updated, title] = ["status", "provider", "project", "updated", "title"].map(|k| rect_in(rt, &hebrew, k));
    assert!(dot[0] < provider[0] && provider[0] < project[0], "dot, mark, then project from the left: {dot:?} {provider:?} {project:?}");
    assert!(project[0] + project[2] <= updated[0], "the time stays at the right: {project:?} {updated:?}");
    assert!((title[0] - provider[0]).abs() < 1.0, "the title starts under the mark, not mirrored right: {provider:?} {title:?}");
    assert!(title[1] >= provider[1] + provider[3], "on the line under it: {provider:?} {title:?}");
    let [marker_line, prompt] = ["prompt-line", "prompt"].map(|k| rect_in(rt, &hebrew, k));
    assert!((marker_line[0] - title[0]).abs() < 1.0 && marker_line[1] >= title[1] + title[3], "the prompt under the title");
    assert!((prompt[0] - marker_line[0]) < provider[2] * 2.0, "the prompt follows its marker: {marker_line:?} {prompt:?}");
}

#[test]
fn the_open_row_draws_the_accent_edge_and_every_row_ends_on_a_hairline() {
    let mut app = TestApp::read_only();
    let p = ccm_ui::tokens::palette(true);
    let open = app.row("inbox/dark");
    click(&mut app.rt, &open);
    let rt = &app.rt;
    let [ox, _, _, oh] = crate::support::rect(rt, &open);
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
    for id in elements(rt).session_rows() {
        let [_, y, w, h] = crate::support::rect(rt, &format!("session:{id}"));
        let rule = rt.elements().into_iter().any(|e| {
            e.path.contains(&format!("/session:{id}/"))
                && e.fill == p.border
                && (e.rect[1] + e.rect[3] - (y + h)).abs() < 1.0
                && e.rect[2] >= w - 1.0
        });
        assert!(rule, "{id} ends on a hairline in the border colour");
    }
    assert!(paints_in(rt, &open, p.selection), "the open row is tinted with the accent");
}

/// A short window: the virtual list mounts what shows and its overscan, not every captured session.
#[test]
fn a_long_list_mounts_only_the_rows_that_show() {
    let mut app = Seed::new().size(ccm_ui::tokens::MIN_WINDOW).start();
    let rt = &mut app.rt;
    let total = rt.state.visible_len();
    let mounted = |rt: &Runtime<State>| elements(rt).session_rows();
    let first = mounted(rt);
    let newest = rt.state.visible().next().map(|r| r.id.to_string());
    assert!(first.len() < total, "{} rows mounted of {total}", first.len());
    assert_eq!(first.first().cloned(), newest);
    let Some((x, y)) = rt.find("session-rows") else { panic!("no list") };
    for _ in 0..20 {
        rt.wheel(x, y, -400.0);
        rt.frame(0.1);
    }
    for _ in 0..10 {
        rt.frame(1.0);
    }
    let later = mounted(rt);
    let oldest = rt.state.visible().last().map(|r| r.id.to_string()).unwrap_or_default();
    assert!(later.len() < total && !later.contains(&newest.unwrap_or_default()), "{} rows mounted: {later:?}", later.len());
    assert!(later.contains(&oldest), "the end of the list mounted: {later:?}");
}

/// A row's rhythm: its lines padded `space.lg` past the rail (the status gutter), `space.md` at the right and
/// `space.sm` down; the ⋯ pinned `space.xs + space.xxs` from the row's right edge, hidden until the row is hovered, so
/// the time runs to the row's own padding rather than stopping short of a button that takes its width.
#[test]
fn a_rows_lines_keep_their_padding_and_the_hover_more_button_takes_no_width() {
    let mut app = inbox().start();
    let rt = &mut app.rt;
    let Some(id) = rt.state.visible().next().map(|r| r.id.clone()) else { panic!("no row") };
    let key = format!("session:{id}");
    let t = ccm_ui::tokens::theme(rt.state.config(), true);
    let [rx, ry, rw, _] = crate::support::rect(rt, &key);
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let [ux, uy, uw, _] = rect_in(rt, &key, "updated");
    assert!(near(ux + uw, rx + rw - t.space.md), "the time ends `space.md` from the row's edge: {} in {rx}+{rw}", ux + uw);
    let [tx, ..] = rect_in(rt, &key, "title");
    assert!(near(tx, rx + ccm_ui::tokens::size::ROW_RAIL + t.space.lg), "the name starts `space.lg` past the rail: {tx}");
    assert!(near(uy, ry + t.space.sm), "the head starts `space.sm` down: {uy} in a row at {ry}");
    let more = |rt: &Runtime<State>| {
        let found = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(&format!("more:{id}")));
        found.map(|e| (e.rect, e.opacity)).unwrap_or_else(|| panic!("no ⋯"))
    };
    let ([mx, _, mw, _], hidden) = more(rt);
    assert!(near(mx + mw, rx + rw - t.space.xs - t.space.xxs), "the ⋯ sits `space.xs + space.xxs` from the row's edge: {}", mx + mw);
    assert_eq!(hidden, 0.0, "the ⋯ hides at rest");
    let Some((x, y)) = rt.find(&key) else { panic!("no {key}") };
    rt.pointer_move(x, y);
    rt.frame(0.0);
    assert_eq!(more(rt).1, 1.0, "hovering the row shows its ⋯ at once");
}

/// Unsent drafts show the amber draft mark beside the timestamp on unselected rows, hide while the session is open,
/// ignore whitespace-only input, and clear on send or empty.
#[test]
fn a_session_row_shows_a_draft_icon_when_unselected_and_clears_on_send_or_empty() {
    let mut app = inbox().copied().size(TALL).replay("inbox/login", Replay::new("claude-wire/turn-reply")).start();
    let (login, dark) = (app.row("inbox/login"), app.row("inbox/dark"));
    let (login_id, dark_id) = (app.sid("inbox/login"), app.sid("inbox/dark"));
    assert_eq!(elements(&app.rt).label_in(&login, "draft"), None);
    assert_eq!(elements(&app.rt).label_in(&dark, "draft"), None);

    reveal(&mut app.rt, &login);
    click(&mut app.rt, &login);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "   \n");
    assert!(!app.rt.state.has_draft(&login_id), "whitespace alone is no draft");
    assert_eq!(elements(&app.rt).label_in(&login, "draft"), None);

    type_text(&mut app.rt, "unsent reply");
    assert!(app.rt.state.has_draft(&login_id), "active session tracks its live draft");
    assert_eq!(elements(&app.rt).label_in(&login, "draft"), None, "the selected row hides the draft icon");

    // Switching away stores the draft on the same frame and shows the icon on the unselected row immediately.
    reveal(&mut app.rt, &dark);
    click(&mut app.rt, &dark);
    assert_eq!(elements(&app.rt).label_in(&login, "draft"), Some("Unsent draft"));
    let draft_el = found_in(&app.rt, &login, "draft");
    assert_eq!(draft_el.help.as_deref(), Some("Unsent draft"));
    let [dx, dy, dw, dh] = draft_el.rect;
    let [ux, uy, _, uh] = rect_in(&app.rt, &login, "updated");
    assert!(dx + dw <= ux, "draft mark sits left of timestamp: {dx}+{dw} then {ux}");
    assert!((dy + dh / 2.0 - (uy + uh / 2.0)).abs() < 1.5, "aligned on head line: {dy}+{dh} vs {uy}+{uh}");
    assert_eq!(elements(&app.rt).label_in(&dark, "draft"), None);

    // An image attachment alone counts in State::has_draft while active, and stays hidden on the selected row.
    click(&mut app.rt, "composer");
    crate::chat::images::paste(&mut app, 16);
    crate::chat::images::attached(&mut app, 1);
    app.rt.frame(0.0);
    assert!(app.rt.state.has_draft(&dark_id));
    assert_eq!(elements(&app.rt).label_in(&dark, "draft"), None);
    app.rt.update(|s, _| s.remove_attachment(0));
    app.rt.frame(0.0);
    assert!(!app.rt.state.has_draft(&dark_id));

    // Returning hides the icon while selected; sending clears the draft so it stays gone after leaving.
    reveal(&mut app.rt, &login);
    click(&mut app.rt, &login);
    assert_eq!(elements(&app.rt).label_in(&login, "draft"), None, "selecting the session hides its draft icon");
    click(&mut app.rt, "composer");
    press(&mut app.rt, rune::Key::Enter, rune::Mods::default());
    app.rt.frame(0.0);
    reveal(&mut app.rt, &dark);
    click(&mut app.rt, &dark);
    assert_eq!(elements(&app.rt).label_in(&login, "draft"), None, "sending clears the draft mark");
}

/// Stashing a draft (`⌘S`) moves it out of the composer and clears the draft icon; another window that does not have
/// the session open shows the icon once saved and clears it once stashed.
#[test]
fn stashing_clears_the_draft_icon_and_another_windows_saved_draft_shows_it() {
    let mut app = inbox().size(TALL).start();
    let (_, mut other) = app.second_window(None);
    let login = app.row("inbox/login");

    reveal(&mut app.rt, &login);
    click(&mut app.rt, &login);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "hold this thought");
    app.rt.frame(ccm_ui::tokens::chat::DRAFT_SAVE.as_secs_f64());
    assert_eq!(elements(&app.rt).label_in(&login, "draft"), None, "selected in this window: no icon");
    app.pump_with(&mut [&mut other], "other window sees saved draft", |_, others| {
        elements(others[0]).label_in(&login, "draft") == Some("Unsent draft")
    });

    cmd(&mut app.rt, 's');
    app.rt.frame(0.0);
    assert_eq!(elements(&app.rt).label_in(&login, "draft"), None, "stashing clears the unsent draft mark");
    app.pump_with(&mut [&mut other], "other window clears draft mark after stash", |_, others| {
        elements(others[0]).label_in(&login, "draft").is_none()
    });
}
