//! Codex sessions in the window through Rune's real input: their rows carry Codex's mark and the provider menu narrows
//! to them; one opens with its tool cards under a composer that chats with Codex; a reply whose Codex turn
//! ended offers a fork and a prompt or a running turn none; a fork reads its parent's turns above the marker; Details
//! names the rollout and the CLI's version and copies the bare id; and Delete says Codex's go to its archive.

use ccm_domain::Provider;
use ccm_domain::backend::transcript::{TranscriptDelta, TurnKind};
use ccm_ui::state::WindowEvent;
use ccm_ui::state::transcript::{OriginSays, RowKind};
use ccm_ui::state::turn_menu::TurnAction;

use crate::session_filters::{labels, pick_provider, tall};
use crate::support::{CMD, Seed, TestApp, click, click_with, elements, escape, right_click, settle};
use crate::test_app::lay_out_codex;
use crate::transcript::open;

fn codex() -> TestApp {
    tall(Seed::new().with_codex())
}

fn opened(name: &str) -> TestApp {
    let mut app = codex();
    open(&mut app, name);
    app
}

/// The follower can deliver usage without a new message or a sidebar refresh.
pub fn context_update(app: &mut TestApp, tokens: u64) {
    let state = &app.rt.state;
    let tr = state.transcript().unwrap();
    let mut stats = tr.stats.clone();
    stats.context_tokens = tokens;
    let delta = TranscriptDelta { from: tr.turns.len().try_into().unwrap(), stats: Some(stats), ..TranscriptDelta::default() };
    let view = state.transcript_view().view().unwrap();
    state.shared().deliver(state.key(), WindowEvent::TranscriptDelta { view, delta });
    settle(&mut app.rt);
}

#[test]
fn the_active_context_matches_across_sidebar_composer_and_details_between_list_refreshes() {
    let mut app = opened("codex-mixed");
    let row = app.row("codex-mixed");
    let other = app.row("codex-commands");
    let other_count = elements(&app.rt).text_in(&other, "tokens").unwrap().to_owned();
    click(&mut app.rt, "header-details");
    for (tokens, figure) in [(177_977, "177k"), (16_358, "16k")] {
        context_update(&mut app, tokens);
        let tree = elements(&app.rt);
        assert_eq!(tree.text("context"), Some(format!("{figure} context").as_str()), "format the composer like the sidebar");
        assert_eq!(
            tree.text_in(&row, "tokens"),
            Some(format!("{figure} tok").as_str()),
            "use the open transcript even when context shrinks"
        );
        assert_eq!(tree.text("details-context"), Some(format!("{figure} tokens").as_str()));
        assert_eq!(tree.text_in(&other, "tokens"), Some(other_count.as_str()), "other sessions keep their own counts");
    }
}

#[test]
fn codex_rows_carry_codex_s_mark_and_the_provider_menu_narrows_to_them() {
    let mut app = codex();
    let id = app.id("codex-commands").to_owned();
    assert_eq!(app.listed("codex-commands").provider, Provider::Codex);
    let row = app.row("codex-commands");
    assert_eq!(elements(&app.rt).label_in(&row, "provider"), Some("codex"), "the row's mark");
    assert!(!app.rt.state.rows().iter().any(|r| r.id.as_str() == "01a24d63-694b-70e1-bf18-58f3b284b54e"), "no spawned agent");
    let rt = &mut app.rt;
    click(rt, "filter-provider");
    assert_eq!(labels(rt), ["All providers", "Claude Code", "Antigravity (agy)", "Codex"]);
    escape(rt);
    pick_provider(rt, "Codex");
    let shown: Vec<Provider> = rt.state.visible().map(|r| r.provider).collect();
    assert!(!shown.is_empty() && shown.iter().all(|p| *p == Provider::Codex), "{shown:?}");
    assert!(rt.state.visible().any(|r| r.id.as_str() == id));
    assert_eq!(elements(rt).label_in("filter-provider", "provider"), Some("codex"), "the set filter shows Codex's mark");
}

