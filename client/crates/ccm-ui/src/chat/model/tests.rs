//! `model.test.ts`'s chip, rows, effort steps and menu keys, and what a pick writes and sends, for Claude's efforts and
//! Agy's modes.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, ChatCommand, ChatInfo, ModelChoice};
use ccm_domain::backend::composer::Pick;
use rune::{Key, KeyEvent, Mods, PhysicalKeyCode};

use super::*;
use crate::chat::keys::Press;

const C: Provider = Provider::Claude;
const A: Provider = Provider::Agy;

fn model(id: &str, label: &str, efforts: &[&str]) -> ModelChoice {
    ModelChoice { id: id.into(), label: label.into(), efforts: efforts.iter().map(|e| e.to_string()).collect(), description: None }
}

/// `model.test.ts`'s MODELS: the Default row, the three aliases, and two older models.
fn models() -> Vec<ModelChoice> {
    vec![
        model("default", "Default (recommended)", &EFFORTS),
        model("opus", "Opus", &EFFORTS),
        model("sonnet", "Sonnet", &EFFORTS),
        model("haiku", "Haiku", &[]),
        model("claude-opus-4-6", "Opus 4.6", &["low", "medium", "high", "max"]),
        model("claude-haiku-4-5-20251001", "Haiku 4.5", &[]),
    ]
}

fn strs(l: &[&str]) -> Vec<String> {
    l.iter().map(|s| s.to_string()).collect()
}

fn pick(model: Option<&str>, effort: Option<&str>) -> Pick {
    Pick { model: model.map(str::to_string), effort: effort.map(str::to_string), at_ms: 1, ..Pick::default() }
}

#[test]
fn the_chip_names_what_answers_next() {
    let applied = Applied { model: Some("claude-sonnet-5-5".into()), effort: Some("high".into()), ..Applied::default() };
    let s = shown(C, Some(&applied), Some(&pick(Some("opus"), Some("low"))));
    assert_eq!(chip_text(C, &s, false), "sonnet-5-5 · high", "a running host's settings win");
    assert_eq!(chip_text(C, &s, true), "sonnet-5-5");
    let picked = shown(C, None, Some(&pick(Some("claude-opus-5-5-20261101"), Some("medium"))));
    assert_eq!(chip_text(C, &picked, false), "opus-5-5 · medium");
    assert_eq!(chip_text(C, &shown(C, None, Some(&pick(Some("sonnet"), None))), false), "sonnet");
    assert_eq!(chip_text(C, &shown(C, None, None), false), "Default model", "only before the CLI ever named its default");
    let unpicked = Shown { default_model: Some("claude-opus-5-5".into()), ..shown(C, None, None) };
    assert_eq!(chip_text(C, &unpicked, false), "opus-5-5", "nothing picked: the model the CLI runs it on");
    let picked_over = Shown { default_model: Some("claude-opus-5-5".into()), ..shown(C, None, Some(&pick(Some("sonnet"), None))) };
    assert_eq!(chip_text(C, &picked_over, false), "sonnet", "a pick wins over the default");
    let agy = Shown { model: Some("gemini-3-flash".into()), mode: Some("accept-edits".into()), ..Shown::default() };
    assert_eq!(chip_text(A, &agy, false), "gemini-3-flash · Accept edits");
    let plain = Shown { mode: Some("default".into()), ..agy };
    assert_eq!(chip_text(A, &plain, false), "gemini-3-flash");
    assert_eq!((chip_tooltip(C), chip_tooltip(A)), ("Model and effort (⌥P)", "Model and mode (⌥P)"));
    assert_eq!((chip_name(C), chip_name(A)), ("Model and effort", "Model and mode"), "the chip's accessible name follows its menu");
    assert_eq!(EFFORTS.iter().filter_map(|e| effort_glyph(e)).collect::<String>(), "○◐●◉◈");
}

#[test]
fn modes_come_from_claudes_list_or_agys_report() {
    let info = ChatInfo { modes: strs(&["default", "accept-edits", "plan"]), ..ChatInfo::default() };
    assert_eq!(modes(A, Some(&info)), ["default", "accept-edits", "plan"]);
    assert_eq!(modes(A, None), Vec::<String>::new());
    assert_eq!(modes(C, None), ["default", "acceptEdits", "plan", "bypassPermissions"]);
    assert_eq!(mode_label("acceptEdits"), "Accept edits");
    assert_eq!(mode_label("accept-edits"), "Accept edits");
    assert_eq!(mode_label("plan"), "Plan first");
    assert_eq!(mode_label("yolo_mode"), "Yolo mode");
}

