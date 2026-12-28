//! What the project selector edits in place: a row's ⋯ menu, the types it can change to and the repos it can be listed
//! under, its name as a field, its aliases as chips over a field, and what refused its archive: open todos, a section its
//! type needs, or checkouts with work kept nowhere else.

use ccm_domain::MachineId;
use ccm_domain::backend::projects::{CopyBlocker, WorkspaceRecord};
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Align, El, Side, Span, Tx, col, el, row, text};

use super::super::parts::{boxed, button, choice, glyph, hairline, hard_scrolling, input, menu_surface};
use super::menu::key_hints;
use crate::list::paths::abbreviate;
use crate::list::registry::{BETWEEN, Project, capitalized, kind_name};
use crate::state::State;
use crate::state::projects::{ProjectEdit, Refusal, RepoChoice, on_picker_key, repo_key};
use crate::tokens::glyphs::CLOSE;
use crate::tokens::glyphs::chat::TRIANGLE_ALERT;
use crate::tokens::{Theme, Tone, ems, radii, size};

/// Its actions, hanging under the row's ⋯ (`anchor`) by its right edge.
pub(super) fn menu(s: &State, project: &str, anchor: String, cursor: usize, t: &Theme) -> El {
    let edits = Project::find(&s.data().projects, project).map(|p| s.project_edits(p)).unwrap_or_default();
    let items = edits.into_iter().enumerate().flat_map(|(at, edit)| {
        let project = project.to_owned();
        let item = menu_item(edit.key(), edit.label(), at == cursor, t).on_press(move |s: &mut State| s.take_project_edit(&project, edit));
        let parts = at > 0 && matches!(edit, ProjectEdit::Archive | ProjectEdit::Unarchive);
        let rule = parts.then(|| col().key("project-menu-rule").w_full().py(t.space.xs).child(hairline(t)));
        rule.into_iter().chain([item])
    });
    hanging("Actions", anchor, items, t)
}

/// The types it can change to, in the ⋯ menu's place.
pub(super) fn kinds(s: &State, project: &str, anchor: String, cursor: usize, t: &Theme) -> El {
    let head = menu_head("project-kinds", "Change type to", t);
    let items = s.other_kinds(project).into_iter().enumerate().map(|(at, k)| {
        let (project, kind) = (project.to_owned(), k.key.clone());
        let item = menu_item(&format!("kind:{kind}"), &capitalized(&kind_name(&kind)), at == cursor, t);
        item.on_press(move |s: &mut State| s.change_kind(&project, &kind))
    });
    hanging("Change type", anchor, [head].into_iter().chain(items), t)
}

const REPOS_LEGEND: [(&str, &str); 3] = [("↑↓", "move"), ("↵", "link"), ("esc", "cancel")];

/// The repos it can be listed under, by the field over them and what its keys do, in the ⋯ menu's place.
pub(super) fn repos(s: &State, project: &str, anchor: String, cursor: usize, t: &Theme) -> El {
    let doc = &s.data().projects;
    let linked = doc.workspace(project).is_some_and(|w| doc.repo_of(w).is_some());
    let does = if linked { "Change repo to" } else { "Link to repo" };
    let choices = s.repo_choices(project);
    let lit = cursor.min(choices.len().saturating_sub(1));
    let field = boxed(field(s, "project-repo", "Find a repo", "Find a repo…", t), t);
    let field = col().w_full().px(t.space.sm).pt(t.space.xxs).pb(t.space.sm).child(field);
    let list: Vec<El> = if choices.is_empty() {
        vec![text("Nothing matches").key("repos-empty").px(t.space.md).py(t.space.xs).font(t.font.detail).color(t.p.muted)]
    } else {
        choices.into_iter().enumerate().map(|(at, choice)| repo_item(project, choice, at == lit, t)).collect()
    };
    let list = col().key("project-repo-items").w_full().shrink().min_h(size::ZERO).children(list);
    let list = hard_scrolling(list, t).max_h(t.em(ems::MENU_LIST));
    let foot = col().w_full().px(t.space.md).pt(t.space.xs + t.space.xxs).pb(t.space.xxs);
    let foot = foot.child(key_hints("project-repos-legend", &REPOS_LEGEND, t));
    let menu = hanging(does, anchor, [menu_head("project-repos", does, t), field, hairline(t), list, hairline(t), foot], t);
    menu.w(t.em(ems::MODE_MENU))
}

