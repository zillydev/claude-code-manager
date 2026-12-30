//! The model panel's list by vendor, on a new session's start screen: where it opens, also when the list comes or changes
//! under it, what goes to its search line instead of the draft, and what a search marks, holds still, picks and clears.

use ccm_domain::Provider;
use ccm_domain::backend::Event;
use ccm_domain::backend::chat::ModelChoice;
use ccm_domain::backend::composer::{Pick, start_key};
use ccm_ui::WindowShell;
use ccm_ui::chat::model::MenuAction;
use ccm_ui::state::chat::reveal::{MODEL_MENU, model_row};
use rune::clipboard::ClipboardImage;
use rune::{ClipboardContent, Color, Cursor, Ime, Key, Mods, Runtime};

use super::codex::first_send;
use super::opencode::saved_default;
use super::start_tabs::{both_cached, every_cached, long_ids_cached, of_openrouter, own_vendors, own_vendors_cached};
use super::{HOSTED, box_text};
use crate::support::{SCALE, Seed, TALL, TestApp, click, cmd, cursor_over, elements, press, rect, settle, type_text};
use crate::transcript::open;

const SIZES: [(f32, f32); 3] = [ccm_ui::tokens::WINDOW, crate::support::NARROW, ccm_ui::tokens::MIN_WINDOW];

/// A new session's panel on OpenCode's tab over a draft.
fn panel(mut app: TestApp) -> TestApp {
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "half a thought");
    option_p(&mut app);
    assert_eq!(app.rt.state.session().start_tab(), Some(Provider::OpenCode));
    app
}

fn opened() -> TestApp {
    opened_on(own_vendors_cached())
}

/// `panel` on the OpenCode list `cached` holds.
fn opened_on(cached: Seed) -> TestApp {
    let mut app = cached.settings(|c| c.ui.default_new_provider = Provider::OpenCode).start();
    app.pump_until("OpenCode's models", |rt| rt.state.session().data().infos.contains_key(&Provider::OpenCode));
    panel(app)
}

fn option_p(app: &mut TestApp) {
    key(app, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
}

fn key(app: &mut TestApp, key: Key, mods: Mods) {
    press(&mut app.rt, key, mods);
    settle(&mut app.rt);
}

fn bare(app: &mut TestApp, k: Key) {
    key(app, k, Mods::default());
}

fn query(app: &TestApp) -> Option<String> {
    app.rt.state.session().chat.model.as_ref().map(|m| m.query.clone())
}

/// The names of the rows drawn, in order.
fn names(app: &TestApp) -> Vec<String> {
    let rows = app.rt.elements().into_iter().filter(|e| e.path.contains(MODEL_MENU) && e.key.as_deref() == Some("label"));
    rows.filter_map(|e| e.text).collect()
}

fn picked(app: &TestApp) -> Option<Pick> {
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    app.rt.state.shared().composer_doc().picks.get(&start_key(&cwd, Provider::OpenCode)).cloned()
}

/// The lit row is wholly in the list's view, whose first row starts at the lower edge of the header at the top.
fn assert_opened_on_the_lit_row(rt: &Runtime<WindowShell>, when: &str) {
    let lit = rt.state.session().model_lit().unwrap_or_else(|| panic!("no lit row {when}"));
    let list = rt.elements().into_iter().filter(|e| e.path.contains(MODEL_MENU)).collect::<Vec<_>>();
    let view = list.iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("model-rows:") && e.scroll_axes[1])).unwrap().rect;
    let under = |r: [f32; 4]| r[1] + r[3];
    let rows: Vec<_> = list.iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("model-row-"))).collect();
    let headers = list.iter().filter(|e| e.key.as_deref() == Some("vendor") && (e.rect[1] - view[1]).abs() < 0.6);
    let top = headers.map(|e| under(e.rect)).fold(view[1], f32::max);
    let tops: Vec<f32> = rows.iter().map(|e| e.rect[1]).filter(|y| (*y - top).abs() < 60.0).collect();
    assert!(rows.iter().any(|e| (e.rect[1] - top).abs() < 0.6), "{when}: no row starts at {top}: {tops:?} in {view:?}");
    let row = rows.iter().find(|e| e.key == Some(model_row(lit))).unwrap().rect;
    assert!(row[1] >= top - 0.6 && under(row) <= under(view) + 0.6, "{when}: row {lit} at {row:?} is not whole in {view:?} under {top}");
}