#[test]
fn rows_add_the_model_in_use_the_cli_did_not_list() {
    let m = models();
    assert_eq!(menu_rows(&m, Some("opus")).len(), 6);
    assert_eq!(menu_rows(&m, Some("claude-haiku-4-5")).len(), 6, "an undated id names its dated row");
    let rows = menu_rows(&m, Some("claude-sonnet-4-5"));
    assert_eq!(rows.len(), 7);
    assert_eq!((rows[5].label.as_str(), rows[5].custom, rows[5].efforts.len()), ("sonnet-4-5", true, 5));
    let custom = menu_rows(&m, Some("opusplan"));
    assert_eq!((custom[5].value.as_str(), custom[5].efforts.len()), ("opusplan", 0));
    let short = menu_rows(&m[..2], Some("opusplan"));
    assert_eq!(short.last().map(|r| r.value.as_str()), Some("opusplan"), "after a short list");
    assert_eq!(current_row(&rows, &m, Some("claude-sonnet-4-5")), Some(5));
    assert_eq!(current_row(&rows, &m, Some("opus")), Some(1));
    assert_eq!(current_row(&rows, &m, None), Some(0), "nothing picked: the Default row");
    assert_eq!(current_row(&menu_rows(&m, Some("Opus 4.6")), &m, Some("Opus 4.6")), Some(4), "by its label");
    assert_eq!(visible_count(&menu_rows(&m, None), false), 5);
    assert_eq!(visible_count(&menu_rows(&m, None), true), 6);
    assert_eq!(visible_count(&rows, false), 6, "the custom row among the first");
    assert_eq!(visible_count(&menu_rows(&m[..2], None), false), 2);
}

#[test]
fn efforts_fit_and_step_within_what_a_model_takes() {
    let all = strs(&EFFORTS);
    let opus46 = strs(&["low", "medium", "high", "max"]);
    let e = Strip::Effort;
    assert_eq!(fit(e, &opus46, Some("xhigh")).as_deref(), Some("high"));
    assert_eq!(fit(e, &opus46, Some("max")).as_deref(), Some("max"));
    assert_eq!(fit(e, &[], Some("high")), None);
    assert_eq!(fit(e, &opus46, None), None);
    assert_eq!(fit(e, &strs(&["high"]), Some("low")), None);
    let step = |l: &[String], cur: Option<&str>, up: bool| step_level(e, l, cur, up);
    assert_eq!(step(&all, Some("high"), true).as_deref(), Some("xhigh"));
    assert_eq!(step(&all, Some("high"), false).as_deref(), Some("medium"));
    assert_eq!(step(&all, Some("max"), true).as_deref(), Some("max"));
    assert_eq!(step(&all, Some("low"), false).as_deref(), Some("low"));
    assert_eq!(step(&opus46, Some("high"), true).as_deref(), Some("max"));
    assert_eq!(step(&opus46, Some("xhigh"), true).as_deref(), Some("max"));
    assert_eq!(step(&opus46, Some("xhigh"), false).as_deref(), Some("high"));
    assert_eq!(step(&all, None, true).as_deref(), Some("medium"));
    assert_eq!(step(&[], None, true), None);
    let agy = strs(&["default", "accept-edits", "plan"]);
    assert_eq!(step_level(Strip::Mode, &agy, None, true).as_deref(), Some("default"));
    assert_eq!(step_level(Strip::Mode, &agy, Some("accept-edits"), true).as_deref(), Some("plan"));
    assert_eq!(fit(Strip::Mode, &agy, Some("plan")).as_deref(), Some("plan"));
    assert_eq!(fit(Strip::Mode, &agy, Some("yolo")), None);
}

fn key(k: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key: k, mods }
}

fn digit(n: &str) -> KeyEvent {
    key(Key::Text(n.into()), Mods::default())
}

fn act(menu: &Menu, rows: &[ModelRow], e: &KeyEvent, repeat: bool) -> Option<MenuAction> {
    menu_key(&Press { repeat, ..Press::bare(e) }, menu, rows, &Shown::default())
}

