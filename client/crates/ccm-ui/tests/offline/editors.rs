//! Rename's inline field, Note… and Tags… through their real fields and buttons: each writes `session-meta.json` with exactly what was
//! typed, and what it stores shows in the row and the header of every window. The tag editor's chips keep their ×
//! whole and clickable however long the tag.

use ccm_domain::backend::meta::{MetaDoc, SessionMeta, TagDef};
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_ui::WindowShell;
use ccm_ui::list::tags::tags_of;
use ccm_ui::state::row_menu::more_key;
use rune::{Key, Mods, Runtime, TextEdit};

use crate::support::{
    CMD, LONG_TAG, TALL, TestApp, click, elements, escape, focused, frames, inbox, press, rect, rect_in, right_click, stored_meta,
    type_text,
};

/// Opens fixture `name`'s editor through its actions menu.
fn edit(app: &mut TestApp, name: &str, action: &str) {
    let row = app.row(name);
    right_click(&mut app.rt, &row);
    click(&mut app.rt, action);
}

fn title(app: &TestApp, rt: &Runtime<WindowShell>, name: &str) -> Option<String> {
    elements(rt).text_in(&app.row(name), "title").map(str::to_owned)
}

/// What the file holds for fixture `name`'s session, once the backend has written `want`.
fn stored(app: &mut TestApp, name: &str, want: impl Fn(&SessionMeta) -> bool) -> MetaDoc {
    let id = app.id(name).to_owned();
    let config = app.config.clone();
    app.pump_until(&format!("{name}'s meta"), |_| {
        let doc = ccm_core::persist::MetaStore::new(config.meta_json()).load().map(|s| s.doc).unwrap_or_default();
        want(&doc.sessions.get(&id).cloned().unwrap_or_default())
    });
    stored_meta(app)
}

#[test]
fn rename_turns_the_rows_name_into_a_field_holding_its_title_and_return_saves_the_alias_every_window_shows() {
    let mut app = inbox().size(TALL).start();
    let (_, mut other) = app.second_window(None);
    let row = app.row("inbox/discovery");
    click(&mut app.rt, &row);
    edit(&mut app, "inbox/discovery", "action-rename");
    assert_eq!(focused(&app.rt).as_deref(), Some("rename-field"));
    assert!(!elements(&app.rt).has("editor-scrim"), "inline, no modal over the window");
    let (field, at) = (rect(&app.rt, "rename-field"), rect(&app.rt, &row));
    assert!(field[1] >= at[1] && field[1] + field[3] <= at[1] + at[3], "the field sits in its row: {field:?} in {at:?}");
    let id = app.rt.state.session().renaming().cloned().unwrap();
    assert!(!elements(&app.rt).has(&more_key(&id)), "no ⋯ while it is up");
    let titled = app.listed("inbox/discovery").title;
    assert_eq!(app.rt.state.session().renaming.draft.text, titled, "the CLI's auto-generated title, selected to type over");
    type_text(&mut app.rt, "Cache misses");
    press(&mut app.rt, Key::Enter, Mods::default());
    assert!(app.rt.state.session().renaming().is_none() && !elements(&app.rt).has("rename-field"), "Return saves and puts the name back");
    stored(&mut app, "inbox/discovery", |m| m.alias.as_deref() == Some("Cache misses"));
    frames(&mut [&mut app.rt, &mut other]);
    assert_eq!(title(&app, &app.rt, "inbox/discovery").as_deref(), Some("Cache misses"));
    assert_eq!(elements(&app.rt).text("session-name"), Some("Cache misses"), "the header follows");
    assert_eq!(title(&app, &other, "inbox/discovery").as_deref(), Some("Cache misses"), "and so does the other window");
    edit(&mut app, "inbox/discovery", "action-rename");
    assert_eq!(app.rt.state.session().renaming.draft.text, "Cache misses", "an alias, once set, is what the field holds");
}

