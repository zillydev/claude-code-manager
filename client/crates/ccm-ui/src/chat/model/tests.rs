//! The model chip, the panel's rows, effort steps and keys, with what a live change writes and sends and what ⌘↵ saves,
//! for Claude's recorded model list, Agy's collapsed one, Codex's `model/list` and OpenCode's, whose rows go by vendor
//! under a search line.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, CLAUDE_EFFORTS, ChatCommand, ChatInfo, ModelChoice};
use ccm_domain::backend::composer::{ComposerDoc, Pick, default_key};
use ccm_domain::backend::transcript::{Turn, TurnKind};
use rune::{Key, KeyEvent, Mods, PhysicalKeyCode};

use super::*;
use crate::chat::keys::Press;

const C: Provider = Provider::Claude;
const A: Provider = Provider::Agy;
const X: Provider = Provider::Codex;
const O: Provider = Provider::OpenCode;

fn model(id: &str, label: &str, efforts: &[&str]) -> ModelChoice {
    ModelChoice { id: id.into(), label: label.into(), efforts: strs(efforts), ..ModelChoice::default() }
}

fn claude(id: &str, resolved: &str, label: &str, about: &str, efforts: &[&str]) -> ModelChoice {
    ModelChoice { resolved: Some(resolved.into()), description: Some(about.into()), ..model(id, label, efforts) }
}

/// Claude 2.1.340's `initialize` models (`model-settings.jsonl`), the first eight.
fn models() -> Vec<ModelChoice> {
    vec![
        claude("default", "claude-opus-5-5", "Default (recommended)", "Opus 5.5 · Best for everyday, complex tasks", &CLAUDE_EFFORTS),
        claude("opus", "claude-opus-5-5", "Opus 5.5", "For complex work and everyday tasks", &CLAUDE_EFFORTS),
        claude("fable", "claude-fable-5-2", "Fable 5.2", "For your toughest challenges", &CLAUDE_EFFORTS),
        claude("sonnet", "claude-sonnet-5-5", "Sonnet 5.5", "Most efficient for simpler tasks", &CLAUDE_EFFORTS),
        claude("haiku", "claude-haiku-5-5", "Haiku 5.5", "Fastest for quick answers", &CLAUDE_EFFORTS),
        claude("claude-fable-5-1", "claude-fable-5-1", "Fable 5.1", "Most capable for your hardest tasks", &CLAUDE_EFFORTS),
        claude("claude-haiku-4-5-20251001", "claude-haiku-4-5-20251001", "Haiku 4.5", "Fastest for quick answers", &[]),
        claude("claude-opus-4-6", "claude-opus-4-6", "Opus 4.6", "Best for everyday, complex tasks", &["low", "medium", "high", "max"]),
    ]
}

/// codex-cli 0.175.0's `model/list`, the first and the last: six levels at `low` by default, five at `medium`.
fn codex_models() -> Vec<ModelChoice> {
    let codex = |id: &str, label: &str, efforts: &[&str], default: &str| ModelChoice {
        default_effort: Some(default.into()),
        ..model(id, label, efforts)
    };
    vec![codex("gpt-6.2-sol", "GPT-6.2-Sol", &EFFORTS[1..7], "low"), codex("gpt-5.6-luna", "GPT-5.6-Luna", &CLAUDE_EFFORTS, "medium")]
}

/// agy 1.5.27's models, collapsed: one row per model, its levels as efforts.
fn agy_models() -> Vec<ModelChoice> {
    vec![
        model("gemini-4-neon", "Gemini 4 Neon", &["low", "medium", "high", "xhigh"]),
        model("gemini-4-carbon", "Gemini 4 Carbon", &["low", "medium", "high"]),
        model("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", &[]),
    ]
}

/// Two models OpenCode 2.6.7 lists side by side.
const DATED: &str = "anthropic/claude-haiku-4-5-20251001";
const UNDATED: &str = "anthropic/claude-haiku-4-5";

/// OpenCode 2.6.7's models, each of a vendor's; its own `default` goes before a model's levels.
fn opencode_models() -> Vec<ModelChoice> {
    let of = |vendor: &str, default: Option<&str>, m: ModelChoice| ModelChoice {
        vendor: Some(vendor.into()),
        default_effort: default.map(str::to_owned),
        ..m
    };
    vec![
        of("Anthropic", Some("default"), model("anthropic/claude-opus-5-5", "Claude Opus 5.5", &["default", "high", "max"])),
        of("Anthropic", Some("default"), model(DATED, "Claude Haiku 4.5", &["default", "high", "max"])),
        of("Anthropic", Some("default"), model(UNDATED, "Claude Haiku 4.5 (latest)", &["default", "high", "max"])),
        of("OpenCode Zen", None, model("opencode/big-pickle", "Big Pickle", &[])),
    ]
}

/// What OpenCode 2.6.7 lists for its own two vendors.
pub(super) fn own_vendors() -> Vec<ModelChoice> {
    let lines = include_str!("../../../tests/support/opencode-models.txt").lines();
    let of = |line: &str| match line.split('\t').collect::<Vec<_>>()[..] {
        [vendor, id, label, levels] => {
            let levels: Vec<&str> = levels.split_whitespace().collect();
            ModelChoice { vendor: Some(vendor.into()), ..model(id, label, &levels) }
        }
        _ => panic!("four parts: {line}"),
    };
    lines.map(of).collect()
}

fn strs(l: &[&str]) -> Vec<String> {
    l.iter().map(|s| s.to_string()).collect()
}

fn pick(model: Option<&str>, effort: Option<&str>) -> Pick {
    Pick { model: model.map(str::to_string), effort: effort.map(str::to_string), at_ms: 1, ..Pick::default() }
}

#[test]
fn the_chip_names_the_resolved_model_never_a_bare_alias() {
    let m = models();
    let applied = Applied { model: Some("claude-sonnet-5-5".into()), effort: Some("high".into()), ..Applied::default() };
    let s = shown(C, Some(&applied), Some(&pick(Some("opus"), Some("low"))));
    assert_eq!(chip_text(&m, &s, false), "Sonnet 5.5 · high", "a running host's settings win");
    assert_eq!(chip_text(&m, &s, true), "Sonnet 5.5");
    let opus = shown(C, None, Some(&pick(Some("opus"), Some("medium"))));
    assert_eq!(chip_text(&m, &opus, false), "Opus 5.5 · medium", "the alias by the model it resolves to");
    assert_eq!(chip_text(&[], &opus, false), "Opus · medium", "before any info the alias is not guessed at");
    let dated = shown(C, None, Some(&pick(Some("claude-opus-5-5-20261101"), None)));
    assert_eq!(chip_text(&[], &dated, false), "Opus 5.5", "an unlisted id read as a name");
    assert_eq!(chip_text(&m, &shown(C, None, None), false), "Opus 5.5", "nothing picked: the default row's model");
    assert_eq!(chip_text(&[], &shown(C, None, None), false), "Default model", "only while nothing names a model");
    let unpicked = Shown { default_model: Some("claude-fable-5-2".into()), ..shown(C, None, None) };
    assert_eq!(chip_text(&[], &unpicked, false), "Fable 5.2", "the model the CLI runs it on");
    let default_picked = Shown { default_model: Some("claude-opus-5-5".into()), ..shown(C, None, Some(&pick(Some("default"), None))) };
    assert_eq!(chip_text(&[], &default_picked, false), "Opus 5.5", "the default row is the CLI's default");
    let old_cache = vec![model("opus", "Opus", &CLAUDE_EFFORTS)];
    assert_eq!(chip_text(&old_cache, &opus, false), "Opus · medium", "a list from before `resolved`: its label");
    assert_eq!((CHIP_TOOLTIP, CHIP_NAME), ("Model and effort (⌥P)", "Model and effort"));
    assert_eq!(EFFORTS, ["minimal", "low", "medium", "high", "xhigh", "max", "ultra", "persistent"]);
    assert_eq!(EFFORTS.iter().filter_map(|e| effort_glyph(e)).collect::<String>(), "◌○◐●◉◈❖∞");
    assert_eq!(effort_glyph("zany"), None, "a level outside EFFORTS draws no glyph");
}