#[test]
fn menu_keys_pick_highlight_step_and_close() {
    let rows = menu_rows(&models(), None);
    let menu = Menu::open(&rows, Some(1), Part::Model);
    assert_eq!((menu.active, menu.more), (Some(1), false));
    let pick = |row, scope| Some(MenuAction::Pick { row, scope });
    assert_eq!(act(&menu, &rows, &digit("4"), false), pick(3, Scope::Default));
    let session = Menu { session_button: true, ..menu.clone() };
    assert_eq!(act(&session, &rows, &digit("4"), false), pick(3, Scope::Session));
    for n in ["0", "6"] {
        assert_eq!(act(&menu, &rows, &digit(n), false), Some(MenuAction::Swallow), "{n}");
    }
    assert_eq!(act(&Menu { more: true, ..menu.clone() }, &rows, &digit("6"), false), pick(5, Scope::Default));
    assert_eq!(act(&menu, &rows, &digit("4"), true), Some(MenuAction::Swallow), "a held number picks nothing");
    let none = Menu { active: None, ..menu.clone() };
    assert_eq!(act(&none, &rows, &key(Key::Down, Mods::default()), false), Some(MenuAction::Highlight(0)));
    assert_eq!(act(&none, &rows, &key(Key::Up, Mods::default()), false), Some(MenuAction::Highlight(5)), "More is a position");
    let on_more = Menu { active: Some(5), ..menu.clone() };
    assert_eq!(act(&on_more, &rows, &key(Key::Down, Mods::default()), true), Some(MenuAction::Highlight(0)), "wraps, repeats act");
    assert_eq!(act(&menu, &rows, &key(Key::Left, Mods::default()), false), Some(MenuAction::Step(false)));
    assert_eq!(act(&on_more, &rows, &key(Key::Right, Mods::default()), false), Some(MenuAction::Swallow));
    assert_eq!(act(&on_more, &rows, &key(Key::Enter, Mods::default()), false), Some(MenuAction::More));
    assert_eq!(act(&menu, &rows, &key(Key::Enter, Mods { ctrl: true, ..Mods::default() }), false), pick(1, Scope::Default));
    assert_eq!(act(&menu, &rows, &key(Key::Enter, Mods::default()), true), Some(MenuAction::Swallow));
    assert_eq!(act(&menu, &rows, &key(Key::Tab, Mods::default()), false), Some(MenuAction::SessionButton(true)));
    let shift = Mods { shift: true, ..Mods::default() };
    assert_eq!(act(&menu, &rows, &key(Key::Down, shift), false), Some(MenuAction::Highlight(2)), "Shift rides on the arrows");
    assert_eq!(act(&menu, &rows, &key(Key::Right, shift), false), Some(MenuAction::Step(true)));
    assert_eq!(act(&menu, &rows, &key(Key::Tab, shift), false), Some(MenuAction::Close { handled: false }), "no button to leave");
    assert_eq!(act(&session, &rows, &key(Key::Tab, shift), false), Some(MenuAction::SessionButton(false)));
    assert_eq!(act(&session, &rows, &key(Key::Text(" ".into()), Mods::default()), false), pick(1, Scope::Session));
    let alt = Mods { alt: true, ..Mods::default() };
    let p = key(Key::Text("π".into()), alt);
    let opt_p = |repeat| menu_key(&Press { code: Some(PhysicalKeyCode::KeyP), repeat, ..Press::bare(&p) }, &menu, &rows, &Shown::default());
    assert_eq!(opt_p(false), Some(MenuAction::Close { handled: true }));
    assert_eq!(opt_p(true), Some(MenuAction::Swallow));
    let cmd_opt_p = key(Key::Text("π".into()), Mods { cmd: true, logo: true, ..alt });
    let closed = menu_key(&Press { code: Some(PhysicalKeyCode::KeyP), ..Press::bare(&cmd_opt_p) }, &menu, &rows, &Shown::default());
    assert_eq!(closed, Some(MenuAction::Close { handled: false }));
    assert_eq!(closed.map(|a| a.handled()), Some(false), "the key goes on to the box");
    assert_eq!(act(&menu, &rows, &key(Key::Text("a".into()), Mods::default()), false), Some(MenuAction::Close { handled: false }));
    let bare_alt = key(Key::Modifier { modifier: rune::Modifier::AltLeft, pressed: true }, alt);
    assert_eq!(act(&menu, &rows, &bare_alt, false), None, "a bare ⌥ keeps it open");
    assert_eq!(act(&menu, &[], &digit("1"), false), Some(MenuAction::Close { handled: false }));
}

