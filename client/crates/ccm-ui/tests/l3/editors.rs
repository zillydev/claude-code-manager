//! Rename, Note… and Tags… through their real fields and buttons: each writes one `MetaCommand` with the exact payload,
//! and what it stores shows in the row and the header of every window. The tag editor's chips keep their × whole and
//! clickable however long the tag.

use std::sync::Arc;

use ccm_core::fake::ScenarioData;
use ccm_core::{Command, FakeBackend};
use ccm_domain::backend::MetaCommand;
use ccm_domain::backend::meta::TagDef;
use ccm_ui::State;
use ccm_ui::list::tags::tags_of;
use rune::{Key, Mods, Runtime};

use crate::session_rows::ns;
use crate::support::{
    CMD, TALL, click, data, elements, focused, frames, press, rect, rect_in, right_click, runtime_with, second_window, sent, sid, type_text,
};

fn row(n: u32) -> String {
    format!("session:{}", ns(n))
}

fn on(d: ScenarioData) -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::from_data(d));
    let rt = runtime_with(Arc::clone(&backend), TALL, true);
    (backend, rt)
}

fn metas(backend: &FakeBackend) -> Vec<MetaCommand> {
    sent(backend, |c| match c {
        Command::Meta(MetaCommand::Load) => None,
        Command::Meta(m) => Some(m),
        _ => None,
    })
}

/// Opens session `n`'s editor through its actions menu.
fn edit(rt: &mut Runtime<State>, n: u32, action: &str) {
    right_click(rt, &row(n));
    click(rt, action);
}

fn title(rt: &Runtime<State>, n: u32) -> Option<String> {
    elements(rt).text_in(&row(n), "title").map(str::to_owned)
}

#[test]
fn rename_sets_the_alias_every_window_shows_in_the_row_and_the_header() {
    let (backend, mut rt) = on(data("inbox"));
    let (_, mut other) = second_window(&rt, None);
    click(&mut rt, &row(0x104));
    edit(&mut rt, 0x104, "action-rename");
    assert_eq!(focused(&rt).as_deref(), Some("rename-field"));
    assert_eq!(rt.state.editing.draft.text, "Profile the discovery cache", "the title, selected to type over");
    type_text(&mut rt, "Cache misses");
    press(&mut rt, Key::Enter, Mods::default());
    assert!(rt.state.editor().is_none(), "Return saves and closes");
    assert_eq!(metas(&backend), [MetaCommand::SetAlias { session: sid(&ns(0x104)), alias: Some("Cache misses".into()) }]);
    frames(&mut [&mut rt, &mut other]);
    assert_eq!(title(&rt, 0x104).as_deref(), Some("Cache misses"));
    assert_eq!(elements(&rt).text("session-name"), Some("Cache misses"), "the header follows");
    assert_eq!(title(&other, 0x104).as_deref(), Some("Cache misses"), "and so does the other window");
}

#[test]
fn an_emptied_rename_clears_the_alias_and_an_unchanged_one_writes_nothing() {
    let (backend, mut rt) = on(data("inbox"));
    edit(&mut rt, 0x10c, "action-rename");
    click(&mut rt, "rename-save");
    assert!(metas(&backend).is_empty(), "the alias as stored");
    edit(&mut rt, 0x107, "action-rename");
    assert_eq!(rt.state.editing.draft.text, "Release notes 0.9");
    press(&mut rt, Key::Backspace, Mods::default());
    click(&mut rt, "rename-save");
    assert_eq!(metas(&backend), [MetaCommand::SetAlias { session: sid(&ns(0x107)), alias: None }]);
    rt.frame(0.0);
    assert_eq!(title(&rt, 0x107).as_deref(), Some("Write the release notes"), "back to the CLI's title");
}

#[test]
fn the_note_editor_breaks_lines_on_return_saves_on_cmd_return_and_empty_clears() {
    let (backend, mut rt) = on(data("inbox"));
    edit(&mut rt, 0x104, "action-note");
    assert_eq!(focused(&rt).as_deref(), Some("note-field"));
    assert_eq!(rt.state.editing.draft.text, "Re-run after the cache fix.");
    press(&mut rt, Key::Enter, Mods::default());
    type_text(&mut rt, "Then profile again.");
    assert!(rt.state.editor().is_some(), "Return breaks the line");
    press(&mut rt, Key::Enter, CMD);
    let note = "Re-run after the cache fix.\nThen profile again.".to_owned();
    assert_eq!(metas(&backend), [MetaCommand::SetNote { session: sid(&ns(0x104)), note: Some(note) }]);
    rt.frame(0.0);
    edit(&mut rt, 0x104, "action-note");
    press(&mut rt, Key::Command('a'), CMD);
    press(&mut rt, Key::Backspace, Mods::default());
    click(&mut rt, "note-save");
    assert_eq!(metas(&backend).last(), Some(&MetaCommand::SetNote { session: sid(&ns(0x104)), note: None }));
    rt.frame(0.0);
    assert_eq!(elements(&rt).label_in(&row(0x104), "note"), None, "the row's note mark is gone");
}

