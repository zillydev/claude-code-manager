use ccm_domain::backend::meta::SessionMeta;

use super::*;

fn sid() -> SessionId {
    SessionId::new("00000000-0000-4000-8000-000000000001").unwrap_or_else(|e| panic!("{e}"))
}

fn tag(name: &str, archived: bool) -> TagDef {
    TagDef { name: name.into(), color: "#e5534b".into(), archived }
}

fn doc() -> MetaDoc {
    let mut doc = MetaDoc { tags: vec![tag("bug", false), tag("Docs", false), tag("q3", true)], ..MetaDoc::default() };
    doc.sessions.insert(sid().to_string(), SessionMeta { tags: vec!["bug".into()], ..SessionMeta::default() });
    doc
}

fn names(tags: Vec<&TagDef>) -> Vec<&str> {
    tags.into_iter().map(|t| t.name.as_str()).collect()
}

#[test]
fn suggestions_leave_out_the_sessions_own_tags_and_archived_ones_unless_asked() {
    let doc = doc();
    assert_eq!(names(suggestions(&doc, &sid(), "", false)), ["Docs"]);
    assert_eq!(names(suggestions(&doc, &sid(), "", true)), ["Docs", "q3"]);
    assert_eq!(names(suggestions(&doc, &sid(), " doc", false)), ["Docs"], "any case, trimmed");
    assert!(suggestions(&doc, &sid(), "zzz", true).is_empty());
}

#[test]
fn adding_a_registered_tag_sets_the_sessions_tags_in_the_registrys_spelling() {
    let doc = doc();
    let want = MetaCommand::SetTags { session: sid(), tags: vec!["bug".into(), "Docs".into()] };
    assert_eq!(add(&doc, &sid(), " docs "), Some(want));
    assert_eq!(add(&doc, &sid(), "BUG"), None, "already on it");
    assert_eq!(add(&doc, &sid(), "  "), None);
}

#[test]
fn adding_a_new_name_registers_it_in_the_same_three_way_save() {
    let doc = doc();
    let Some(MetaCommand::Save { base, next }) = add(&doc, &sid(), "perf") else { panic!("a save") };
    assert_eq!(base, doc);
    let Some(def) = next.tags.last() else { panic!("no tags") };
    assert_eq!((def.name.as_str(), def.color.as_str(), def.archived), ("perf", next_palette_color(&doc.tags), false));
    assert_eq!(tags_of(&next, &sid()), ["bug", "perf"]);
}

#[test]
fn removing_takes_only_that_tag_off() {
    let doc = doc();
    assert_eq!(remove(&doc, &sid(), "bug"), Some(MetaCommand::SetTags { session: sid(), tags: Vec::new() }));
    assert_eq!(remove(&doc, &sid(), "Docs"), None);
}

#[test]
fn a_tag_already_on_the_session_in_another_case_is_neither_suggested_nor_added_twice() {
    let doc = doc();
    assert_eq!(add(&doc, &sid(), "BUG"), None, "machines merge tags by name in any case");
    assert!(!names(suggestions(&doc, &sid(), "", false)).contains(&"bug"));
    assert!(remove(&doc, &sid(), "Bug").is_some_and(|c| matches!(c, MetaCommand::SetTags { tags, .. } if tags.is_empty())));
}