#[test]
fn stepping_keeps_its_level_across_rows_and_more_opens_in_place() {
    let m = models();
    let rows = menu_rows(&m, None);
    let row_levels = |i: usize| rows[i].efforts.clone();
    let saved = Shown { model: Some("sonnet".into()), effort: Some("xhigh".into()), ..Shown::default() };
    let menu = Menu::open(&rows, Some(2), Part::Model);
    let stepped = reduce(&menu, &MenuAction::Step(false), Strip::Effort, &row_levels, &saved, 5);
    assert_eq!(stepped.stepped.as_deref(), Some("high"));
    let moved = reduce(&stepped, &MenuAction::Highlight(4), Strip::Effort, &row_levels, &saved, 5);
    assert_eq!(moved.level_on(Strip::Effort, &rows[4].efforts, &saved).as_deref(), Some("high"), "held across rows");
    let haiku = Menu { active: Some(3), ..menu.clone() };
    assert_eq!(reduce(&haiku, &MenuAction::Step(true), Strip::Effort, &row_levels, &saved, 5), haiku, "no effort, no step");
    let at_max = Menu { stepped: Some("max".into()), ..menu.clone() };
    assert_eq!(reduce(&at_max, &MenuAction::Step(true), Strip::Effort, &row_levels, &saved, 5).stepped.as_deref(), Some("max"));
    let unknown = Shown::default();
    assert_eq!(reduce(&menu, &MenuAction::Step(true), Strip::Effort, &row_levels, &unknown, 5).stepped.as_deref(), Some("medium"));
    let session = Menu { session_button: true, ..menu.clone() };
    assert!(!reduce(&session, &MenuAction::Highlight(5), Strip::Effort, &row_levels, &saved, 5).session_button, "onto More");
    assert!(reduce(&menu, &MenuAction::More, Strip::Effort, &row_levels, &saved, 5).more);
    let far = Menu::open(&rows, Some(5), Part::Model);
    assert!(far.more, "opened on a row past the first five");
}

#[test]
fn a_pick_writes_the_session_sends_what_changed_and_saves_the_default() {
    let m = models();
    let rows = menu_rows(&m, None);
    let applied = Shown { model: Some("opus".into()), effort: Some("medium".into()), ..Shown::default() };
    let menu = Menu::open(&rows, Some(1), Part::Model);
    let choose = |menu: &Menu, row: usize| {
        choice(menu, row, &rows, &rows[row].efforts, C, Scope::Default, &applied).unwrap_or_else(|| panic!("row {row}"))
    };
    let same = choose(&menu, 1);
    let next = pick_of(None, &same, C, 5);
    assert_eq!(commands(&same, &next, &rows[1].efforts, &applied, C), [], "unchanged sends nothing");
    let sonnet = choose(&menu, 2);
    let next = pick_of(Some(&pick(None, Some("high"))), &sonnet, C, 5);
    assert_eq!((next.model.as_deref(), next.effort.as_deref(), next.at_ms), (Some("sonnet"), Some("high"), 5), "keeps the pick's effort");
    let set_model = ChatCommand::SetModel { model: Some("sonnet".into()) };
    let set_high = ChatCommand::SetEffort { effort: Some("high".into()) };
    assert_eq!(commands(&sonnet, &next, &rows[2].efforts, &applied, C), [set_model.clone(), set_high.clone()]);
    assert_eq!(commands(&sonnet, &pick_of(None, &sonnet, C, 5), &rows[2].efforts, &applied, C), [set_model]);
    let effort_only = Menu { part: Part::Effort, stepped: Some("high".into()), ..menu.clone() };
    let own_row = choose(&effort_only, 1);
    assert_eq!(own_row.model, None, "/effort's own row changes only the effort");
    let next = pick_of(Some(&pick(Some("opus"), None)), &own_row, C, 5);
    assert_eq!((next.model.as_deref(), next.effort.as_deref()), (Some("opus"), Some("high")));
    assert_eq!(commands(&own_row, &next, &rows[1].efforts, &applied, C), [set_high]);
    let haiku = choose(&menu, 3);
    let next = pick_of(Some(&pick(None, Some("high"))), &haiku, C, 5);
    assert_eq!(commands(&haiku, &next, &rows[3].efforts, &applied, C), [ChatCommand::SetModel { model: Some("haiku".into()) }]);
    let stepped = Menu { stepped: Some("xhigh".into()), ..menu.clone() };
    assert_eq!(choose(&stepped, 4).level.as_deref(), Some("high"), "fitted to Opus 4.6");
    assert_eq!(default_pick(&pick(Some("opus"), Some("max"))), Some(pick(Some("opus"), None)), "max is never saved");
    assert_eq!(default_pick(&pick(None, Some("max"))), None);
    assert_eq!(default_pick(&pick(Some("opus"), Some("xhigh"))), Some(pick(Some("opus"), Some("xhigh"))));
}