/// The model of the lit row, the only one to show its id while nothing is typed.
fn lit_id(app: &TestApp) -> Option<String> {
    elements(&app.rt).text("id").map(str::to_owned)
}

/// OpenCode lists its own two vendors' models with `added` put in at `at`.
fn list_comes(app: &mut TestApp, at: usize, added: Vec<ModelChoice>) {
    let mut info = own_vendors();
    info.models.splice(at..at, added);
    let all = info.models.len();
    app.fleet.as_ref().unwrap().push_local(Event::ProviderInfo { info });
    app.pump_until("OpenCode's models", |rt| rt.state.session().model_rows().0.len() == all);
    settle(&mut app.rt);
}

/// The panel's texts marked with `fill`: what each is on, and the part marked.
fn marks(app: &TestApp, fill: Color) -> Vec<(String, String)> {
    let marks = app.rt.elements().into_iter().filter(|e| e.role == "mark" && e.path.contains(MODEL_MENU) && e.fill == fill);
    let on = |path: &str| path.rsplit('/').next().and_then(|last| last.split('#').next()).unwrap_or_default().to_owned();
    marks.map(|e| (on(&e.path), e.text.unwrap_or_default())).collect()
}

fn press_at(app: &mut TestApp, x: f32, y: f32) {
    app.rt.pointer_move(x, y);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    let past_double_click = app.rt.double_click_interval + 0.01;
    app.rt.frame(past_double_click);
    settle(&mut app.rt);
}

#[test]
fn it_opens_on_the_ticked_model_with_a_row_whole_under_the_vendors_header() {
    let mut app = opened();
    let last = app.rt.state.session().model_rows().0.len() - 1;
    for row in [15, 0, 1, 10, 18, 30, 31, 32, 33, last - 1, last] {
        app.rt.set_viewport(SIZES[0], SCALE);
        app.rt.update(|s, _| s.session_mut().model_action(MenuAction::Pick(row)));
        option_p(&mut app);
        assert_eq!(app.rt.state.session().model_lit(), Some(row));
        for size in SIZES {
            app.rt.set_viewport(size, SCALE);
            settle(&mut app.rt);
            assert_opened_on_the_lit_row(&app.rt, &format!("row {row} at {size:?}"));
        }
        type_text(&mut app.rt, "flash");
        settle(&mut app.rt);
        assert_opened_on_the_lit_row(&app.rt, &format!("searching from row {row}"));
        bare(&mut app, Key::Escape);
        assert_eq!(app.rt.state.session().model_lit(), Some(row), "Esc goes back to it");
        assert_opened_on_the_lit_row(&app.rt, &format!("cleared on row {row}"));
    }
}

#[test]
fn a_wheel_moves_the_list_and_the_arrows_bring_the_lit_row_back_clear_of_the_header() {
    let mut app = opened();
    let top = |app: &TestApp| rect(&app.rt, &model_row(15))[1];
    let before = top(&app);
    let [x, y, w, h] = rect(&app.rt, MODEL_MENU);
    app.rt.pointer_move(x + w / 2.0, y + h / 2.0);
    app.rt.wheel(x + w / 2.0, y + h / 2.0, -400.0);
    settle(&mut app.rt);
    assert!((before - top(&app)).abs() > 300.0, "the list stays where the wheel left it: {before} then {}", top(&app));
    let header = rect(&app.rt, "vendor");
    for k in [Key::Up, Key::Up, Key::Down, Key::Down, Key::Down] {
        bare(&mut app, k.clone());
        let lit = app.rt.state.session().model_lit().unwrap();
        let row = rect(&app.rt, &model_row(lit));
        assert!(row[1] >= header[1] + header[3] - 0.6 && row[1] + row[3] <= y + h, "{k:?} to row {lit}, at {row:?} under {header:?}");
    }
}