#[test]
fn an_emptied_rename_clears_the_alias_and_an_unchanged_one_writes_nothing() {
    let mut app = inbox().size(TALL).start();
    let before = stored_meta(&app);
    edit(&mut app, "inbox/tokens", "action-rename");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.rt.frame(0.0);
    assert_eq!(stored_meta(&app), before, "the alias as stored");
    edit(&mut app, "inbox/notes", "action-rename");
    assert_eq!(app.rt.state.session().renaming.draft.text, "Release notes 0.9");
    press(&mut app.rt, Key::Backspace, Mods::default());
    press(&mut app.rt, Key::Enter, Mods::default());
    stored(&mut app, "inbox/notes", |m| m.alias.is_none());
    let row = app.row("inbox/notes");
    app.pump_until("the CLI's title", |rt| elements(rt).text_in(&row, "title") != Some("Release notes 0.9"));
    assert_eq!(title(&app, &app.rt, "inbox/notes"), Some(app.listed("inbox/notes").title), "back to the CLI's title");
}

#[test]
fn escape_or_a_press_elsewhere_cancels_a_rename_and_writes_nothing() {
    let mut app = inbox().size(TALL).start();
    let before = stored_meta(&app);
    let shown = title(&app, &app.rt, "inbox/discovery");
    edit(&mut app, "inbox/discovery", "action-rename");
    type_text(&mut app.rt, "Never kept");
    escape(&mut app.rt);
    assert!(app.rt.state.session().renaming().is_none() && !elements(&app.rt).has("rename-field"), "Escape cancels");
    assert_eq!(title(&app, &app.rt, "inbox/discovery"), shown);
    edit(&mut app, "inbox/discovery", "action-rename");
    type_text(&mut app.rt, "Never kept either");
    click(&mut app.rt, "session-filter");
    assert!(app.rt.state.session().renaming().is_none(), "leaving the field cancels");
    assert_eq!(focused(&app.rt).as_deref(), Some("session-filter"), "and the press lands where it was aimed");
    app.rt.frame(0.0);
    assert_eq!(stored_meta(&app), before, "nothing written");
}

#[test]
fn the_note_editor_breaks_lines_on_return_saves_on_cmd_return_and_empty_clears() {
    let mut app = inbox().size(TALL).start();
    edit(&mut app, "inbox/discovery", "action-note");
    assert_eq!(focused(&app.rt).as_deref(), Some("note-field"));
    assert_eq!(app.rt.state.session().editing.draft.text, "Re-run after the cache fix.");
    press(&mut app.rt, Key::Enter, Mods::default());
    type_text(&mut app.rt, "Then profile again.");
    assert!(app.rt.state.session().editor().is_some(), "Return breaks the line");
    press(&mut app.rt, Key::Enter, CMD);
    stored(&mut app, "inbox/discovery", |m| m.note.as_deref() == Some("Re-run after the cache fix.\nThen profile again."));
    edit(&mut app, "inbox/discovery", "action-note");
    press(&mut app.rt, Key::Command('a'), CMD);
    press(&mut app.rt, Key::Backspace, Mods::default());
    click(&mut app.rt, "note-save");
    stored(&mut app, "inbox/discovery", |m| m.note.is_none());
    let row = app.row("inbox/discovery");
    app.pump_until("the note mark to go", |rt| elements(rt).label_in(&row, "note").is_none());
}