#[test]
fn an_agy_pick_sets_the_model_and_mode() {
    let m = vec![model("gemini-3-pro-high", "Gemini 3 Pro (high)", &[]), model("gemini-3-flash", "Gemini 3 Flash", &[])];
    let rows = menu_rows(&m, Some("gemini-3-flash"));
    let modes = strs(&["default", "accept-edits", "plan"]);
    let menu = Menu { stepped: Some("plan".into()), ..Menu::open(&rows, current_row(&rows, &m, Some("gemini-3-flash")), Part::Model) };
    let Some(c) = choice(&menu, 0, &rows, &modes, A, Scope::Session, &Shown::default()) else { panic!("a choice") };
    let next = pick_of(None, &c, A, 9);
    assert_eq!((next.model.as_deref(), next.mode.as_deref(), next.effort.as_deref()), (Some("gemini-3-pro-high"), Some("plan"), None));
    let applied = Shown { model: Some("gemini-3-flash".into()), mode: Some("default".into()), ..Shown::default() };
    let sent = commands(&c, &next, &modes, &applied, A);
    assert_eq!(sent, [ChatCommand::SetModel { model: Some("gemini-3-pro-high".into()) }, ChatCommand::SetMode { mode: "plan".into() }]);
    assert_eq!(levels(A, &rows[0], &modes), modes.as_slice());
    assert_eq!(levels(C, &rows[0], &modes), [] as [String; 0]);
}

#[test]
fn slash_model_opens_the_menu_and_the_menus_words() {
    assert_eq!(model_command("/model", C), Some(Part::Model));
    assert_eq!(model_command("  /effort \n", C), Some(Part::Effort));
    assert_eq!(model_command("/effort", A), None, "Agy has no effort");
    for text in ["/model sonnet", "/effort low", "/fast", "/models"] {
        assert_eq!(model_command(text, C), None, "{text}");
    }
    let rows = menu_rows(&models(), None);
    assert_eq!(strip_line(C, None, &[]).as_deref(), Some("Effort: highlight a model to see its levels"));
    assert_eq!(strip_line(C, Some(&rows[3]), &[]).as_deref(), Some("Haiku has no effort setting"));
    assert_eq!(strip_line(C, Some(&rows[1]), &rows[1].efforts), None);
    assert_eq!(level_label(Strip::Effort, "medium"), "◐ medium");
    assert_eq!(level_label(Strip::Mode, "accept-edits"), "Accept edits");
    assert_eq!(more_label(1), "More models (1)");
    assert_eq!(no_models_line(A), "Antigravity hasn't reported its models yet. Send a message, then try again.");
    assert_eq!(running_line(C), "Claude is working: a change applies from its next step.");
    assert_eq!(
        keys_line(C, false, false),
        "A number or Enter saves as your default for new sessions · Tab for this session only · ← / → effort · Esc to cancel"
    );
    assert_eq!(
        keys_line(C, false, true),
        "A number or Enter saves as your default for new sessions · Tab for this session only · ← / → effort · U ultracode · Esc to cancel"
    );
    assert_eq!(keys_line(A, true, false), "A number or Enter switches this session only · Tab to go back · Esc to cancel");
}