#[test]
fn models_that_come_after_the_panel_opened_show_from_the_one_in_use() {
    let app = both_cached().on_fleet().settings(|c| c.ui.default_new_provider = Provider::OpenCode).start();
    let mut app = panel(app);
    assert!(elements(&app.rt).has("model-empty"), "OpenCode has listed nothing yet");
    list_comes(&mut app, 0, Vec::new());
    assert_eq!(app.rt.state.session().model_lit(), Some(15));
    assert_opened_on_the_lit_row(&app.rt, "come late");
}

#[test]
fn a_list_that_comes_late_opens_on_the_model_saved_for_new_sessions() {
    for saved in ["opencode-go/kimi-k3.1-pro", "opencode/big-pickle"] {
        let app = both_cached().on_fleet().settings(|c| c.ui.default_new_provider = Provider::OpenCode).start();
        saved_default(&app, saved, None);
        let mut app = panel(app);
        assert_eq!(names(&app).len(), 1, "only the model in use to show yet");
        list_comes(&mut app, 0, Vec::new());
        assert_eq!(lit_id(&app).as_deref(), Some(saved));
        assert_opened_on_the_lit_row(&app.rt, saved);
        bare(&mut app, Key::Enter);
        assert_eq!((query(&app), app.rt.state.session().model_shown().model.as_deref()), (None, Some(saved)), "Enter keeps it");
    }
}

#[test]
fn a_list_that_comes_late_opens_on_the_model_a_stored_session_runs_on() {
    let mut app = Seed::new().with_opencode().on_fleet().size(TALL).start();
    open(&mut app, "opencode-tools");
    click(&mut app.rt, "model-chip");
    let runs_on = app.rt.state.session().model_shown().model.expect("what its last reply ran on");
    assert_eq!(names(&app).len(), 1, "only the model in use to show yet");
    let listed = ModelChoice { vendor: Some("Stub".into()), id: runs_on.clone(), label: "Stub".into(), ..ModelChoice::default() };
    list_comes(&mut app, own_vendors().models.len(), vec![listed]);
    assert_eq!(lit_id(&app), Some(runs_on));
    assert_opened_on_the_lit_row(&app.rt, "last of all");
}

#[test]
fn the_lit_model_stays_lit_and_in_view_as_the_list_changes_under_it() {
    let app = own_vendors_cached().on_fleet().settings(|c| c.ui.default_new_provider = Provider::OpenCode).start();
    let mut app = panel(app);
    let more = |n: usize| (0..n).map(|n| of_openrouter(&format!("model-{n}"), &format!("Model {n}"))).collect();
    list_comes(&mut app, 0, more(12));
    assert_eq!(lit_id(&app).as_deref(), Some("opencode-go/kimi-k3.1-pro"), "the ticked one");
    assert_opened_on_the_lit_row(&app.rt, "with twelve more above it");
    bare(&mut app, Key::Down);
    let next = lit_id(&app);
    assert_ne!(next.as_deref(), Some("opencode-go/kimi-k3.1-pro"));
    list_comes(&mut app, 0, more(3));
    assert_eq!(lit_id(&app), next, "the one the arrows lit");
    assert_opened_on_the_lit_row(&app.rt, "with nine fewer above it");
}

#[test]
fn a_press_on_a_vendors_header_is_never_the_row_under_it() {
    let mut app = opened();
    let [x, y, w, h] = rect(&app.rt, "vendor");
    let under = app.rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("model-row-")));
    assert!(under.into_iter().any(|e| e.rect[1] < y + h / 2.0 && e.rect[1] + e.rect[3] > y + h / 2.0), "a row lies under the header");
    assert_eq!(cursor_over(&mut app.rt, "vendor"), Cursor::Default, "nothing to press");
    for px in [x + 40.0, x + w - 40.0] {
        press_at(&mut app, px, y + h / 2.0);
        assert_eq!((query(&app).as_deref(), picked(&app)), (Some(""), None), "at {px}");
        let lit = app.rt.elements().into_iter().filter(|e| e.hover > 0.0 && e.key.as_deref().is_some_and(|k| k.starts_with("model-row-")));
        assert_eq!(lit.filter_map(|e| e.key).collect::<Vec<_>>(), [""; 0], "no row looks pressable there");
    }
    let before = rect(&app.rt, &model_row(15))[1];
    app.rt.wheel(x + w / 2.0, y + h / 2.0, -100.0);
    settle(&mut app.rt);
    assert!(before - rect(&app.rt, &model_row(15))[1] > 50.0, "a wheel over it still moves the list");
    type_text(&mut app.rt, "kimi");
    assert_eq!((query(&app).as_deref(), box_text(&app.rt).as_str()), (Some("kimi"), "half a thought"), "the keys still go to the search");
}