#[test]
fn the_tag_editor_adds_suggestions_registers_new_names_and_backspace_removes_the_last() {
    let (backend, mut rt) = on(data("inbox"));
    edit(&mut rt, 0x104, "action-tags");
    assert_eq!(focused(&rt).as_deref(), Some("tag-field"));
    assert!(elements(&rt).has("no-tags"));
    let suggested = |rt: &Runtime<State>| rt.state.tag_suggestions().into_iter().map(|t| t.name.clone()).collect::<Vec<_>>();
    assert_eq!(suggested(&rt), ["bug", "feature", "docs", "needs-a-long-investigation-before-the-release"], "q3 is archived");
    type_text(&mut rt, "fe");
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    let session = sid(&ns(0x104));
    assert_eq!(metas(&backend), [MetaCommand::SetTags { session: session.clone(), tags: vec!["feature".into()] }]);
    rt.frame(0.0);
    assert!(elements(&rt).has("chip:feature") && rt.state.editing.draft.text.is_empty());

    let before = rt.state.data().meta.as_ref().clone();
    type_text(&mut rt, "perf");
    press(&mut rt, Key::Enter, Mods::default());
    let Some(MetaCommand::Save { base, next }) = metas(&backend).pop() else { panic!("a new tag is a save") };
    assert_eq!(base, before, "against the document the editor showed");
    assert!(next.tags.iter().any(|t: &TagDef| t.name == "perf" && !t.archived), "registered");
    assert_eq!(tags_of(&next, &session), ["feature", "perf"]);
    rt.frame(0.0);
    assert!(elements(&rt).has("chip:perf") && rt.state.data().meta.tags.iter().any(|t| t.name == "perf"));

    press(&mut rt, Key::Backspace, Mods::default());
    assert_eq!(metas(&backend).pop(), Some(MetaCommand::SetTags { session: session.clone(), tags: vec!["feature".into()] }));
    rt.frame(0.0);
    click(&mut rt, "suggest:bug");
    assert_eq!(metas(&backend).pop(), Some(MetaCommand::SetTags { session: session.clone(), tags: vec!["feature".into(), "bug".into()] }));
    assert_eq!(focused(&rt).as_deref(), Some("tag-field"), "a press on a suggestion keeps the field focused");
    click(&mut rt, "editor-archived");
    assert!(suggested(&rt).contains(&"q3".to_owned()));
    click(&mut rt, "tags-done");
    rt.frame(0.0);
    assert!(rt.state.editor().is_none());
    let tree = elements(&rt);
    let chips: Vec<&str> = tree.texts_under(&row(0x104)).into_iter().filter(|t| ["feature", "bug", "perf"].contains(t)).collect();
    assert_eq!(chips, ["feature", "bug"], "the row's chips");
}

#[test]
fn a_very_long_tag_truncates_its_name_and_keeps_its_remove_button_inside_and_clickable() {
    let long: String = "an-unusually-long-tag-".repeat(6).chars().take(120).collect();
    let mut d = data("inbox");
    d.meta.tags.push(TagDef { name: long.clone(), color: "#a371f7".into(), archived: false });
    d.meta.sessions.entry(ns(0x104)).or_default().tags = vec![long.clone(), "bug".into()];
    let (backend, mut rt) = on(d);
    edit(&mut rt, 0x104, "action-tags");
    let chip = format!("chip:{long}");
    let [ex, _, ew, _] = rect(&rt, "tags-editor");
    let [cx, cy, cw, ch] = rect(&rt, &chip);
    assert!(cx >= ex && cx + cw <= ex + ew, "the chip fits the card: chip {cx}..{}, card {ex}..{}", cx + cw, ex + ew);
    let [xx, xy, xw, xh] = rect_in(&rt, &chip, "remove");
    assert!(xw > 0.0 && xx >= cx && xx + xw <= cx + cw && xy >= cy && xy + xh <= cy + ch, "the × sits inside its chip");
    let [nx, _, nw, _] = rect_in(&rt, &chip, "name");
    assert!(nx + nw <= xx, "the name truncates before the ×");
    let (x, y) = (xx + xw / 2.0, xy + xh / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert_eq!(metas(&backend), [MetaCommand::SetTags { session: sid(&ns(0x104)), tags: vec!["bug".into()] }]);
}