#[test]
fn an_unpicked_codex_session_shows_its_models_default_level() {
    let m = codex_models();
    let unpicked = Shown { default_model: Some("gpt-6.2-sol".into()), ..shown(X, None, None) }.with_model_defaults(X, &m);
    assert_eq!((unpicked.effort.as_deref(), unpicked.level()), (None, Some("low")), "shown, never picked");
    assert_eq!(chip_text(&m, &unpicked, false), "GPT-6.2-Sol · low");
    let luna = shown(X, None, Some(&pick(Some("gpt-5.6-luna"), None))).with_model_defaults(X, &m);
    assert_eq!(chip_text(&m, &luna, false), "GPT-5.6-Luna · medium", "the picked model's own default");
    let picked = shown(X, None, Some(&pick(Some("gpt-6.2-sol"), Some("ultra")))).with_model_defaults(X, &m);
    assert_eq!(chip_text(&m, &picked, false), "GPT-6.2-Sol · ultra", "a pick wins");
    assert_eq!(shown(X, None, None).ultracode, None, "Codex has no ultracode");
    let info = ChatInfo { provider: X, models: m.clone(), default_model: Some("gpt-6.2-sol".into()), ..ChatInfo::default() };
    assert_eq!(default_text(X, None, Some(&info)), "GPT-6.2-Sol · low", "the footer names the default level too");
    let claude = Shown { default_model: Some("claude-opus-5-5".into()), ..shown(C, None, None) }.with_model_defaults(C, &models());
    assert_eq!(claude.level(), None, "Claude says no default level");
}

#[test]
fn an_opencode_model_shows_a_level_only_when_one_is_picked_and_its_vendor_never() {
    let m = opencode_models();
    let chip = |p: Option<Pick>| {
        let s = Shown { default_model: Some("anthropic/claude-opus-5-5".into()), ..shown(O, None, p.as_ref()) };
        let s = s.normalized(O, &m).with_model_defaults(O, &m);
        (s.level().map(str::to_owned), chip_text(&m, &s, false))
    };
    let at = |level: &str, says: &str| (Some(level.to_owned()), says.to_owned());
    assert_eq!(chip(None), at("default", "Claude Opus 5.5"), "the strip stands on `default`, which goes unsaid");
    assert_eq!(chip(Some(pick(Some("anthropic/claude-opus-5-5"), Some("default")))), at("default", "Claude Opus 5.5"));
    assert_eq!(chip(Some(pick(Some("anthropic/claude-opus-5-5"), Some("max")))), at("max", "Claude Opus 5.5 · max"));
    assert_eq!(chip(Some(pick(Some("opencode/big-pickle"), None))), (None, "Big Pickle".into()), "no levels at all");
    assert_eq!(chip(Some(pick(Some("xai/grok-5"), None))).1, "Grok 5", "one no list names: the model alone");
    assert_eq!(chip(Some(pick(Some("openrouter/z-ai/glm-5.2"), None))).1, "glm-5.2", "whatever its vendor resells");
    let (ultracode, fast) = (shown(O, None, None).ultracode, shown(O, None, None).fast);
    assert_eq!((ultracode, fast), (None, None), "neither is OpenCode's");
}

#[test]
fn a_dated_opencode_model_is_never_taken_for_the_undated_one() {
    let m = opencode_models();
    let said = |id: &str| Applied { model: Some(id.into()), ..Applied::default() };
    for (id, other, name) in [(DATED, UNDATED, "Claude Haiku 4.5 · max"), (UNDATED, DATED, "Claude Haiku 4.5 (latest) · max")] {
        let rows = menu_rows(&m, Some(id));
        assert_eq!(rows.len(), m.len(), "{id} is listed");
        let picked = pick(Some(id), Some("max"));
        let s = shown(O, None, Some(&picked)).with_model_defaults(O, &m);
        assert_eq!(chip_text(&m, &s, false), name);
        let ticked = current_row(&rows, Some(id), None);
        assert_eq!(ticked.map(|at| rows[at].value.as_str()), Some(id), "the row ticked");
        let to_other = rows.iter().position(|r| r.value == other).unwrap();
        let max = ChatCommand::SetEffort { effort: Some("max".into()) };
        assert_eq!(
            sent(live(&Change::Model(to_other), &rows, ticked, &s, 5)),
            [ChatCommand::SetModel { model: Some(other.into()) }, max],
            "from {id}"
        );
        assert_eq!(saved(&rows, ticked, &s, 5).model.as_deref(), Some(id));
        assert_eq!(ran_on(id, None, &m).model.as_deref(), Some(id));
        assert!(answers(&picked, &said(id), &m) && !answers(&picked, &said(other), &m), "{other} answered the pick before");
    }
}

#[test]
fn a_default_level_is_stepped_and_pressed_from_where_it_shows() {
    let m = codex_models();
    let rows = menu_rows(&m, None);
    let unpicked = Shown { default_model: Some("gpt-6.2-sol".into()), ..shown(X, None, None) }.with_model_defaults(X, &m);
    let ticked = current_row(&rows, None, unpicked.default_model.as_deref());
    assert_eq!(ticked, Some(0));
    assert_eq!(sent(live(&Change::Step(true), &rows, ticked, &unpicked, 1)), [ChatCommand::SetEffort { effort: Some("medium".into()) }]);
    assert_eq!(live(&Change::Effort("low".into()), &rows, ticked, &unpicked, 1), None, "already the level shown");
    assert_eq!(
        sent(live(&Change::Effort("ultra".into()), &rows, ticked, &unpicked, 1)),
        [ChatCommand::SetEffort { effort: Some("ultra".into()) }]
    );
    let to_luna = live(&Change::Model(1), &rows, ticked, &unpicked, 1).unwrap_or_else(|| panic!("a change"));
    assert_eq!(to_luna.pick.effort, None, "the next model runs at its own default");
    assert_eq!(saved(&rows, ticked, &unpicked, 1).effort, None, "⌘↵ keeps the default a default");
}