#[test]
fn typing_narrows_the_list_and_enter_picks_its_first_match() {
    let mut app = opened();
    let whole = rect(&app.rt, MODEL_MENU);
    assert!(elements(&app.rt).has("model-effort") && elements(&app.rt).has("model-save"));
    type_text(&mut app.rt, "max 4");
    settle(&mut app.rt);
    assert_eq!((query(&app).as_deref(), names(&app)), (Some("max 4"), vec!["Qwen4 Max".to_owned()]));
    let tree = elements(&app.rt);
    assert_eq!((tree.text("query"), tree.text("found")), (Some("max 4"), Some("1 of 41")));
    assert_eq!(tree.text("id"), Some("opencode-go/qwen4-max"), "the lit row says its whole id");
    assert!(!tree.has("model-effort") && !tree.has("model-save"), "whose levels would they be?");
    assert_eq!(rect(&app.rt, MODEL_MENU), whole, "the panel holds still");
    assert_eq!(app.rt.state.session().chat_chip(false), "Kimi K3.1 Pro", "the chip still says what is chosen");

    bare(&mut app, Key::Right);
    key(&mut app, Key::Enter, Mods { cmd: true, logo: true, ..Mods::default() });
    assert_eq!((query(&app).as_deref(), picked(&app)), (Some("max 4"), None), "neither a level nor a default from the hidden foot");
    bare(&mut app, Key::Enter);
    assert_eq!(picked(&app).and_then(|p| p.model).as_deref(), Some("opencode-go/qwen4-max"));
    assert_eq!((query(&app), box_text(&app.rt).as_str()), (None, "half a thought"), "the panel closes, the draft as it was");
}

#[test]
fn rows_that_only_their_ids_explain_all_show_them() {
    let mut app = opened_on(every_cached());
    let ids =
        |app: &TestApp| app.rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("id")).filter_map(|e| e.text).collect::<Vec<_>>();
    type_text(&mut app.rt, "kimi k2");
    settle(&mut app.rt);
    assert_eq!((names(&app).len(), ids(&app)), (2, vec!["moonshotai/kimi-k2.6".to_owned()]), "their names say it, but for the lit one");
    bare(&mut app, Key::Escape);
    type_text(&mut app.rt, "moonshotai k2");
    settle(&mut app.rt);
    assert_eq!(ids(&app), ["moonshotai/kimi-k2.6", "moonshotai/kimi-k2.5"], "whose vendor is Moonshot AI");
}

#[test]
fn a_search_that_finds_nothing_says_so_and_esc_shows_all_again() {
    let mut app = opened();
    type_text(&mut app.rt, "mistral");
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    assert_eq!((tree.text("says"), tree.text("clears")), (Some("No model matches “mistral”."), Some("Esc clears it and shows all 41.")));
    bare(&mut app, Key::Enter);
    assert_eq!((query(&app).as_deref(), picked(&app)), (Some("mistral"), None));
    bare(&mut app, Key::Escape);
    assert_eq!((query(&app).as_deref(), names(&app).len()), (Some(""), 41));
    bare(&mut app, Key::Backspace);
    assert_eq!((query(&app).as_deref(), box_text(&app.rt).as_str()), (Some(""), "half a thought"));
    bare(&mut app, Key::Escape);
    assert_eq!(query(&app), None, "a second Esc closes it");
}

