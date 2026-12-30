//! OpenCode sessions in the window through Rune's real input, from the database a 2.6.7 service wrote: their rows carry
//! OpenCode's mark and the provider menu narrows to them; one opens with its tool cards under a composer that chats with
//! OpenCode; only a reply whose turn ended offers a fork, and a fork holds its parent's turns itself; Details names the
//! database and its id there; and Delete says that OpenCode's are archived.

use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, TurnKind};
use ccm_ui::state::transcript::{OriginSays, RowKind};
use ccm_ui::state::turn_menu::TurnAction;

use crate::session_filters::{pick_provider, tall};
use crate::support::{CMD, Seed, TestApp, click, click_with, elements, right_click, settle};
use crate::transcript::open;

fn opened(name: &str) -> TestApp {
    let mut app = tall(Seed::new().with_opencode());
    open(&mut app, name);
    app
}

#[test]
fn opencode_rows_carry_its_mark_and_the_provider_menu_narrows_to_them() {
    let mut app = tall(Seed::new().with_opencode());
    assert_eq!(app.listed("opencode-tools").provider, Provider::OpenCode);
    assert_eq!(elements(&app.rt).label_in(&app.row("opencode-tools"), "provider"), Some("opencode"), "the row's mark");
    let rt = &mut app.rt;
    pick_provider(rt, "OpenCode");
    let shown: Vec<Provider> = rt.state.session().visible().map(|r| r.provider).collect();
    assert!(!shown.is_empty() && shown.iter().all(|p| *p == Provider::OpenCode), "{shown:?}");
    assert_eq!(elements(rt).label_in("filter-provider", "provider"), Some("opencode"), "the set filter shows its mark");
}

#[test]
fn an_opencode_session_opens_with_its_tool_cards_under_a_composer() {
    let app = opened("opencode-tools");
    let tree = elements(&app.rt);
    assert!(tree.has("composer") && !tree.has("read-only-banner"), "it is chatted with");
    assert_eq!(
        (app.rt.state.session().chat_provider(), app.rt.state.session().shown_provider()),
        (Some(Provider::OpenCode), Some(Provider::OpenCode))
    );
    let turns = app.rt.state.session().transcript_view().turns();
    let blocks = turns.iter().flat_map(|t| if let TurnKind::Assistant { blocks, .. } = &t.kind { blocks.as_slice() } else { &[] });
    let names: Vec<&str> = blocks.filter_map(|b| if let Block::ToolCall { name, .. } = b { Some(name.as_str()) } else { None }).collect();
    for want in ["shell", "read", "write", "edit", "todowrite", "question", "skill"] {
        assert!(names.contains(&want), "{want} in {names:?}");
    }
}

/// Which turns of the shown session offer Fork from here, and which are replies.
fn forks(app: &TestApp) -> Vec<(bool, bool)> {
    let tv = app.rt.state.session().transcript_view();
    let turns = tv.rows().iter().filter(|r| matches!(r.kind, RowKind::Turn(_)));
    let offer = |r: &ccm_ui::state::transcript::Row| {
        let reply = matches!(tv.turns().get(r.turn)?.kind, TurnKind::Assistant { .. });
        Some((reply, app.rt.state.session().turn_actions(&r.key).contains(&TurnAction::Fork)))
    };
    turns.filter_map(offer).collect()
}

#[test]
fn a_reply_whose_turn_ended_offers_a_fork_and_a_prompt_none() {
    let app = opened("opencode-parent");
    let offers = forks(&app);
    assert!(offers.iter().any(|(reply, fork)| *reply && *fork) && offers.iter().all(|(reply, fork)| *reply || !fork), "{offers:?}");
}

#[test]
fn a_fork_holds_its_parents_turns_itself_above_the_marker() {
    let app = opened("opencode-fork");
    let tv = app.rt.state.session().transcript_view();
    let origin = tv.rows().iter().find_map(|r| match &r.kind {
        RowKind::Origin { parent, says, listed, .. } => Some((parent.to_string(), *says, *listed)),
        _ => None,
    });
    assert_eq!(origin, Some((app.id("opencode-parent").to_owned(), OriginSays::Copied, true)));
    let texts = elements(&app.rt).texts_under("fork-marker").join(" ");
    assert!(texts.starts_with("FORKED FROM HERE") && !texts.contains("ABOVE IS FROM"), "{texts}");
}

#[test]
fn details_name_the_database_and_the_session_in_it_and_copy_the_bare_id() {
    let mut app = opened("opencode-tools");
    let board = rune::clipboard::memory();
    app.rt.use_clipboard(&board);
    click(&mut app.rt, "header-details");
    let tree = elements(&app.rt);
    assert_eq!((tree.text("details-provider"), tree.text("details-version")), (Some("OpenCode"), Some("2.6.7")));
    let id = app.id("opencode-tools").to_owned();
    let file = tree.text("details-file").unwrap_or_default();
    assert!(file.ends_with(&format!("opencode.db/{id}")), "{file}");
    assert!(tree.texts_under("details-facts").join(" ").contains("cache-w"), "OpenCode counts its cache writes");
    click(&mut app.rt, "details-copy-id");
    assert_eq!(board.text().map(|t| t.to_string()), Some(id));
}

#[test]
fn delete_says_that_an_opencode_session_is_archived_beside_what_becomes_of_the_others() {
    let mut app = tall(Seed::new().with_codex().and_copy(crate::test_app::lay_out_opencode));
    let rows = ["opencode-tools", "codex-commands", "inbox/discovery"].map(|name| app.row(name));
    for row in &rows {
        click_with(&mut app.rt, row, CMD);
    }
    right_click(&mut app.rt, &rows[0]);
    click(&mut app.rt, "action-delete");
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 3 sessions?"));
    assert!(tree.has("delete-trash") && tree.has("delete-archive"), "Claude's and Codex's own lines");
    let says = "OpenCode sessions are archived, not erased. OpenCode stops listing them; search it for a session's id to open one.";
    assert_eq!(tree.text("delete-archive-opencode"), Some(says));
    assert_eq!(tree.texts_under("delete-confirm"), ["Delete"], "none goes for good");
}
