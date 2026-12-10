//! Codex sessions in the window, read only, through Rune's real input: their rows carry Codex's mark and the provider
//! menu narrows to them; one opens with its tool cards and no composer, its header saying it is read only; its turns
//! offer no fork; a fork reads its parent's turns above the marker; Details names the rollout and the CLI's version and
//! copies the bare id; and Delete leaves Codex sessions out.

use ccm_domain::{CODEX_NO_DELETE, Provider};
use ccm_ui::state::transcript::{OriginSays, RowKind};
use ccm_ui::state::turn_menu::TurnAction;

use crate::session_filters::{labels, pick_provider, tall};
use crate::support::{CMD, Seed, TestApp, click, click_with, elements, escape, right_click};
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
fn a_codex_session_opens_read_only_with_its_tool_cards() {
    let app = opened("codex-mixed");
    let tree = elements(&app.rt);
    assert!(tree.has("read-only-banner"), "the header says it is read only");
    let says = tree.text_in("read-only-banner", "text").unwrap_or_default();
    assert!(says.contains(&format!("codex resume {}", app.id("codex-mixed"))), "{says}");
    assert!(!tree.has("composer"), "no box to send from");
    assert_eq!(app.rt.state.chat_provider(), None, "nothing chats with it");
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

#[test]
fn a_codex_turn_offers_no_fork() {
    let mut app = opened("codex-commands");
    let reply = app.rt.state.transcript_view().rows().iter().find(|r| matches!(r.kind, RowKind::Turn(_)) && r.key.starts_with("turn:"));
    let key = reply.map(|r| r.key.clone()).unwrap_or_else(|| panic!("a turn row"));
    assert!(!app.rt.state.turn_actions(&key).is_empty());
    assert!(!app.rt.state.turn_actions(&key).contains(&TurnAction::Fork));
    right_click(&mut app.rt, &key);
    let tree = elements(&app.rt);
    assert!(tree.has("turn-menu") && !tree.has("turn-fork"), "the menu without Fork from here");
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
fn delete_leaves_codex_sessions_out_and_says_why() {
    let mut app = tall(Seed::new().with_codex());
    let (codex, claude) = (app.row("codex-commands"), app.row("inbox/discovery"));
    click_with(&mut app.rt, &codex, CMD);
    click_with(&mut app.rt, &claude, CMD);
    right_click(&mut app.rt, &claude);
    click(&mut app.rt, "action-delete");
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 1 session?"));
    assert_eq!(tree.text("delete-codex"), Some(format!("{CODEX_NO_DELETE}: 1 left out.").as_str()));
    assert!(!tree.has(&format!("deleting:{}", app.id("codex-commands"))), "only the Claude session is named");
    escape(&mut app.rt);

    let mut alone = tall(Seed::new().with_codex());
    let row = alone.row("codex-commands");
    right_click(&mut alone.rt, &row);
    click(&mut alone.rt, "action-delete");
    let tree = elements(&alone.rt);
    assert_eq!(tree.text("delete-title"), Some("Nothing to delete"));
    assert!(!tree.has("delete-confirm") && tree.texts_under("delete-cancel") == ["Close"]);
}