fn repo_item(project: &str, choice: RepoChoice<'_>, lit: bool, t: &Theme) -> El {
    let (project, repo) = (project.to_owned(), choice.repo.id.clone());
    let item = menu_item(&repo_key(&repo), &choice.repo.name, lit, t).gap(t.space.sm);
    let says = choice.alias.map(|alias| format!("alias {alias}")).or_else(|| choice.open.then(|| "open".to_owned()));
    let says = says.map(|says| {
        let says = text(says).key("repo-says").align(Align::End).shrink().truncate().min_w(t.min_text_w());
        says.font(t.font.caption).color(t.p.muted_on(lit))
    });
    item.child(el().grow(size::FILL)).children(says).on_press(move |s: &mut State| s.set_linked_repo(&project, Some(&repo)))
}

fn menu_head(key: &str, says: &str, t: &Theme) -> El {
    let head = text(says.to_owned()).key(key).px(t.space.md).pt(t.space.xs).pb(t.space.xxs);
    head.font(t.font.caption).color(t.p.muted)
}

fn menu_item(key: &str, says: &str, lit: bool, t: &Theme) -> El {
    let shape = row().key(key.to_owned()).label(says).w_full().px(t.space.md).py(t.space.xs + t.space.xxs).center_y();
    let item = button(shape)
        .role("menuitem")
        .hover_fill(t.p.hover)
        .child(text(says.to_owned()).shrink().truncate().font(t.font.detail).color(t.p.text));
    if lit { item.fill(t.p.highlight) } else { item }
}

fn hanging(label: &str, anchor: String, items: impl IntoIterator<Item = El>, t: &Theme) -> El {
    let surface = col().key("project-menu").role("menu").label(label).min_w(t.em(ems::MENU_MIN));
    let surface = surface.anchored_fit(anchor, Side::Bottom, Align::End, size::MENU_GAP);
    menu_surface(surface, t).modal_tx(true, |s: &mut State, _tx: &mut Tx| s.leave_inline()).on_key_preview(on_picker_key).children(items)
}

/// The field every edit types in, outlined in the accent.
fn field(s: &State, key: &str, label: &str, placeholder: &str, t: &Theme) -> El {
    input(&s.menu.picker.field, t.font.detail, key, label, placeholder, t)
        .single_line()
        .w_full()
        .on_edit(|s: &mut State| &mut s.menu.picker.field)
        .on_input_change(|s: &mut State, tx: &mut Tx| {
            s.field_edited();
            s.follow_repo(tx);
        })
        .on_focus_change(|s: &mut State, focused: bool, _tx: &mut Tx| s.focus_moved(KeyFocus::Other, focused))
}

/// The row's name as a field, over what saving it does to the old one or, in red, why the last one was refused.
pub(super) fn rename(s: &State, project: &str, refused: Option<&str>, t: &Theme) -> El {
    let old = s.data().projects.workspace(project).map(|p| p.name.as_str()).unwrap_or_default();
    let edge = if refused.is_some() { t.p.danger } else { t.p.accent };
    let field = field(s, "project-name", "Workspace name", "Name this workspace", t);
    let field = field.radius(radii::CONTROL).fill(t.p.inset).border(size::BORDER, edge);
    let named =
        |lead: &str, rest: &str| text(format!("{lead}{old}{rest}")).spans([Span::new(lead.len(), lead.len() + old.len()).color(t.p.text)]);
    let typed = s.menu.picker.field.text.trim();
    let recased = typed != old && typed.to_lowercase() == old.to_lowercase();
    let says = match s.keeps_name(project) {
        Some(_) if recased => text("Changes only the capitals, so no alias is kept").truncate(),
        Some(true) => named("Keeps ", " as an alias").truncate(),
        Some(false) => named("Drops ", ", as another workspace goes by it").wrap(),
        None => text("A name you type is never replaced by the AI title").truncate(),
    };
    let note = || says.key("project-name-note").w_full().font(t.font.caption).color(t.p.muted);
    let under = refused.map(|why| refusal_line("rename-refused", why, t)).unwrap_or_else(note);
    col().key("project-rename-box").py(t.space.xs).gap(t.space.xs).child(field).child(under)
}

/// Why the registry refused what the field over it holds.
fn refusal_line(key: &str, why: &str, t: &Theme) -> El {
    text(why.to_owned()).key(key).role("alert").w_full().wrap_anywhere().font(t.font.caption).color(t.p.danger)
}