#[test]
fn the_tag_editor_adds_suggestions_registers_new_names_and_backspace_removes_the_last() {
    let mut app = inbox().size(TALL).start();
    edit(&mut app, "inbox/discovery", "action-tags");
    assert_eq!(focused(&app.rt).as_deref(), Some("tag-field"));
    assert!(elements(&app.rt).has("no-tags"));
    let suggested =
        |rt: &Runtime<WindowShell>| rt.state.session().tag_suggestions().into_iter().map(|t| t.name.clone()).collect::<Vec<_>>();
    assert_eq!(suggested(&app.rt), ["bug", "feature", "docs", LONG_TAG], "q3 is archived");
    type_text(&mut app.rt, "fe");
    press(&mut app.rt, Key::Down, Mods::default());
    press(&mut app.rt, Key::Enter, Mods::default());
    stored(&mut app, "inbox/discovery", |m| m.tags == ["feature"]);
    app.pump_until("the feature chip", |rt| elements(rt).has("chip:feature"));
    assert!(app.rt.state.session().editing.draft.text.is_empty());

    type_text(&mut app.rt, "perf");
    press(&mut app.rt, Key::Enter, Mods::default());
    let doc = stored(&mut app, "inbox/discovery", |m| m.tags == ["feature", "perf"]);
    assert!(doc.tags.iter().any(|t: &TagDef| t.name == "perf" && !t.archived), "registered");
    assert_eq!(tags_of(&doc, &app.sid("inbox/discovery")), ["feature", "perf"]);
    app.pump_until("the perf chip", |rt| {
        elements(rt).has("chip:perf") && rt.state.session().data().meta.tags.iter().any(|t| t.name == "perf")
    });

    press(&mut app.rt, Key::Backspace, Mods::default());
    stored(&mut app, "inbox/discovery", |m| m.tags == ["feature"]);
    app.rt.frame(0.0);
    click(&mut app.rt, "suggest:bug");
    assert_eq!(focused(&app.rt).as_deref(), Some("tag-field"), "a press on a suggestion keeps the field focused");
    stored(&mut app, "inbox/discovery", |m| m.tags == ["feature", "bug"]);
    app.rt.frame(0.0);
    click(&mut app.rt, "editor-archived");
    assert!(suggested(&app.rt).contains(&"q3".to_owned()));
    click(&mut app.rt, "tags-done");
    app.rt.frame(0.0);
    assert!(app.rt.state.session().editor().is_none());
    let tree = elements(&app.rt);
    let chips: Vec<&str> =
        tree.texts_under(&app.row("inbox/discovery")).into_iter().filter(|t| ["feature", "bug", "perf"].contains(t)).collect();
    assert_eq!(chips, ["feature", "bug"], "the row's chips");
}

#[test]
fn a_very_long_tag_truncates_its_name_and_keeps_its_remove_button_inside_and_clickable() {
    let long: String = "an-unusually-long-tag-".repeat(6).chars().take(120).collect();
    let seeded = long.clone();
    let mut app = inbox()
        .meta(move |m, ids| {
            m.tags.push(TagDef { name: seeded.clone(), color: "#a371f7".into(), archived: false });
            m.sessions.entry(ids["inbox/discovery"].clone()).or_default().tags = vec![seeded, "bug".into()];
        })
        .size(TALL)
        .start();
    edit(&mut app, "inbox/discovery", "action-tags");
    let chip = format!("chip:{long}");
    let [ex, _, ew, _] = rect(&app.rt, "tags-editor");
    let [cx, cy, cw, ch] = rect(&app.rt, &chip);
    assert!(cx >= ex && cx + cw <= ex + ew, "the chip fits the card: chip {cx}..{}, card {ex}..{}", cx + cw, ex + ew);
    let [xx, xy, xw, xh] = rect_in(&app.rt, &chip, "remove");
    assert!(xw > 0.0 && xx >= cx && xx + xw <= cx + cw && xy >= cy && xy + xh <= cy + ch, "the × sits inside its chip");
    let [nx, _, nw, _] = rect_in(&app.rt, &chip, "name");
    assert!(nx + nw <= xx, "the name truncates before the ×");
    let (x, y) = (xx + xw / 2.0, xy + xh / 2.0);
    app.rt.pointer_move(x, y);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    app.rt.frame(0.0);
    stored(&mut app, "inbox/discovery", |m| m.tags == ["bug"]);
}

#[test]
fn a_rename_whose_row_leaves_the_list_ends_and_hands_escape_back() {
    let mut app = inbox().size(TALL).start();
    edit(&mut app, "inbox/discovery", "action-rename");
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.filters.text = TextEdit::new("zyzzyva");
        s.filters_changed();
    });
    frames(&mut [&mut app.rt]);
    assert!(app.rt.state.session().renaming().is_none(), "the filter took its row away");
    assert_ne!(app.rt.state.session().esc_snapshot().focus, KeyFocus::EscLocal, "Escape is the window's again");
}