#[test]
fn a_paste_goes_to_the_search_and_a_picture_to_the_box() {
    let mut app = opened();
    let board = rune::clipboard::memory();
    app.rt.use_clipboard(&board);
    board.set_text("opencode-go/qwen3.8-max\n");
    cmd(&mut app.rt, 'v');
    settle(&mut app.rt);
    assert_eq!((query(&app).as_deref(), names(&app)), (Some("opencode-go/qwen3.8-max "), vec!["Qwen3.8 Max".to_owned()]));
    cmd(&mut app.rt, 'a');
    cmd(&mut app.rt, 'v');
    settle(&mut app.rt);
    assert_eq!(query(&app).as_deref(), Some("opencode-go/qwen3.8-max "), "over what ⌘A marked");
    assert_eq!(box_text(&app.rt), "half a thought");
    let image = ClipboardImage::from_rgba(1, 1, &[255; 4]).unwrap();
    app.rt.paste_content(ClipboardContent::default().with_image(image));
    app.pump_until("the picture attached", |rt| rt.state.session().chat.attachments.len() == 1);
    assert_eq!(query(&app), None, "the box took it");
}

#[test]
fn a_fields_keys_act_on_the_search_line_and_never_on_the_draft() {
    let mut app = opened();
    let command = |shift| Mods { cmd: true, logo: true, shift, ..Mods::default() };
    let control = Mods { ctrl: true, ..Mods::default() };
    let option = Mods { alt: true, ..Mods::default() };
    let deletes =
        [(Key::Delete, Mods::default()), (Key::Delete, option), (Key::Text("k".into()), control), (Key::Text("h".into()), control)];
    let edits = ['z', 'x', 'c'].map(|c| (Key::Command(c), command(false))).into_iter().chain([(Key::Command('z'), command(true))]);
    let lines = [Mods { shift: true, ..Mods::default() }, option].map(|mods| (Key::Enter, mods));
    let keys: Vec<(Key, Mods)> = deletes.into_iter().chain(edits).chain(lines).collect();
    for typed in ["", "kimi"] {
        // The caret at the draft's start, where a delete would take from it.
        app.rt.update(|s, _| s.session_mut().chat.draft.set_caret(0));
        type_text(&mut app.rt, typed);
        for (k, mods) in &keys {
            key(&mut app, k.clone(), *mods);
            assert_eq!((query(&app).as_deref(), box_text(&app.rt).as_str()), (Some(typed), "half a thought"), "{k:?} with {mods:?}");
        }
    }
    cmd(&mut app.rt, 'a');
    settle(&mut app.rt);
    assert_eq!(marks(&app, ccm_ui::tokens::palette(true).composer_selection), [("query".to_owned(), "kimi".to_owned())]);
    type_text(&mut app.rt, "qwen");
    settle(&mut app.rt);
    assert_eq!((query(&app).as_deref(), box_text(&app.rt).as_str()), (Some("qwen"), "half a thought"), "typed over what was marked");
    cmd(&mut app.rt, 'a');
    bare(&mut app, Key::Backspace);
    assert_eq!((query(&app).as_deref(), box_text(&app.rt).as_str()), (Some(""), "half a thought"));
    cmd(&mut app.rt, 'a');
    assert_eq!(query(&app).as_deref(), Some(""), "nothing to mark, and still the draft's never");
}

#[test]
fn what_an_input_method_writes_goes_to_the_search_line_as_typing_does() {
    let mut app = opened();
    let steps = app.rt.state.session().chat.draft.history_len();
    let write = |app: &mut TestApp, ime: Ime| {
        app.rt.ime(ime);
        settle(&mut app.rt);
        (elements(&app.rt).text("query").map(str::to_owned), query(app).unwrap_or_default(), box_text(&app.rt))
    };
    let line = |shown: &str, query: &str| (Some(shown.to_owned()), query.to_owned(), "half a thought".to_owned());
    let composing = |text: &str| Ime::Preedit(text.into(), None, Vec::new());
    assert_eq!(write(&mut app, composing("き")), line("き", ""), "shown while it composes");
    assert_eq!(write(&mut app, Ime::Commit("kimi".into())), line("kimi", "kimi"));
    // The draft's own caret and selection, wherever they are, are not where it goes.
    app.rt.update(|s, _| s.session_mut().chat.draft.set_selection(5, 6));
    assert_eq!(write(&mut app, Ime::Commit(" k3".into())), line("kimi k3", "kimi k3"));
    cmd(&mut app.rt, 'a');
    assert_eq!(write(&mut app, composing("く")), line("く", "kimi k3"), "over what is marked");
    assert_eq!(write(&mut app, Ime::Commit("qwen".into())), line("qwen", "qwen"));
    assert_eq!(app.rt.state.session().chat.draft.history_len(), steps, "nothing for ⌘Z to take back or bring back in the draft");
}

