//! A drawn menu's headers and rules: which row draws a section's header (`header_at`) and which a rule (`rule_at`).

use super::{MenuItem, Pick, header_at, rule_at};

/// Rows in order, each its section and whether it carries the pinned pick's divider.
fn items(rows: &[(Option<&str>, bool)]) -> Vec<MenuItem> {
    let item = |(at, (section, divider)): (usize, &(Option<&str>, bool))| MenuItem {
        section: section.map(str::to_owned),
        divider: *divider,
        ..MenuItem::new(Pick::Window(None), format!("row {at}"), false)
    };
    rows.iter().enumerate().map(item).collect()
}

fn headers(items: &[MenuItem]) -> Vec<Option<&str>> {
    (0..items.len()).map(|at| header_at(items, at)).collect()
}

fn rules(items: &[MenuItem]) -> Vec<bool> {
    (0..items.len()).map(|at| rule_at(items, at)).collect()
}

#[test]
fn a_section_heads_its_first_row_only() {
    let list = items(&[(None, false), (Some("core"), false), (Some("core"), false)]);
    assert_eq!(headers(&list), [None, Some("core"), None]);
    assert_eq!(rules(&list), [false; 3], "a section running to the end needs no rule, and its header draws its own");
    assert_eq!(headers(&items(&[(Some("core"), false), (Some("core"), false)])), [Some("core"), None], "the first row too");
}

#[test]
fn each_of_two_sections_that_meet_gets_a_header_and_no_extra_rule() {
    let list = items(&[(Some("a"), false), (Some("a"), false), (Some("b"), false), (Some("b"), false)]);
    assert_eq!(headers(&list), [Some("a"), None, Some("b"), None]);
    assert_eq!(rules(&list), [false; 4]);
}

#[test]
fn the_first_row_past_a_section_and_a_divider_get_a_rule() {
    let list = items(&[(None, false), (None, true), (Some("core"), false), (Some("core"), false), (None, false), (None, false)]);
    assert_eq!(headers(&list), [None, None, Some("core"), None, None, None]);
    assert_eq!(rules(&list), [false, true, false, false, true, false]);
}

#[test]
fn rows_clear_of_any_section_get_no_rule() {
    let list = items(&[(None, false), (None, false), (None, false)]);
    assert_eq!(headers(&list), [None; 3]);
    assert_eq!(rules(&list), [false; 3]);
}