#[test]
fn an_agy_chip_names_its_label_and_a_leveled_id_reads_as_its_model_and_effort() {
    let m = agy_models();
    let applied =
        Applied { model: Some("gemini-4-neon".into()), effort: Some("high".into()), mode: Some("plan".into()), ..Applied::default() };
    assert_eq!(chip_text(&m, &shown(A, Some(&applied), None), false), "Gemini 4 Neon · high", "no mode on the chip");
    let leveled = shown(A, None, Some(&pick(Some("gemini-4-carbon-medium"), None))).normalized(A, &m);
    assert_eq!((leveled.model.as_deref(), leveled.effort.as_deref()), (Some("gemini-4-carbon"), Some("medium")));
    assert_eq!(chip_text(&m, &leveled, false), "Gemini 4 Carbon · medium");
    let kept = shown(A, None, Some(&pick(Some("gemini-4-carbon-medium"), Some("low")))).normalized(A, &m);
    assert_eq!(kept.effort.as_deref(), Some("low"), "the pick's own effort wins");
    let claude_id = shown(C, None, Some(&pick(Some("claude-x-high"), None))).normalized(C, &[]);
    assert_eq!(claude_id.model.as_deref(), Some("claude-x-high"), "only Agy ids carry a level");
    assert_eq!(shown(A, Some(&applied), None).ultracode, None, "Agy has no ultracode");
}

#[test]
fn rows_join_claudes_aliases_of_one_model_and_name_it_by_its_resolved_name() {
    let m = models();
    let rows = menu_rows(&m, None);
    let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels, ["Opus 5.5", "Fable 5.2", "Sonnet 5.5", "Haiku 5.5", "Fable 5.1", "Haiku 4.5", "Opus 4.6"]);
    assert_eq!((rows[0].value.as_str(), rows[0].ids.clone()), ("opus", strs(&["opus", "default"])), "default joins opus");
    assert_eq!(rows[0].description.as_deref(), Some("For complex work and everyday tasks"));
    let alone = menu_rows(&[m[0].clone(), m[2].clone()], None);
    assert_eq!((alone[0].value.as_str(), alone[0].label.as_str()), ("default", "Opus 5.5"), "nothing else resolves to it");
    assert_eq!(alone[0].description.as_deref(), Some("Best for everyday, complex tasks"), "its leading name dropped");
    assert_eq!(current_row(&rows, None, None), Some(0), "nothing picked: the row default joined");
    assert_eq!(current_row(&rows, Some("default"), None), Some(0));
    assert_eq!(current_row(&rows, Some("claude-sonnet-5-5"), None), Some(2), "a host's resolved id");
    assert_eq!(current_row(&rows, Some("claude-haiku-4-5"), None), Some(5), "an undated id names its dated row");
    assert_eq!(current_row(&rows, Some("Opus 4.6"), None), Some(6), "by its label");
    let agy = menu_rows(&agy_models(), None);
    assert_eq!(agy.len(), 3);
    assert_eq!(current_row(&agy, None, Some("gemini-4-carbon")), Some(1), "Agy has no default row: its default model");
}

/// A user's settings run Haiku unpicked while `default` (joined to Opus) resolves to Opus: the panel ticks what the chip
/// names, and Opus is a change, not the ticked row.
#[test]
fn an_unpicked_session_ticks_the_model_the_cli_runs_and_opus_is_a_change() {
    let rows = menu_rows(&models(), None);
    let on = Shown { default_model: Some("claude-haiku-5-5".into()), ultracode: Some(false), ..Shown::default() };
    let ticked = current_row(&rows, on.model.as_deref(), on.default_model.as_deref());
    assert_eq!(ticked.map(|t| rows[t].label.as_str()), Some("Haiku 5.5"));
    assert_eq!(chip_text(&models(), &on, true), "Haiku 5.5", "the chip names the same row");
    let opus = live(&Change::Model(0), &rows, ticked, &on, 5).map(|l| l.commands);
    assert_eq!(opus.as_deref().and_then(<[_]>::first), Some(&ChatCommand::SetModel { model: Some("opus".into()) }));
    assert_eq!(saved(&rows, ticked, &on, 5).model, None, "⌘↵ keeps following the CLI's default");
    assert_eq!(current_row(&rows, None, Some("claude-opus-5-5")), Some(0), "on Opus anyway: the row default joined");
}

#[test]
fn rows_add_the_model_in_use_the_cli_did_not_list() {
    let m = models();
    let rows = menu_rows(&m, Some("claude-sonnet-4-5"));
    assert_eq!(rows.len(), 8);
    assert_eq!((rows[5].label.as_str(), rows[5].custom, rows[5].efforts.len()), ("Sonnet 4.5", true, 5));
    let custom = menu_rows(&m, Some("opusplan"));
    assert_eq!((custom[5].value.as_str(), custom[5].label.as_str(), custom[5].efforts.len()), ("opusplan", "Opusplan", 0));
    assert_eq!(menu_rows(&m[..2], Some("opusplan")).last().map(|r| r.value.as_str()), Some("opusplan"), "after a short list");
    assert_eq!(current_row(&rows, Some("claude-sonnet-4-5"), None), Some(5));
    assert_eq!(visible_count(&menu_rows(&m, None), false), 5);
    assert_eq!(visible_count(&menu_rows(&m, None), true), 7);
    assert_eq!(visible_count(&rows, false), 6, "the custom row among the first");
}

#[test]
fn efforts_fit_and_step_within_what_a_model_takes() {
    let all = strs(&CLAUDE_EFFORTS);
    let opus46 = strs(&["low", "medium", "high", "max"]);
    assert_eq!(fit(&opus46, Some("xhigh")).as_deref(), Some("high"));
    assert_eq!(fit(&opus46, Some("max")).as_deref(), Some("max"));
    assert_eq!(fit(&[], Some("high")), None);
    assert_eq!(fit(&opus46, None), None);
    assert_eq!(fit(&strs(&["high"]), Some("low")), None);
    assert_eq!(step_level(&all, Some("high"), true).as_deref(), Some("xhigh"));
    assert_eq!(step_level(&all, Some("high"), false).as_deref(), Some("medium"));
    assert_eq!(step_level(&all, Some("max"), true).as_deref(), Some("max"));
    assert_eq!(step_level(&all, Some("low"), false).as_deref(), Some("low"));
    assert_eq!(step_level(&opus46, Some("xhigh"), true).as_deref(), Some("max"));
    assert_eq!(step_level(&opus46, Some("xhigh"), false).as_deref(), Some("high"));
    assert_eq!(step_level(&all, None, true).as_deref(), Some("medium"));
    assert_eq!(step_level(&strs(&["low", "high"]), None, true).as_deref(), Some("low"), "no medium: the first");
    assert_eq!(step_level(&[], None, true), None);
    let six = strs(&EFFORTS[1..7]);
    let five = strs(&CLAUDE_EFFORTS);
    let helium = strs(&["minimal", "low", "medium", "high", "xhigh"]);
    assert_eq!(fit(&helium, Some("minimal")).as_deref(), Some("minimal"));
    assert_eq!(fit(&five, Some("minimal")), None, "no level at or below minimal");
    assert_eq!(step_level(&helium, Some("low"), false).as_deref(), Some("minimal"));
    assert_eq!(step_level(&helium, Some("minimal"), false).as_deref(), Some("minimal"));
    assert_eq!(step_level(&five, Some("minimal"), true).as_deref(), Some("low"));
    assert_eq!(fit(&six, Some("persistent")).as_deref(), Some("ultra"));
    assert_eq!(fit(&five, Some("persistent")).as_deref(), Some("max"));
    assert_eq!(fit(&five, Some("ultra")).as_deref(), Some("max"), "a five-level model takes ultra as max");
    assert_eq!(fit(&six, Some("ultra")).as_deref(), Some("ultra"));
    assert_eq!(fit(&six, Some("max")).as_deref(), Some("max"));
    assert_eq!(step_level(&six, Some("max"), true).as_deref(), Some("ultra"));
    assert_eq!(step_level(&five, Some("ultra"), false).as_deref(), Some("max"));
    let odd = strs(&["low", "zany", "high"]);
    assert_eq!(fit(&odd, Some("zany")).as_deref(), Some("zany"), "a level outside EFFORTS is itself");
    assert_eq!(step_level(&odd, Some("zany"), true).as_deref(), Some("high"), "and keeps the CLI's place");
}