#[test]
fn what_an_input_method_writes_over_a_numbered_list_closes_it_as_a_letter_does() {
    let mut app = opened();
    bare(&mut app, Key::Tab);
    assert_eq!((app.rt.state.session().start_tab(), query(&app).as_deref()), (Some(Provider::Claude), Some("")));
    app.rt.ime(Ime::Commit("é".into()));
    settle(&mut app.rt);
    assert_eq!((query(&app), box_text(&app.rt).as_str()), (None, "half a thoughté"));
}

#[test]
fn what_a_search_finds_is_marked_in_names_vendors_and_ids() {
    let mut app = opened();
    let found = |app: &TestApp| marks(app, ccm_ui::tokens::palette(true).match_bg);
    assert_eq!(found(&app), []);
    type_text(&mut app.rt, "zen pickle");
    settle(&mut app.rt);
    let marked = [("name", "Zen"), ("label", "Pickle"), ("id", "pickle")].map(|(on, says)| (on.to_owned(), says.to_owned()));
    assert_eq!(found(&app), marked);
}

#[test]
fn an_id_too_long_for_its_row_keeps_both_ends_and_says_itself_whole_in_its_tooltip() {
    let mut app = opened_on(long_ids_cached());
    let shown = |app: &TestApp, key: &str| {
        let on_panel = app.rt.elements().into_iter().filter(|e| e.path.contains(MODEL_MENU));
        on_panel.into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap()
    };
    let fits = shown(&app, "id");
    assert_eq!((fits.text_cut, fits.help), (false, None), "one that fits needs no tooltip");
    type_text(&mut app.rt, "1214 tee");
    settle(&mut app.rt);
    let id = shown(&app, "id");
    assert_eq!((id.text_cut, id.help.as_deref()), (true, Some("openrouter/deepseek/deepseek-v4.1-flash-1214:tee")));
    let ends = app.rt.elements().into_iter().filter(|e| e.role == "mark" && e.path.contains("/id#")).filter_map(|e| e.text);
    assert_eq!(ends.collect::<Vec<_>>(), ["1214", "tee"], "what tells it from its likes stays in view");
    bare(&mut app, Key::Escape);
    type_text(&mut app.rt, "inkling");
    settle(&mut app.rt);
    assert_eq!((shown(&app, "label").text_cut, shown(&app, "id").text_cut), (false, true), "the id gives way to the name");
}

#[test]
fn a_search_holds_the_panels_height_through_a_window_made_smaller_and_larger() {
    let mut app = opened();
    let high = |app: &TestApp| rect(&app.rt, MODEL_MENU)[3];
    let resized = |app: &mut TestApp, size: (f32, f32)| {
        app.rt.set_viewport(size, SCALE);
        settle(&mut app.rt);
        high(app)
    };
    let whole = SIZES.map(|size| resized(&mut app, size));
    assert!(whole[0] > whole[2] + 100.0, "{whole:?}");
    for first in [0, 2] {
        resized(&mut app, SIZES[first]);
        type_text(&mut app.rt, "max 4");
        settle(&mut app.rt);
        for at in [first, 2, 1, 0, 2] {
            let now = resized(&mut app, SIZES[at]);
            assert!((now - whole[at]).abs() < 0.6, "begun at {:?}, {now} high at {:?}, not {}", SIZES[first], SIZES[at], whole[at]);
        }
        bare(&mut app, Key::Escape);
    }
}

