//! The conversations of an automation's workspace: counted on its row in the tab, listed on its overview.

use ccm_ui::state::automations::Page;
use ccm_ui::tokens::palette;
use rune::Color;

use super::fixture::*;
use crate::support::{TestApp, click, elements, rect, rect_in, settle, text_color_in, type_text};

fn counted(app: &TestApp, key: u8) -> Option<(String, Color)> {
    let count = format!("automation:{}", automation(key));
    let says = elements(&app.rt).text_in(&count, "chats-count-value").map(str::to_owned)?;
    Some((says, text_color_in(&app.rt, &count, "chats-count-value")?))
}

/// The names the overview lists, in order.
fn listed(app: &TestApp) -> Vec<String> {
    let e = elements(&app.rt);
    let named = |r: &&ccm_domain::SessionRow| e.text_in(&format!("chat:{}", r.id), "chat-name").map(str::to_owned);
    app.rt.state.session().automation_chats(&automation(1)).iter().filter_map(named).collect()
}

#[test]
fn a_row_counts_its_workspaces_sessions_in_the_colour_of_what_they_do() {
    let mut app = crate::workers::asking(working("edit"), "backup").start();
    on_tab(&mut app);
    let p = palette(true);
    let says = |says: &str, ink| Some((says.to_owned(), ink));
    assert_eq!(counted(&app, 1), says("2", p.muted), "its run's sessions are not its workspace's");
    assert_eq!((counted(&app, 2), counted(&app, 3)), (says("1", p.muted), says("3", p.muted)));
    assert_eq!(counted(&app, 5), None, "with none there is nothing to count");
    work(&mut app, "edit");
    assert_eq!(counted(&app, 1), says("1/2", p.at_work(false)));
    crate::workers::prompt(&mut app, "backup", ccm_domain::SessionState::AwaitingInput);
    assert_eq!(counted(&app, 4), says("1 waiting", p.at_work(true)));
}

#[test]
fn the_narrowest_sidebar_cuts_the_schedule_before_the_count() {
    let seed = crate::workers::asking(pinned().settings(|c| c.ui.sidebar_width = 200), "retry");
    let mut app = seed.start();
    on_tab(&mut app);
    let row = format!("automation:{}", automation(2));
    let tall = rect(&app.rt, &row)[3];
    crate::workers::prompt(&mut app, "retry", ccm_domain::SessionState::AwaitingInput);
    assert_eq!(counted(&app, 2).map(|(says, _)| says).as_deref(), Some("1 waiting"));
    let [whole, schedule, count] = [rect(&app.rt, &row), rect_in(&app.rt, &row, "schedule"), rect_in(&app.rt, &row, "chats-count")];
    assert!(schedule[2] > 0.0 && schedule[0] + schedule[2] < count[0], "{schedule:?} before {count:?}");
    assert!(count[0] + count[2] <= whole[0] + whole[2], "{count:?} in {whole:?}");
    assert_eq!(whole[3], tall, "a count makes no row taller");
}

#[test]
fn the_overview_lists_the_workspaces_sessions_and_each_opens_with_the_way_back() {
    let mut app = working("edit").start();
    work(&mut app, "edit");
    overview(&mut app, 1);
    let e = elements(&app.rt);
    assert_eq!(e.text("chats-caption"), Some("WORKSPACE SESSIONS (2)"));
    assert!(!e.texts_under("automation-header").iter().any(|says| says.contains("Sessions")), "the header repeats none of it");
    assert_eq!(listed(&app), ["Edit upstream sync script", "Initial setup for yabai fork sync"], "a run's session is in its run");
    let (edit, setup) = (format!("chat:{}", app.id("edit")), format!("chat:{}", app.id("setup")));
    assert_eq!((e.label_in(&edit, "status"), e.label_in(&setup, "status")), (Some("running"), Some("idle")));
    assert_eq!(e.text_in(&setup, "chat-doing"), Some("› write run.py and set daily 09:00 schedule"));
    assert_eq!(e.text_in(&setup, "chat-facts"), Some("2w · Fable 5.2"));
    click(&mut app.rt, &setup);
    let id = app.sid("setup");
    app.until_shown(&id);
    settle(&mut app.rt);
    let e = elements(&app.rt);
    assert!(e.has("transcript") && e.has(ccm_ui::state::chat::DOCK), "its transcript and its composer");
    assert_eq!(e.text("crumb-run"), Some("Session"));
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().automation_page(), Some(&Page::Overview { automation: automation(1) }));
    assert_eq!(listed(&app).len(), 2);
}

#[test]
fn older_sessions_at_rest_fold_and_one_that_asks_never_does() {
    let mut app = many().start();
    ask_long_ago(&mut app);
    overview(&mut app, 1);
    let asks = format!("chat:{}", app.id("asks"));
    let e = elements(&app.rt);
    assert_eq!(e.text("chats-caption"), Some("WORKSPACE SESSIONS (6)"));
    assert_eq!(e.label_in(&asks, "status"), Some("waiting for you"));
    assert!(e.text_in(&asks, "chat-doing").is_some_and(|says| says.starts_with("› “")), "it says what it asks");
    assert_eq!(e.text_in("chats-older", "fold-says"), Some("2 older sessions"));
    assert_eq!(listed(&app).len(), 4, "the one that asks and the three newest at rest");
    assert!(!listed(&app).contains(&"Skip release candidates".to_owned()));
    click_in_list(&mut app, "automation-overview", "chats-older");
    settle(&mut app.rt);
    assert_eq!(listed(&app).len(), 6);
    click_in_list(&mut app, "automation-overview", "chats-older");
    settle(&mut app.rt);
    assert_eq!(listed(&app).len(), 4);
}

#[test]
fn a_new_session_starts_in_an_empty_workspace_and_goes_back_to_the_overview() {
    let mut app = pinned().start();
    overview(&mut app, 5);
    let e = elements(&app.rt);
    assert_eq!((e.text("chats-caption"), e.text("chats-note")), (Some("WORKSPACE SESSIONS"), Some("No workspace sessions yet")));
    click(&mut app.rt, "chats-new");
    app.pump_until("its start screen", |rt| rt.state.session().fresh_session().is_some());
    settle(&mut app.rt);
    assert!(app.rt.state.session().fresh_session().unwrap().ends_with(&automation(5)));
    type_text(&mut app.rt, "hello");
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().automation_page(), Some(&Page::Overview { automation: automation(5) }));
}

#[test]
fn a_drafts_setup_session_stands_under_its_card_and_opens() {
    let draft = Job { applied: false, enabled: false, ever: false, ..job(6, "") };
    let mut app = seed(vec![draft], &[("draft", 6, "check my feeds each morning", "", 2 * MIN)]).start();
    overview(&mut app, 6);
    let id = app.sid("draft");
    let row = format!("chat:{id}");
    let [card, chat] = [rect(&app.rt, "setup-draft"), rect(&app.rt, &row)];
    assert!(card[1] + card[3] < chat[1], "{card:?} over {chat:?}");
    assert_eq!(counted(&app, 6).map(|(says, _)| says).as_deref(), Some("1"), "with no schedule to stand beside");
    click(&mut app.rt, &row);
    app.until_shown(&id);
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text("crumb-run"), Some("Session"));
}