fn key(k: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key: k, mods }
}

fn digit(n: &str) -> KeyEvent {
    key(Key::Text(n.into()), Mods::default())
}

fn act(menu: &Menu, rows: &[ModelRow], e: &KeyEvent, repeat: bool) -> Option<MenuAction> {
    menu_key(&Press { repeat, ..Press::bare(e) }, menu, rows, None, &Shown::default())
}

/// The panel with row `at` lit by the arrows.
fn moved_to(rows: &[ModelRow], at: usize) -> Menu {
    Menu { moved: Some(Lit::Model(rows[at].value.clone())), ..Menu::default() }
}

fn searching(query: &str) -> Menu {
    Menu { query: query.into(), ..Menu::default() }
}

#[test]
fn panel_keys_pick_highlight_step_save_and_close() {
    let rows = menu_rows(&models(), None);
    let menu = moved_to(&rows, 1);
    assert_eq!(act(&menu, &rows, &digit("4"), false), Some(MenuAction::Pick(3)));
    for n in ["0", "6"] {
        assert_eq!(act(&menu, &rows, &digit(n), false), Some(MenuAction::Swallow), "{n}");
    }
    assert_eq!(act(&Menu { more: true, ..menu.clone() }, &rows, &digit("6"), false), Some(MenuAction::Pick(5)));
    assert_eq!(act(&menu, &rows, &digit("4"), true), Some(MenuAction::Swallow), "a held number picks nothing");
    let none = Menu::default();
    assert_eq!(act(&none, &rows, &key(Key::Down, Mods::default()), false), Some(MenuAction::Highlight(0)));
    assert_eq!(act(&none, &rows, &key(Key::Up, Mods::default()), false), Some(MenuAction::Highlight(5)), "More is a position");
    let on_more = Menu { moved: Some(Lit::More), ..Menu::default() };
    assert_eq!(act(&on_more, &rows, &key(Key::Down, Mods::default()), true), Some(MenuAction::Highlight(0)), "wraps, repeats act");
    assert_eq!(act(&menu, &rows, &key(Key::Left, Mods::default()), false), Some(MenuAction::Step(false)));
    assert_eq!(
        act(&on_more, &rows, &key(Key::Right, Mods::default()), false),
        Some(MenuAction::Step(true)),
        "the session's, not the row's"
    );
    assert_eq!(act(&menu, &rows, &key(Key::Right, Mods::default()), true), Some(MenuAction::Swallow), "a held arrow steps once");
    assert_eq!(act(&on_more, &rows, &key(Key::Enter, Mods::default()), false), Some(MenuAction::More));
    assert_eq!(act(&menu, &rows, &key(Key::Enter, Mods { ctrl: true, ..Mods::default() }), false), Some(MenuAction::Pick(1)));
    assert_eq!(act(&menu, &rows, &key(Key::Enter, Mods::default()), true), Some(MenuAction::Swallow));
    let command = Mods { cmd: true, logo: true, ..Mods::default() };
    assert_eq!(act(&menu, &rows, &key(Key::Enter, command), false), Some(MenuAction::SaveDefault), "⌘↵");
    assert_eq!(act(&menu, &rows, &key(Key::Enter, command), true), Some(MenuAction::Swallow));
    assert_eq!(act(&menu, &rows, &key(Key::Tab, Mods::default()), false), Some(MenuAction::Tab { back: false }));
    let tab = Some(MenuAction::Tab { back: false });
    assert_eq!(act(&menu, &[], &key(Key::Tab, Mods::default()), false), tab, "a tab with no models still switches");
    let shift_tab = act(&menu, &rows, &key(Key::Tab, Mods { shift: true, ..Mods::default() }), false);
    assert_eq!(shift_tab, Some(MenuAction::Tab { back: true }), "⇧Tab goes back");
    assert_eq!(act(&menu, &rows, &key(Key::Tab, Mods::default()), true), Some(MenuAction::Swallow), "a held Tab switches once");
    let shift = Mods { shift: true, ..Mods::default() };
    assert_eq!(act(&menu, &rows, &key(Key::Down, shift), false), Some(MenuAction::Highlight(2)), "Shift rides on the arrows");
    assert_eq!(act(&menu, &rows, &key(Key::Text(" ".into()), Mods::default()), false), Some(MenuAction::Close { handled: false }));
    let alt = Mods { alt: true, ..Mods::default() };
    let p = key(Key::Text("π".into()), alt);
    let by_p = |press: Press| menu_key(&Press { code: Some(PhysicalKeyCode::KeyP), ..press }, &menu, &rows, None, &Shown::default());
    let opt_p = |repeat| by_p(Press { repeat, ..Press::bare(&p) });
    assert_eq!(opt_p(false), Some(MenuAction::Close { handled: true }));
    assert_eq!(opt_p(true), Some(MenuAction::Swallow));
    let cmd_opt_p = key(Key::Text("π".into()), Mods { cmd: true, logo: true, ..alt });
    assert_eq!(by_p(Press::bare(&cmd_opt_p)).map(|a| a.handled()), Some(false), "the key goes on to the box");
    let bare_alt = key(Key::Modifier { modifier: rune::Modifier::AltLeft, pressed: true }, alt);
    assert_eq!(act(&menu, &rows, &bare_alt, false), None, "a bare ⌥ keeps it open");
    assert_eq!(act(&menu, &[], &digit("1"), false), Some(MenuAction::Close { handled: false }));
    assert_eq!(reduce(&menu, &MenuAction::Step(true), &rows, None), menu, "a change is the session's, not the panel's");
}

#[test]
fn what_is_lit_is_a_model_and_not_its_place_in_the_list() {
    let rows = menu_rows(&models(), None);
    let after = |menu: &Menu, action: MenuAction, ticked| reduce(menu, &action, &rows, ticked);
    let open = Menu::default();
    assert_eq!((open.lit(&rows, Some(1)), open.lit(&rows, None)), (Some(1), None), "the ticked row until a key moves it");
    assert_eq!((open.visible(&rows, Some(1)), open.visible(&rows, Some(6))), (5, rows.len()), "a ticked one is never behind More");

    let on_third = after(&open, MenuAction::Highlight(3), Some(1));
    assert_eq!(on_third.lit(&rows, Some(1)), Some(3));
    let fewer = [rows[2].clone(), rows[3].clone(), rows[1].clone()];
    assert_eq!(on_third.lit(&fewer, Some(2)), Some(1), "wherever the CLI's next list puts it");
    assert_eq!(on_third.lit(&rows[..3], Some(1)), Some(1), "back on the ticked one once it is gone");

    let on_more = after(&open, MenuAction::Highlight(5), Some(1));
    assert_eq!((on_more.moved.as_ref(), on_more.lit(&rows, Some(1))), (Some(&Lit::More), Some(5)));
    assert_eq!(on_more.lit(&rows[..5], Some(1)), Some(1), "no More to light in a list this short");
    let whole = after(&on_more, MenuAction::More, Some(1));
    assert_eq!((whole.visible(&rows, Some(1)), whole.lit(&rows, Some(1))), (rows.len(), Some(5)), "the first row it brings");
    assert_eq!(after(&on_third, MenuAction::More, Some(1)).lit(&rows, Some(1)), Some(3), "pressed, it moves nothing");
}