/// The aliases as chips, each with its ×, over the field that adds one; a refused one says whose it is in red.
pub(super) fn aliases(s: &State, project: &str, refused: Option<&str>, t: &Theme) -> El {
    let p = s.data().projects.workspace(project);
    let chips = p.into_iter().flat_map(|p| &p.aliases).map(|alias| chip(project, alias, t));
    let chips = row().key("alias-chips").w_full().flex_wrap().gap(t.space.xs).px(t.space.xs).pt(t.space.xs).children(chips);
    let edge = if refused.is_some() { t.p.danger } else { t.p.accent };
    let field = field(s, "project-alias", "Add an alias", "Add an alias", t);
    let boxed = col().key("alias-box").w_full().radius(radii::CONTROL).fill(t.p.inset).border(size::BORDER, edge);
    let boxed = boxed.children(p.filter(|p| !p.aliases.is_empty()).map(|_| chips)).child(field);
    let refused = refused.map(|why| refusal_line("alias-refused", why, t));
    let kept = p.map(|p| folder_stays(s, p, t));
    col().key("project-alias-box").pb(t.space.sm).gap(t.space.xs).child(boxed).children(refused).children(kept)
}

fn chip(project: &str, alias: &str, t: &Theme) -> El {
    let (id, name) = (project.to_owned(), alias.to_owned());
    let remove = button(row().key("remove").label(format!("Remove alias {alias}")).size(size::CHIP_CLOSE, size::CHIP_CLOSE).center())
        .radius(radii::PILL)
        .hover_fill(t.p.hover)
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut State| s.remove_project_alias(&id, &name))
        .child(glyph(&CLOSE, size::CHIP_CLOSE_ICON).color(t.p.muted));
    let says = text(alias.to_owned()).key("name").shrink().truncate().font(t.font.caption).color(t.p.text);
    let shell = row().key(format!("alias:{alias}")).shrink().min_w(size::ZERO).pl(t.space.sm).pr(t.space.xxs).py(t.space.xxs);
    shell.gap(t.space.xxs).center_y().radius(radii::PILL).border(size::BORDER, t.p.border).child(says).child(remove)
}

/// An alias or a name never moves the folder sessions run in.
fn folder_stays(s: &State, p: &WorkspaceRecord, t: &Theme) -> El {
    let says = text("Folder stays").font(t.font.caption).color(t.p.muted);
    let path = abbreviate(&p.path, s.data().home_of(&MachineId::Local));
    let path = text(path).key("project-folder").shrink().truncate().font(t.font.mono_small).color(t.p.text);
    row().key("folder-stays").w_full().gap(t.space.xs).center_y().child(says).child(path)
}

/// Nothing was archived: the open todos that live there or the section its type needs, how to clear that, and the choice
/// to keep the workspace (the default) or archive it all the same.
pub(super) fn refused(s: &State, project: &str, why: &Refusal, force: bool, t: &Theme) -> El {
    let (says, listed, ways, anyway): (String, Vec<El>, El, &str) = match why {
        Refusal::Todos(todos) => {
            let count = if todos.len() == 1 { "1 open todo".to_owned() } else { format!("{} open todos", todos.len()) };
            let listed = todos.iter().map(|todo| {
                let id = text(format!("[{}]", todo.id)).key("todo-id").font(t.font.mono_control).color(t.p.warning);
                let title = text(todo.title.clone()).key("todo-title").shrink().truncate().font(t.font.control).color(t.p.text);
                row().key(format!("blocker:{}", todo.id)).w_full().gap(t.space.sm).center_y().child(id).child(title)
            });
            let ways = "Finish or move them with ccm todo done or ccm todo move.";
            let commands = ["ccm todo done", "ccm todo move"].into_iter();
            let commands = commands.filter_map(|c| ways.find(c).map(|at| Span::new(at, at + c.len()).mono()));
            let ways = advice("blocked-ways", ways, t).spans(commands.collect::<Vec<_>>());
            (count, listed.collect(), ways, "Archive anyway leaves them open.")
        }
        Refusal::Enabled => {
            let ways = advice("blocked-ways", "Pausing stops its schedule. Bringing it back never enables it again.", t);
            ("the automation is enabled".to_owned(), Vec::new(), ways, "Pause & archive also skips the open-todo check.")
        }
        Refusal::Empty { path, section } => {
            let path = text(abbreviate(path, s.data().home_of(&MachineId::Local))).key("empty-path").w_full().wrap_anywhere();
            let path = path.font(t.font.mono_control).color(t.p.warning);
            let ways = advice("blocked-ways", &format!("Fill in ## {section}, then archive again."), t);
            (format!("{section} is empty"), vec![path], ways, "Archive anyway skips this check and the open-todo check.")
        }
    };
    let id = project.to_owned();
    let does = if *why == Refusal::Enabled { ProjectEdit::PauseArchive.label() } else { "Archive anyway" };
    let forced = choice("project-force", does, Tone::Danger, force, t).on_press(move |s: &mut State| s.archive_project(&id, true));
    let choices = row().w_full().flex_wrap().gap(t.space.sm).child(back("Keep workspace", !force, t)).child(forced);
    refusal(&says, listed.into_iter(), [ways, choices, advice("blocked-force", anyway, t)], t)
}