#[test]
fn a_model_not_listed_is_never_said_to_have_no_levels() {
    let mut app = opened();
    let strip = |app: &TestApp| elements(&app.rt).text("strip-says").map(str::to_owned);
    bare(&mut app, Key::Escape);
    saved_default(&app, "openrouter/z-ai/glm-5.2", Some("high"));
    settle(&mut app.rt);
    option_p(&mut app);
    assert_eq!(app.rt.state.session().chat_chip(false), "glm-5.2 · high");
    assert_eq!(strip(&app).as_deref(), Some("OpenCode doesn't list glm-5.2, so its levels aren't known"));
    app.rt.set_viewport(ccm_ui::tokens::MIN_WINDOW, SCALE);
    settle(&mut app.rt);
    assert_eq!(strip(&app).as_deref(), Some("Levels not known"));
    type_text(&mut app.rt, "longcat");
    bare(&mut app, Key::Enter);
    option_p(&mut app);
    assert_eq!(strip(&app).as_deref(), Some("No effort setting"), "one it lists with none");
}

#[test]
fn a_small_window_drops_the_tab_hint_and_ids_and_puts_the_foot_on_one_line() {
    let mut app = opened();
    let shows = |app: &TestApp, says: &str| elements(&app.rt).texts_under(MODEL_MENU).contains(&says);
    let foot = |app: &TestApp| ["Tab", "New sessions:", "Save as default", "Save default"].map(|says| shows(app, says));
    assert_eq!((foot(&app), elements(&app.rt).has("id")), ([true, true, true, false], true));
    app.rt.set_viewport(ccm_ui::tokens::MIN_WINDOW, SCALE);
    settle(&mut app.rt);
    assert_eq!((foot(&app), elements(&app.rt).has("id")), ([false, false, false, true], false));
    for provider in [Provider::Claude, Provider::Agy, Provider::Codex] {
        bare(&mut app, Key::Tab);
        assert_eq!(app.rt.state.session().start_tab(), Some(provider));
        assert_eq!(foot(&app), [false, true, true, false], "{provider:?} keeps its footer");
    }
}

#[test]
fn default_is_the_first_level_and_undoes_a_pick() {
    let mut app = opened();
    let level = |app: &TestApp| picked(app).and_then(|p| p.effort);
    let help = app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some("level-default")).and_then(|e| e.help);
    assert_eq!(help.as_deref(), Some("The model's own level"));
    let help = app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some("model-save")).and_then(|e| e.help);
    assert_eq!(help.as_deref(), Some("Start new sessions on this provider, model and effort"));
    click(&mut app.rt, "level-high");
    settle(&mut app.rt);
    assert_eq!((level(&app).as_deref(), app.rt.state.session().chat_chip(false).as_str()), (Some("high"), "Kimi K3.1 Pro · high"));
    bare(&mut app, Key::Left);
    bare(&mut app, Key::Left);
    assert_eq!((level(&app).as_deref(), app.rt.state.session().chat_chip(false).as_str()), (Some("default"), "Kimi K3.1 Pro"));
}

#[test]
fn tab_clears_the_search_on_a_start_screen_and_in_a_session() {
    let mut app = opened();
    type_text(&mut app.rt, "kimi");
    bare(&mut app, Key::Tab);
    key(&mut app, Key::Tab, Mods { shift: true, ..Mods::default() });
    assert_eq!((app.rt.state.session().start_tab(), query(&app).as_deref()), (Some(Provider::OpenCode), Some("")));

    let mut app = super::opencode::seed("turns").start();
    first_send(&mut app, "Count to two in the shell");
    app.pump_until("the turn over", super::opencode::idle);
    click(&mut app.rt, "composer");
    option_p(&mut app);
    let all = names(&app).len();
    type_text(&mut app.rt, "nothing");
    settle(&mut app.rt);
    assert_eq!(names(&app).len(), 0);
    bare(&mut app, Key::Tab);
    assert_eq!((query(&app).as_deref(), names(&app).len()), (Some(""), all));
}