#[test]
fn the_max_note_keeps_room_only_while_a_shown_row_is_on_max() {
    let rows = menu_rows(&models(), None);
    let menu = Menu::open(&rows, Some(0), Part::Model);
    let on = |effort: &str| Shown { effort: Some(effort.into()), ..Shown::default() };
    assert!(!menu.max_shown(&rows, &on("high")), "rows that only offer max leave no room");
    assert!(menu.max_shown(&rows, &on("max")));
    let stepped = Menu { stepped: Some(MAX.into()), ..menu.clone() };
    assert!(stepped.max_shown(&rows, &on("high")));
    let haikus: Vec<ModelRow> = rows.iter().filter(|r| r.efforts.is_empty()).cloned().collect();
    assert_eq!(haikus.len(), 2);
    assert!(!stepped.max_shown(&haikus, &on("max")), "no row here takes max");
}

#[test]
fn ultracode_shows_on_the_chip_and_is_offered_only_where_claude_offers_it() {
    let applied = |ultracode| Applied { model: Some("claude-opus-5-5".into()), effort: Some("high".into()), mode: None, ultracode };
    let on = shown(C, Some(&applied(Some(true))), None);
    assert_eq!(chip_text(C, &on, false), "opus-5-5 · high · ultracode");
    assert_eq!(chip_text(C, &on, true), "opus-5-5", "the model alone when narrow");
    assert_eq!(shown(C, Some(&applied(None)), Some(&Pick { ultracode: Some(true), ..pick(None, None) })).ultracode, None, "not offered");
    let picked = Pick { ultracode: Some(true), ..pick(Some("opus"), None) };
    assert_eq!(chip_text(C, &shown(C, None, Some(&picked)), false), "opus · ultracode", "no host: the pick's");
    assert_eq!(shown(C, Some(&Applied::default()), None).ultracode, Some(false), "a host yet to say: off, offered");
    assert_eq!(shown(A, Some(&applied(Some(true))), Some(&picked)).ultracode, None, "Agy has none");
}

#[test]
fn u_stages_ultracode_and_a_pick_sends_it_after_the_effort_for_this_session_only() {
    let rows = menu_rows(&models(), None);
    let applied = Shown { model: Some("opus".into()), effort: Some("medium".into()), ultracode: Some(false), ..Shown::default() };
    let menu = Menu::open(&rows, Some(1), Part::Model);
    let u = key(Key::Text("u".into()), Mods::default());
    let press = |e: &KeyEvent, repeat: bool, shown: &Shown| menu_key(&Press { repeat, ..Press::bare(e) }, &menu, &rows, shown);
    assert_eq!(press(&u, false, &applied), Some(MenuAction::Ultracode));
    assert_eq!(press(&u, true, &applied), Some(MenuAction::Swallow), "a held U flips it once");
    let close = Some(MenuAction::Close { handled: false });
    assert_eq!(press(&u, false, &Shown { ultracode: None, ..applied.clone() }), close, "not offered: U is typing");
    assert_eq!(press(&key(Key::Text("u".into()), Mods { cmd: true, ..Mods::default() }), false, &applied), close);
    let row_levels = |i: usize| rows[i].efforts.clone();
    let on = reduce(&menu, &MenuAction::Ultracode, Strip::Effort, &row_levels, &applied, 5);
    assert_eq!((on.toggled, on.ultracode_on(&applied)), (Some(true), Some(true)));
    let choose = |menu: &Menu, row: usize, shown: &Shown| {
        choice(menu, row, &rows, &rows[row].efforts, C, Scope::Default, shown).unwrap_or_else(|| panic!("{row}"))
    };
    let toggled = choose(&on, 1, &applied);
    let next = pick_of(None, &toggled, C, 5);
    assert_eq!(next.ultracode, Some(true));
    let set_on = ChatCommand::SetUltracode { on: true };
    assert_eq!(commands(&toggled, &next, &rows[1].efforts, &applied, C), std::slice::from_ref(&set_on), "a toggle alone");
    let kept = Shown { ultracode: Some(true), ..applied.clone() };
    let stepped = choose(&Menu { stepped: Some("high".into()), ..menu.clone() }, 1, &kept);
    let sent = commands(&stepped, &pick_of(None, &stepped, C, 5), &rows[1].efforts, &kept, C);
    assert_eq!(sent, [ChatCommand::SetEffort { effort: Some("high".into()) }, set_on], "again after the effort, which turns it off");
    let unchanged = choose(&on, 1, &kept);
    assert_eq!(commands(&unchanged, &pick_of(None, &unchanged, C, 5), &rows[1].efforts, &kept, C), [], "on and on: nothing");
    let cleared = choose(&reduce(&menu, &MenuAction::Ultracode, Strip::Effort, &row_levels, &kept, 5), 1, &kept);
    assert_eq!(commands(&cleared, &pick_of(None, &cleared, C, 5), &rows[1].efforts, &kept, C), [ChatCommand::SetUltracode { on: false }]);
    let offered_none = choose(&on, 1, &Shown { ultracode: None, ..applied.clone() });
    assert_eq!(pick_of(Some(&next), &offered_none, C, 6).ultracode, Some(true), "not offered: the pick keeps its own");
    assert_eq!(default_pick(&next), Some(Pick { ultracode: None, ..next.clone() }), "never saved as a default");
}