#[test]
fn a_codex_session_opens_with_its_tool_cards_under_a_composer() {
    let app = opened("codex-mixed");
    let tree = elements(&app.rt);
    assert!(tree.has("composer"), "a box to send from");
    assert!(!tree.has("read-only-banner"));
    assert_eq!(app.rt.state.chat_provider(), Some(Provider::Codex), "it chats with Codex");
    assert_eq!(app.rt.state.shown_provider(), Some(Provider::Codex));
    let names: Vec<String> = app
        .rt
        .state
        .transcript_view()
        .turns()
        .iter()
        .flat_map(|t| match &t.kind {
            ccm_domain::backend::transcript::TurnKind::Assistant { blocks, .. } => blocks.clone(),
            _ => Vec::new(),
        })
        .filter_map(|b| if let ccm_domain::backend::transcript::Block::ToolCall { name, .. } = b { Some(name) } else { None })
        .collect();
    for want in ["exec_command", "apply_patch", "web__run", "view_image"] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
}

/// Each turn row's key with whether it is a reply and whether its menu offers Fork from here.
fn fork_offers(app: &TestApp) -> Vec<(String, bool, bool)> {
    let tv = app.rt.state.transcript_view();
    let turns = tv.rows().iter().filter(|r| matches!(r.kind, RowKind::Turn(_)));
    let offers = turns.filter_map(|r| {
        let reply = matches!(tv.turns().get(r.turn)?.kind, TurnKind::Assistant { .. });
        Some((r.key.clone(), reply, app.rt.state.turn_actions(&r.key).contains(&TurnAction::Fork)))
    });
    offers.collect()
}

#[test]
fn a_reply_whose_codex_turn_ended_offers_a_fork_and_a_prompt_none() {
    let mut app = opened("codex-commands");
    let offers = fork_offers(&app);
    assert!(offers.iter().all(|(_, reply, fork)| *reply || !fork), "no prompt forks: {offers:?}");
    let (key, ..) = offers.iter().rev().find(|(_, _, fork)| *fork).cloned().unwrap_or_else(|| panic!("a reply forks: {offers:?}"));
    right_click(&mut app.rt, &key);
    assert!(elements(&app.rt).has("turn-fork"), "the menu offers Fork from here");
}

#[test]
fn a_codex_turn_still_running_offers_no_fork() {
    let mut app = tall(Seed::new().copy(|root, ids| {
        lay_out_codex(root, ids);
        let day = root.join("codex/sessions/2026/12/06");
        let id = ids["codex-commands"].clone();
        let file = std::fs::read_dir(&day).unwrap_or_else(|e| panic!("{e}")).flatten().map(|e| e.path());
        let file = file.into_iter().find(|p| p.to_string_lossy().contains(&id)).unwrap_or_else(|| panic!("the rollout"));
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{e}"));
        let kept: Vec<&str> = text.lines().filter(|l| !l.contains("\"task_complete\"")).collect();
        std::fs::write(&file, kept.join("\n") + "\n").unwrap_or_else(|e| panic!("{e}"));
    }));
    open(&mut app, "codex-commands");
    let offers = fork_offers(&app);
    assert!(!offers.is_empty() && offers.iter().all(|(_, _, fork)| !fork), "{offers:?}");
}

#[test]
fn a_codex_fork_shows_its_parent_s_turns_above_the_marker() {
    let app = opened("codex-fork");
    let tv = app.rt.state.transcript_view();
    let origin = tv.rows().iter().find_map(|r| match &r.kind {
        RowKind::Origin { parent, says, listed, .. } => Some((parent.to_string(), *says, *listed)),
        _ => None,
    });
    assert_eq!(origin, Some((app.id("codex-parent").to_owned(), OriginSays::FromParent, true)));
    let at = tv.rows().iter().position(|r| matches!(r.kind, RowKind::Origin { .. })).unwrap_or_default();
    let turns_above = tv.rows()[..at].iter().filter(|r| matches!(r.kind, RowKind::Turn(_))).count();
    assert_eq!(turns_above, 4, "the parent's two prompts and replies, once");
    let tree = elements(&app.rt);
    let texts = tree.texts_under("fork-marker");
    assert!(texts.contains(&"FORKED FROM HERE · ABOVE IS FROM"), "{texts:?}");
}