#[test]
fn a_list_by_vendor_shows_all_its_rows_each_vendors_together_under_the_model_no_list_names() {
    let m = opencode_models();
    let mixed = [m[3].clone(), m[0].clone(), ModelChoice { id: "opencode/other".into(), ..m[3].clone() }, m[1].clone()];
    let rows = menu_rows(&mixed, None);
    let vendors: Vec<_> = rows.iter().filter_map(|r| r.vendor.as_deref()).collect();
    assert_eq!(vendors, ["OpenCode Zen", "OpenCode Zen", "Anthropic", "Anthropic"], "a vendor has one header");
    let rows = menu_rows(&own_vendors(), Some("openrouter/z-ai/glm-5.2"));
    assert_eq!((rows[0].label.as_str(), rows[0].custom, rows.len()), ("glm-5.2", true, 42), "over the vendors, not among them");
    assert_eq!(current_row(&rows, Some("openrouter/z-ai/glm-5.2"), None), Some(0));
    assert_eq!(visible_count(&rows, false), 42, "none behind More");
    assert!(searched(&rows) && !searched(&menu_rows(&models(), Some("opusplan"))) && !searched(&menu_rows(&codex_models(), None)));
}

#[test]
fn a_text_fields_keys_go_to_the_search_line_of_a_list_by_vendor() {
    let rows = menu_rows(&own_vendors(), None);
    let menu = Menu::default();
    let bare = Mods::default();
    let text = |t: &str| key(Key::Text(t.into()), bare);
    let query = |q: &str| Some(MenuAction::Query(q.into()));
    assert_eq!(act(&menu, &rows, &text("k"), false), query("k"));
    assert_eq!(act(&menu, &rows, &text("4"), false), query("4"), "a number picks nothing");
    assert_eq!(act(&menu, &rows, &text(" "), false), Some(MenuAction::Swallow), "nor does a space close the panel");
    let shifted = key(Key::Text("K".into()), Mods { shift: true, ..bare });
    assert_eq!(act(&menu, &rows, &shifted, false), query("K"));
    let command = Mods { cmd: true, logo: true, ..bare };
    let v = key(Key::Command('v'), command);
    assert_eq!(act(&menu, &rows, &v, false), None, "a paste comes as text");
    let russian = key(Key::Command('м'), command);
    let on_russian = Press { code: Some(PhysicalKeyCode::KeyV), base: Some('м'), ..Press::bare(&russian) };
    assert_eq!(menu_key(&on_russian, &menu, &rows, None, &Shown::default()), None, "the V key by position");
    let numbered = menu_rows(&codex_models(), None);
    for chord in ['v', 'a', 'z'] {
        let on_numbered = act(&menu, &numbered, &key(Key::Command(chord), command), false);
        assert_eq!(on_numbered, Some(MenuAction::Close { handled: false }), "a numbered list has nowhere for ⌘{chord}");
    }

    let kimi = searching("kimi k3");
    assert_eq!(act(&kimi, &rows, &text("."), true), query("kimi k3."), "a held key types on");
    let erase = |mods| act(&kimi, &rows, &key(Key::Backspace, mods), true);
    assert_eq!(erase(bare), query("kimi k"));
    assert_eq!(erase(Mods { alt: true, ..bare }), query("kimi "));
    assert_eq!(erase(command), query(""));
    let (shift, option, control) = (Mods { shift: true, ..bare }, Mods { alt: true, ..bare }, Mods { ctrl: true, ..bare });
    let redo = Mods { shift: true, ..command };
    let edits = [(Key::Backspace, bare), (Key::Delete, bare), (Key::Text("k".into()), control), (Key::Enter, shift), (Key::Enter, option)];
    let chords = [('z', command), ('z', redo), ('x', command), ('c', command)].map(|(c, mods)| (Key::Command(c), mods));
    let carets = [Key::Left, Key::Right, Key::Up, Key::Down].map(|k| (k, option));
    for (k, mods) in edits.into_iter().chain(chords).chain(carets).chain([(Key::Home, bare), (Key::End, bare)]) {
        assert_eq!(act(&menu, &rows, &key(k.clone(), mods), false), Some(MenuAction::Swallow), "{k:?} with {mods:?} is never the draft's");
    }
    let quit = act(&menu, &rows, &key(Key::Command('q'), command), false);
    assert_eq!(quit, Some(MenuAction::Close { handled: false }), "no field's key");
}

#[test]
fn all_that_is_typed_can_be_marked_for_the_next_key_to_replace() {
    let rows = menu_rows(&own_vendors(), None);
    let (bare, command) = (Mods::default(), Mods { cmd: true, logo: true, ..Mods::default() });
    let press = |menu: &Menu, k: Key, mods: Mods| act(menu, &rows, &key(k, mods), false);
    assert_eq!(press(&Menu::default(), Key::Command('a'), command), Some(MenuAction::Swallow), "nothing to mark");
    let kimi = searching("kimi");
    let mark = press(&kimi, Key::Command('a'), command).unwrap();
    let marked = reduce(&kimi, &mark, &rows, None);
    assert_eq!((marked.marked, marked.query.as_str(), marked.lit(&rows, None)), (true, "kimi", kimi.lit(&rows, None)));
    let query = |q: &str| Some(MenuAction::Query(q.into()));
    assert_eq!(press(&marked, Key::Text("q".into()), bare), query("q"));
    for (k, mods) in [(Key::Backspace, bare), (Key::Backspace, Mods { alt: true, ..bare }), (Key::Delete, bare)] {
        assert_eq!(press(&marked, k.clone(), mods), query(""), "{k:?}");
    }
    let again = press(&reduce(&searching("k"), &mark, &rows, None), Key::Text("k".into()), bare).unwrap();
    assert_eq!(again, MenuAction::Query("k".into()), "the same letter over itself");
    assert!(!reduce(&marked, &again, &rows, None).marked);
    for k in [Key::Left, Key::Right, Key::Home, Key::End] {
        assert_eq!(press(&marked, k, bare), Some(MenuAction::Mark(false)));
    }
    assert_eq!(reduce(&marked, &MenuAction::Mark(false), &rows, None), kimi, "an arrow lets go of it");
}