#[test]
fn a_menu_left_alone_follows_ultracode_as_it_answers_and_a_pick_never_undoes_it() {
    let rows = menu_rows(&models(), None);
    let (off, on) = (
        Shown { model: Some("opus".into()), ultracode: Some(false), ..Shown::default() },
        Shown { model: Some("opus".into()), ultracode: Some(true), ..Shown::default() },
    );
    let menu = Menu::open(&rows, Some(1), Part::Model);
    assert_eq!((menu.ultracode_on(&off), menu.ultracode_on(&on)), (Some(false), Some(true)), "drawn from what answers now");
    assert_eq!(menu.ultracode_on(&Shown { ultracode: None, ..on.clone() }), None, "hidden once the CLI offers none");
    for (opened, now) in [(&off, &on), (&on, &off)] {
        let enter = choice(&menu, 1, &rows, &rows[1].efforts, C, Scope::Default, now).unwrap_or_else(|| panic!("a choice"));
        assert_eq!(enter.ultracode, None, "nothing staged");
        assert_eq!(commands(&enter, &pick_of(None, &enter, C, 5), &rows[1].efforts, now, C), [], "opened {opened:?}");
        assert_eq!(pick_of(None, &enter, C, 5).ultracode, None, "the pick stores only a staged ultracode");
    }
    let staged = reduce(&menu, &MenuAction::Ultracode, Strip::Effort, &|i| rows[i].efforts.clone(), &on, 5);
    let gone = choice(&staged, 1, &rows, &rows[1].efforts, C, Scope::Default, &Shown { ultracode: None, ..on.clone() });
    assert_eq!(gone.map(|c| c.ultracode), Some(None), "a staged toggle the CLI stopped offering is not sent");
}

#[test]
fn u_toggles_ultracode_in_either_case_and_by_position_on_a_layout_without_latin_letters() {
    let rows = menu_rows(&models(), None);
    let menu = Menu::open(&rows, Some(1), Part::Model);
    let offered = Shown { ultracode: Some(false), ..Shown::default() };
    let press = |p: Press| menu_key(&p, &menu, &rows, &offered);
    let caps = key(Key::Text("U".into()), Mods::default());
    assert_eq!(press(Press::bare(&caps)), Some(MenuAction::Ultracode), "Caps Lock types U with no Shift");
    let caps_located = Press { code: Some(PhysicalKeyCode::KeyU), base: Some('u'), ..Press::bare(&caps) };
    assert_eq!(press(caps_located), Some(MenuAction::Ultracode));
    let russian = key(Key::Text("г".into()), Mods::default());
    let on_russian = Press { code: Some(PhysicalKeyCode::KeyU), base: Some('г'), ..Press::bare(&russian) };
    assert_eq!(press(on_russian), Some(MenuAction::Ultracode), "the U key by position");
    let dvorak = key(Key::Text("g".into()), Mods::default());
    let on_dvorak = Press { code: Some(PhysicalKeyCode::KeyU), base: Some('g'), ..Press::bare(&dvorak) };
    assert_eq!(press(on_dvorak), Some(MenuAction::Close { handled: false }), "a Latin layout's own g types");
    let shifted = key(Key::Text("U".into()), Mods { shift: true, ..Mods::default() });
    assert_eq!(press(Press::bare(&shifted)), Some(MenuAction::Close { handled: false }), "⇧U types");
}