#[test]
fn a_codex_fork_whose_parent_is_gone_says_so_at_its_head() {
    let mut app = tall(Seed::new().copy(|root, ids| {
        lay_out_codex(root, ids);
        let parent = ids["codex-parent"].clone();
        let sessions = root.join("codex/sessions/2026/12/07");
        for e in std::fs::read_dir(&sessions).unwrap_or_else(|e| panic!("{e}")).flatten() {
            if e.file_name().to_string_lossy().contains(&parent) {
                std::fs::remove_file(e.path()).unwrap_or_else(|e| panic!("{e}"));
            }
        }
    }));
    open(&mut app, "codex-fork");
    let tv = app.rt.state.transcript_view();
    assert!(
        matches!(tv.rows().first().map(|r| &r.kind), Some(RowKind::Origin { says: OriginSays::NotOnDisk, .. })),
        "{:?}",
        tv.rows().first()
    );
    let tree = elements(&app.rt);
    let texts = tree.texts_under("fork-marker");
    assert!(texts.contains(&"· EARLIER TURNS ARE NOT ON DISK"), "{texts:?}");
}

#[test]
fn details_name_the_rollout_the_cli_s_version_and_copy_the_bare_id() {
    let mut app = opened("codex-fork");
    let board = rune::clipboard::memory();
    app.rt.use_clipboard(&board);
    click(&mut app.rt, "header-details");
    let tree = elements(&app.rt);
    assert_eq!(tree.text("details-provider"), Some("Codex"));
    assert!(
        tree.text("details-file").is_some_and(|f| f.ends_with(&format!("{}.jsonl", app.id("codex-fork")))),
        "{:?}",
        tree.text("details-file")
    );
    assert_eq!(tree.text("details-version"), Some("0.174.0"));
    assert!(tree.text("details-forked-from").is_some());
    let life = tree.texts_under("details-facts").join(" ");
    assert!(life.contains("0 cache-w"), "Codex measures its cache writes: {life}");
    let id = app.sid("codex-fork");
    assert_eq!(ccm_ui::state::resume_command(Provider::Codex, &id), format!("codex resume {id}"), "what the read-only banner names");
    click(&mut app.rt, "details-copy-id");
    assert_eq!(board.text().map(|t| t.to_string()), Some(id.to_string()), "copy takes the bare id, as for every CLI");
}

#[test]
fn delete_names_codex_sessions_and_says_they_go_to_codex_s_archive() {
    let mut app = tall(Seed::new().with_codex());
    let (codex, claude) = (app.row("codex-commands"), app.row("inbox/discovery"));
    click_with(&mut app.rt, &codex, CMD);
    click_with(&mut app.rt, &claude, CMD);
    right_click(&mut app.rt, &claude);
    click(&mut app.rt, "action-delete");
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 2 sessions?"));
    assert!(tree.has(&format!("deleting:{}", app.id("codex-commands"))), "the Codex session is named");
    assert!(tree.has("delete-trash"));
    assert_eq!(tree.text("delete-archive"), Some(CODEX_ARCHIVE));
    escape(&mut app.rt);

    let mut alone = tall(Seed::new().with_codex());
    let row = alone.row("codex-commands");
    right_click(&mut alone.rt, &row);
    click(&mut alone.rt, "action-delete");
    let tree = elements(&alone.rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 1 session?"));
    assert_eq!(tree.text("delete-archive"), Some(CODEX_ARCHIVE));
    assert_eq!(tree.texts_under("delete-confirm"), ["Delete"], "restorable, so not permanently");
}

const CODEX_ARCHIVE: &str = "Codex sessions move to Codex's archive, where you can restore them.";