#[test]
fn a_search_walks_and_picks_what_it_found_and_holds_the_rest_still() {
    let rows = menu_rows(&own_vendors(), None);
    let at = |id: &str| rows.iter().position(|r| r.value == id).unwrap();
    let (k3, pro, last) = (at("opencode-go/kimi-k3"), at("opencode-go/kimi-k3.1-pro"), at("opencode-go/kimi-k3.2-flash"));
    let menu = searching("kimi");
    assert_eq!(menu.lit(&rows, Some(pro)), Some(k3), "the first match, not the ticked one");
    let bare = Mods::default();
    let press = |menu: &Menu, k: Key, mods: Mods| {
        let e = key(k, mods);
        menu_key(&Press::bare(&e), menu, &rows, Some(pro), &Shown::default())
    };
    assert_eq!(press(&menu, Key::Down, bare), Some(MenuAction::Highlight(pro)));
    assert_eq!(press(&menu, Key::Up, bare), Some(MenuAction::Highlight(last)), "round to the last match");
    let on_last = reduce(&menu, &MenuAction::Highlight(last), &rows, Some(pro));
    assert_eq!(press(&on_last, Key::Down, bare), Some(MenuAction::Highlight(k3)));
    assert_eq!(press(&menu, Key::Enter, bare), Some(MenuAction::Pick(k3)));
    let hidden = Menu { query: "kimi".into(), ..moved_to(&rows, 0) };
    assert_eq!(press(&hidden, Key::Enter, bare), Some(MenuAction::Pick(k3)), "never a row that does not show");
    let command = Mods { cmd: true, logo: true, ..bare };
    for (k, mods) in [(Key::Left, bare), (Key::Right, bare), (Key::Enter, command), (Key::Home, bare), (Key::Delete, bare)] {
        assert_eq!(press(&menu, k.clone(), mods), Some(MenuAction::Swallow), "{k:?} acts on what the search hides");
    }
    let open = reduce(&on_last, &MenuAction::Query(String::new()), &rows, Some(pro));
    assert_eq!(open.lit(&rows, Some(pro)), Some(pro), "cleared, it is back on the ticked row");
    assert_eq!(press(&open, Key::Right, bare), Some(MenuAction::Step(true)));
    assert_eq!(press(&open, Key::Enter, command), Some(MenuAction::SaveDefault));

    let none = searching("mistral");
    assert_eq!(none.lit(&rows, Some(pro)), None);
    for k in [Key::Down, Key::Up, Key::Enter] {
        assert_eq!(press(&none, k.clone(), bare), Some(MenuAction::Swallow), "{k:?} with nothing found");
    }
}

#[test]
fn u_toggles_ultracode_only_where_offered_in_either_case_and_by_position() {
    let rows = menu_rows(&models(), None);
    let offered = Shown { ultracode: Some(false), ..Shown::default() };
    let press = |p: Press, shown: &Shown| menu_key(&p, &Menu::default(), &rows, Some(1), shown);
    let u = key(Key::Text("u".into()), Mods::default());
    assert_eq!(press(Press::bare(&u), &offered), Some(MenuAction::Ultracode));
    assert_eq!(press(Press { repeat: true, ..Press::bare(&u) }, &offered), Some(MenuAction::Swallow), "a held U flips it once");
    assert_eq!(press(Press::bare(&u), &Shown::default()), Some(MenuAction::Close { handled: false }), "not offered: U is typing");
    let caps = key(Key::Text("U".into()), Mods::default());
    assert_eq!(press(Press::bare(&caps), &offered), Some(MenuAction::Ultracode), "Caps Lock types U with no Shift");
    let russian = key(Key::Text("г".into()), Mods::default());
    let on_russian = Press { code: Some(PhysicalKeyCode::KeyU), base: Some('г'), ..Press::bare(&russian) };
    assert_eq!(press(on_russian, &offered), Some(MenuAction::Ultracode), "the U key by position");
    let dvorak = key(Key::Text("g".into()), Mods::default());
    let on_dvorak = Press { code: Some(PhysicalKeyCode::KeyU), base: Some('g'), ..Press::bare(&dvorak) };
    assert_eq!(press(on_dvorak, &offered), Some(MenuAction::Close { handled: false }), "a Latin layout's own g types");
    let shifted = key(Key::Text("U".into()), Mods { shift: true, ..Mods::default() });
    assert_eq!(press(Press::bare(&shifted), &offered), Some(MenuAction::Close { handled: false }), "⇧U types");
}

fn sent(made: Option<Live>) -> Vec<ChatCommand> {
    made.map(|l| l.commands).unwrap_or_default()
}

#[test]
fn a_model_pick_applies_at_once_keeping_the_effort_as_the_model_takes_it() {
    let rows = menu_rows(&models(), None);
    let on = Shown { model: Some("claude-opus-5-5".into()), effort: Some("xhigh".into()), ultracode: Some(false), ..Shown::default() };
    let ticked = current_row(&rows, on.model.as_deref(), None);
    assert_eq!(ticked, Some(0));
    assert_eq!(live(&Change::Model(0), &rows, ticked, &on, 5), None, "the session's own model: nothing");
    let Some(opus46) = live(&Change::Model(6), &rows, ticked, &on, 5) else { panic!("a change") };
    let set_model = ChatCommand::SetModel { model: Some("claude-opus-4-6".into()) };
    assert_eq!(opus46.commands, [set_model.clone(), ChatCommand::SetEffort { effort: Some("high".into()) }], "xhigh fits to high");
    assert_eq!(
        opus46.pick,
        Pick { model: Some("claude-opus-4-6".into()), effort: Some("high".into()), ultracode: Some(false), fast: None, at_ms: 5 }
    );
    let haiku = live(&Change::Model(5), &rows, ticked, &on, 5);
    assert_eq!(haiku.as_ref().map(|l| l.pick.effort.clone()), Some(None), "no levels, no effort");
    assert_eq!(sent(haiku), [ChatCommand::SetModel { model: Some("claude-haiku-4-5-20251001".into()) }]);
    let ultra = Shown { ultracode: Some(true), ..on.clone() };
    let again = sent(live(&Change::Model(6), &rows, ticked, &ultra, 5));
    assert_eq!(again.last(), Some(&ChatCommand::SetUltracode { on: true }), "Claude turns it off when the model moves");
}

#[test]
fn an_effort_applies_at_once_on_the_sessions_model_and_ultracode_follows_it() {
    let rows = menu_rows(&models(), None);
    let on = Shown { model: Some("opus".into()), effort: Some("medium".into()), ultracode: Some(true), ..Shown::default() };
    let ticked = Some(0);
    let set = |e: &str| ChatCommand::SetEffort { effort: Some(e.into()) };
    let again = ChatCommand::SetUltracode { on: true };
    assert_eq!(sent(live(&Change::Step(true), &rows, ticked, &on, 5)), [set("high"), again.clone()]);
    assert_eq!(sent(live(&Change::Step(false), &rows, ticked, &on, 5)), [set("low"), again.clone()]);
    let low = Shown { effort: Some("low".into()), ..on.clone() };
    assert_eq!(live(&Change::Step(false), &rows, ticked, &low, 5), None, "the end holds");
    assert_eq!(sent(live(&Change::Effort("max".into()), &rows, ticked, &on, 5)), [set("max"), again]);
    assert_eq!(live(&Change::Effort("medium".into()), &rows, ticked, &on, 5), None, "already on it");
    let opus46 = Some(6);
    assert_eq!(live(&Change::Effort("xhigh".into()), &rows, opus46, &on, 5), None, "a level the model lacks");
    assert_eq!(live(&Change::Step(true), &rows, Some(5), &on, 5), None, "Haiku 4.5 has no effort");
    let unknown = Shown { effort: None, ultracode: Some(false), ..on.clone() };
    let Some(first) = live(&Change::Step(true), &rows, ticked, &unknown, 5) else { panic!("a step") };
    assert_eq!((first.pick.effort.as_deref(), first.commands), (Some("medium"), vec![set("medium")]));
    assert_eq!(first.pick.model.as_deref(), Some("opus"), "the pick keeps the model");
}