/// Nothing was archived: the checkouts in `project` holding work kept nowhere else, each by its folder and why.
pub(super) fn unsafe_copies(s: &State, project: &str, copies: &[CopyBlocker], t: &Theme) -> El {
    let count = if copies.len() == 1 {
        "1 checkout isn’t safe to remove".to_owned()
    } else {
        format!("{} checkouts aren’t safe to remove", copies.len())
    };
    let root = s.data().projects.workspace(project).map(|w| format!("{}/", w.path)).unwrap_or_default();
    let listed = copies.iter().map(|copy| {
        let folder = copy.folder.strip_prefix(&root).unwrap_or(&copy.folder);
        // A checkout opened under another name does not say whose it is.
        let named = folder.split(['/', '@']).any(|part| part == copy.repo);
        let place = if named { folder.to_owned() } else { format!("{folder} ({})", copy.repo) };
        let says = text(format!("{place}{BETWEEN}{}", copy.reason_there())).key(format!("copy:{folder}")).w_full().wrap_anywhere();
        says.spans([Span::new(0, folder.len()).mono().color(t.p.warning)]).font(t.font.control).color(t.p.muted)
    });
    let rest = [
        advice("unsafe-ways", "Commit the work to a branch, or discard it, then archive again.", t),
        row().w_full().child(back("OK", true, t)),
    ];
    refusal(&count, listed, rest, t)
}

/// Nothing was archived: the sessions still working in the workspace, by name.
pub(super) fn working(sessions: &[String], t: &Theme) -> El {
    let (count, ways) = match sessions.len() {
        1 => ("1 session is still working".to_owned(), "Wait for it to finish or stop it, then archive again."),
        n => (format!("{n} sessions are still working"), "Wait for them to finish or stop them, then archive again."),
    };
    let listed = sessions
        .iter()
        .enumerate()
        .map(|(at, name)| text(name.clone()).key(format!("working:{at}")).w_full().truncate().font(t.font.control).color(t.p.text));
    let rest = [advice("working-ways", ways, t), row().w_full().child(back("OK", true, t))];
    refusal(&count, listed, rest, t)
}

/// `Not archived` and why, then each thing that refused it and the ways on, all under the title.
fn refusal(why: &str, listed: impl Iterator<Item = El>, rest: impl IntoIterator<Item = El>, t: &Theme) -> El {
    let title = text(format!("Not archived — {why}")).key("blocked-title").shrink().truncate().font(t.font.control_bold).color(t.p.text);
    let mark = glyph(&TRIANGLE_ALERT, size::META_ICON).color(t.p.warning);
    let body = col()
        .key("blocked-body")
        .w_full()
        .pl(size::META_ICON + t.space.sm)
        .gap(t.space.sm)
        .child(col().w_full().gap(t.space.xs).children(listed))
        .children(rest);
    let card = col()
        .key("project-blocked")
        .role("alert")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .px(t.space.md)
        .py(t.space.sm)
        .gap(t.space.sm)
        .child(row().w_full().gap(t.space.sm).center_y().child(mark).child(title))
        .child(body);
    let rail = el().w(size::ROW_RAIL).self_stretch().fill(t.p.warning);
    row().w_full().fill(t.p.tag_fill(t.p.warning)).child(rail).child(card)
}

fn advice(key: &str, says: &str, t: &Theme) -> El {
    text(says.to_owned()).key(key).w_full().wrap().font(t.font.caption).color(t.p.muted)
}

/// The card's way back to the list, its archive given up.
fn back(says: &str, lit: bool, t: &Theme) -> El {
    choice("project-keep", says, Tone::Text, lit, t).on_press(State::leave_inline)
}