#[test]
fn ultracode_flips_at_once_where_offered() {
    let rows = menu_rows(&models(), None);
    let off = Shown { model: Some("opus".into()), effort: Some("high".into()), ultracode: Some(false), ..Shown::default() };
    let Some(on) = live(&Change::Ultracode, &rows, Some(0), &off, 5) else { panic!("a flip") };
    assert_eq!((on.pick.ultracode, on.commands), (Some(true), vec![ChatCommand::SetUltracode { on: true }]));
    let lit = Shown { ultracode: Some(true), ..off.clone() };
    assert_eq!(sent(live(&Change::Ultracode, &rows, Some(0), &lit, 5)), [ChatCommand::SetUltracode { on: false }]);
    assert_eq!(live(&Change::Ultracode, &rows, Some(0), &Shown { ultracode: None, ..off }, 5), None, "not offered");
}

#[test]
fn an_agy_change_sets_the_model_and_its_level_and_never_a_mode() {
    let rows = menu_rows(&agy_models(), None);
    let neon = Shown { model: Some("gemini-4-neon".into()), effort: Some("xhigh".into()), ..Shown::default() };
    let ticked = current_row(&rows, neon.model.as_deref(), None);
    let carbon = sent(live(&Change::Model(1), &rows, ticked, &neon, 5));
    let set_carbon = ChatCommand::SetModel { model: Some("gemini-4-carbon".into()) };
    assert_eq!(carbon, [set_carbon, ChatCommand::SetEffort { effort: Some("high".into()) }]);
    let orchestrator = sent(live(&Change::Model(2), &rows, ticked, &neon, 5));
    assert_eq!(orchestrator, [ChatCommand::SetModel { model: Some("gemini-pro-orchestrator-neon".into()) }]);
    assert_eq!(sent(live(&Change::Step(false), &rows, ticked, &neon, 5)), [ChatCommand::SetEffort { effort: Some("high".into()) }]);
    for change in [Change::Model(1), Change::Step(true), Change::Effort("low".into()), Change::Ultracode] {
        let commands = sent(live(&change, &rows, ticked, &neon, 5));
        assert!(!commands.iter().any(|c| matches!(c, ChatCommand::SetMode { .. })), "{change:?}: {commands:?}");
    }
}

#[test]
fn save_as_default_keeps_the_rows_alias_and_everything_shown() {
    let rows = menu_rows(&models(), None);
    let on = Shown { model: Some("claude-opus-5-5".into()), effort: Some("max".into()), ultracode: Some(true), ..Shown::default() };
    let pick = saved(&rows, current_row(&rows, on.model.as_deref(), None), &on, 9);
    assert_eq!(
        pick,
        Pick { model: Some("opus".into()), effort: Some("max".into()), ultracode: Some(true), fast: None, at_ms: 9 },
        "max too"
    );
    let unpicked = Shown { effort: Some("high".into()), ultracode: Some(false), ..Shown::default() };
    assert_eq!(saved(&rows, Some(0), &unpicked, 9).model, None, "the CLI's default stays the CLI's default");
    let custom = Shown { model: Some("opusplan".into()), ..Shown::default() };
    assert_eq!(saved(&rows, None, &custom, 9).model.as_deref(), Some("opusplan"));
}

#[test]
fn the_footer_names_what_a_new_session_starts_on() {
    let info = ChatInfo { models: models(), default_model: Some("claude-opus-5-5".into()), ..ChatInfo::default() };
    let saved = Pick { ultracode: Some(true), ..pick(Some("sonnet"), Some("medium")) };
    assert_eq!(default_text(C, Some(&saved), Some(&info)), "Sonnet 5.5 · medium · ultracode");
    assert_eq!(default_text(C, None, Some(&info)), "Opus 5.5", "nothing saved: the CLI's default model");
    assert_eq!(default_text(C, None, None), "Default model");
    let agy = ChatInfo { provider: A, models: agy_models(), ..ChatInfo::default() };
    assert_eq!(default_text(A, Some(&pick(Some("gemini-4-neon-low"), None)), Some(&agy)), "Gemini 4 Neon · low");
}

#[test]
fn slash_model_and_effort_open_the_panel_and_its_words() {
    for text in ["/model", "  /effort \n"] {
        assert!(model_command(text), "{text}");
    }
    for text in ["/model sonnet", "/effort low", "/fast", "/models"] {
        assert!(!model_command(text), "{text}");
    }
    assert_eq!(effort_glyph("medium"), Some("◐"));
    assert_eq!(more_label(1), "More models (1)");
    let none = |unlisted| [false, true].map(|short| no_levels_line(O, "glm-5.2", unlisted, short));
    assert_eq!(none(false), ["glm-5.2 has no effort setting", "No effort setting"]);
    assert_eq!(none(true), ["OpenCode doesn't list glm-5.2, so its levels aren't known", "Levels not known"]);
    let saves = |ultracode, fast| save_about(&Shown { ultracode, fast, ..Shown::default() });
    assert_eq!(saves(None, None), "Start new sessions on this provider, model and effort");
    assert_eq!(saves(Some(false), None), "Start new sessions on this provider, model, effort and ultracode");
    assert_eq!(saves(None, Some(true)), "Start new sessions on this provider, model, effort and Fast");
    assert_eq!((found_label(2, 41), no_match_line("mistral ")), ("2 of 41".into(), "No model matches “mistral”.".into()));
    assert_eq!(clears_line(41), "Esc clears it and shows all 41.");
    assert_eq!(no_models_line(A), "Antigravity hasn't reported its models yet. Send a message, then try again.");
    assert_eq!(no_models_line(X), "Codex hasn't reported its models yet. Send a message, then try again.");
}

fn reply(model: Option<&str>, effort: Option<&str>) -> Turn {
    let kind = TurnKind::Assistant {
        model: model.map(str::to_owned),
        effort: effort.map(str::to_owned),
        fast: None,
        context_tokens: None,
        block_times: Vec::new(),
        blocks: Vec::new(),
    };
    Turn {
        uuid: String::new(),
        uuids: Vec::new(),
        sent_as: None,
        merged_uuids: Vec::new(),
        message_ids: Vec::new(),
        fork_uuid: None,
        at_ms: Some(7),
        kind,
    }
}

fn ran_parts(turns: &[Turn], models: &[ModelChoice]) -> Option<(Option<String>, Option<String>)> {
    ran(turns, models).map(|p| (p.model, p.effort))
}

fn parts(model: &str, effort: Option<&str>) -> Option<(Option<String>, Option<String>)> {
    Some((Some(model.to_owned()), effort.map(str::to_owned)))
}

#[test]
fn a_session_ran_on_its_last_replys_model_and_effort_as_the_list_names_them() {
    let codex = [reply(Some("gpt-5.6-luna"), Some("low")), reply(None, None), reply(Some("gpt-6.2-sol"), Some("xhigh"))];
    assert_eq!(ran_parts(&codex, &codex_models()), parts("gpt-6.2-sol", Some("xhigh")), "the last reply naming a model");
    let at = ran(&codex, &codex_models()).map(|p| (p.ultracode, p.at_ms));
    assert_eq!(at, Some((None, 7)), "nothing said about ultracode");
    let claude = [reply(Some("claude-opus-5-5"), Some("high"))];
    assert_eq!(ran_parts(&claude, &models()), parts("opus", Some("high")), "Claude's full id as its row stores it");
    assert_eq!(ran_parts(&[reply(Some("claude-fable-5-2"), None)], &models()), parts("fable", None), "an older line: no effort");
    let agy = [reply(Some("gemini-4-carbon"), Some("high"))];
    assert_eq!(ran_parts(&agy, &agy_models()), parts("gemini-4-carbon", Some("high")));
    assert_eq!(ran_parts(&[], &models()), None, "nothing replied yet");
    assert_eq!(ran_parts(&[reply(None, Some("high")), reply(Some(""), None)], &models()), None, "no reply names its model");
}

#[test]
fn a_ran_effort_fits_its_model_and_an_unlisted_model_keeps_its_own() {
    let opus_46 = [reply(Some("claude-opus-4-6"), Some("xhigh"))];
    assert_eq!(ran_parts(&opus_46, &models()), parts("claude-opus-4-6", Some("high")), "the highest it takes at or below");
    let haiku = [reply(Some("claude-haiku-4-5-20251001"), Some("high"))];
    assert_eq!(ran_parts(&haiku, &models()), parts("claude-haiku-4-5-20251001", None), "a model with no levels takes none");
    let orchestrator = [reply(Some("gemini-pro-orchestrator-neon"), Some("high"))];
    assert_eq!(ran_parts(&orchestrator, &agy_models()), parts("gemini-pro-orchestrator-neon", None));
    let retired = [reply(Some("gpt-6.3-astra"), Some("high"))];
    assert_eq!(ran_parts(&retired, &codex_models()), parts("gpt-6.3-astra", Some("high")), "unlisted: kept as the CLI ran it");
    assert_eq!(ran_parts(&retired, &[]), parts("gpt-6.3-astra", Some("high")), "before any list");
    let row = |id: &str, level: Option<&str>| {
        let p = ran_on(id, level, &opencode_models());
        (p.model, p.effort)
    };
    assert_eq!(Some(row("anthropic/claude-opus-5-5", Some("max"))), parts("anthropic/claude-opus-5-5", Some("max")), "as its row says");
    assert_eq!(Some(row("xai/grok-5", Some("low"))), parts("xai/grok-5", Some("low")), "of a vendor signed out since");
    let rows = menu_rows(&codex_models(), Some("gpt-6.3-astra"));
    assert!(rows.iter().any(|r| r.custom && r.value == "gpt-6.3-astra"), "the panel adds it as a custom row");
}

#[test]
fn an_unhosted_session_shows_what_it_ran_on_over_its_providers_default_and_its_own_pick_over_both() {
    let m = codex_models();
    let ran = ran(&[reply(Some("gpt-5.6-luna"), Some("high"))], &m);
    let default = pick(Some("gpt-6.2-sol"), Some("medium"));
    let mut doc = ComposerDoc::default();
    doc.picks.insert(default_key(X), default);
    let chip = |doc: &ComposerDoc, ran: Option<&Pick>| {
        let s = Shown { default_model: Some("gpt-6.2-sol".into()), ..shown(X, None, doc.pick_for("s", X, ran, false)) };
        chip_text(&m, &s.with_model_defaults(X, &m), false)
    };
    assert_eq!(chip(&doc, ran.as_ref()), "GPT-5.6-Luna · high", "not the provider's default at medium");
    assert_eq!(chip(&doc, None), "GPT-6.2-Sol · medium", "with nothing on file, the provider's default");
    doc.picks.insert("s".into(), pick(Some("gpt-6.2-sol"), Some("low")));
    assert_eq!(chip(&doc, ran.as_ref()), "GPT-6.2-Sol · low", "the user's pick for the session wins");
    let applied = Applied { model: Some("gpt-5.6-luna".into()), effort: Some("max".into()), ..Applied::default() };
    let hosted = shown(X, Some(&applied), doc.pick_for("s", X, ran.as_ref(), false)).with_model_defaults(X, &m);
    assert_eq!(chip_text(&m, &hosted, false), "GPT-5.6-Luna · max", "a running host's settings win over all");
}

#[test]
fn codex_fast_mode_chips_toggles_with_f_saves_in_default_and_reads_from_rollout() {
    let mut astra = model("gpt-6.3-astra", "GPT-6.3-Astra", &["low", "medium", "high"]);
    astra.default_effort = Some("medium".into());
    astra.fast_description = Some("2x speed, increased usage".into());
    let plain = model("gpt-plain", "GPT-Plain", &["low"]);
    let m = vec![astra, plain];
    let rows = menu_rows(&m, None);

    let off = Shown { default_model: Some("gpt-6.3-astra".into()), ..shown(X, None, None) }.with_model_defaults(X, &m);
    assert_eq!(off.fast, Some(false), "offered by model, off by default");
    assert_eq!(chip_text(&m, &off, false), "GPT-6.3-Astra · medium");

    let f = key(Key::Text("f".into()), Mods::default());
    let press_f = |shown: &Shown| menu_key(&Press::bare(&f), &Menu::default(), &rows, Some(0), shown);
    assert_eq!(press_f(&off), Some(MenuAction::Fast));
    let on_live = live(&Change::Fast, &rows, Some(0), &off, 10).expect("flip fast on");
    assert_eq!(on_live.commands, [ChatCommand::SetFast { on: true }]);
    assert_eq!(on_live.pick.fast, Some(true));

    let on = Shown { default_model: Some("gpt-6.3-astra".into()), ..chosen(&on_live.pick) }.with_model_defaults(X, &m);
    assert_eq!(chip_text(&m, &on, false), "GPT-6.3-Astra · medium · fast");
    assert_eq!(chip_text(&m, &on, true), "GPT-6.3-Astra", "narrow keeps only the model name");
    assert_eq!(saved(&rows, Some(0), &on, 11).fast, Some(true), "Cmd+Enter saves fast in default pick");

    // Switching to a model without Fast hides the toggle and ignores F.
    let switched = live(&Change::Model(1), &rows, Some(0), &on, 12).expect("switch to plain");
    assert_eq!(switched.pick.fast, None);
    let plain_shown = chosen(&switched.pick).with_model_defaults(X, &m);
    assert_eq!(plain_shown.fast, None);
    assert_eq!(press_f(&plain_shown), Some(MenuAction::Close { handled: false }));

    // Reopening a closed rollout whose last turn ran on priority restores fast.
    let mut fast_reply = reply(Some("gpt-6.3-astra"), Some("high"));
    if let TurnKind::Assistant { fast, .. } = &mut fast_reply.kind {
        *fast = Some(true);
    }
    let from_file = ran(&[fast_reply], &m).expect("ran pick");
    assert_eq!(
        (from_file.model.as_deref(), from_file.effort.as_deref(), from_file.fast),
        (Some("gpt-6.3-astra"), Some("high"), Some(true))
    );
}
