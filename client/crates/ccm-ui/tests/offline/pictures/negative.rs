//! Each layout invariant fails on a synthetic tree built to break it, naming the element, and a clean tree passes, so a
//! green matrix means the layouts hold rather than that the checks never fire.

use super::invariants::{Node, violations};

const WINDOW: (f32, f32) = (400.0, 300.0);
const IDS: &[String] = &[];

fn node(path: &str, rect: [f32; 4]) -> Node {
    let key = path.rsplit('/').next().map(str::to_owned);
    Node { key, path: path.to_owned(), rect, visible: rect, live: true, ..Node::default() }
}

fn text(path: &str, rect: [f32; 4], s: &str) -> Node {
    Node { text: Some(s.to_owned()), text_size: Some([rect[2], rect[3]]), ..node(path, rect) }
}

/// A session row with a title and a time side by side, a tag chip with its ×, all inside a 400×300 window.
fn clean() -> Vec<Node> {
    vec![
        node("app-root", [0.0, 0.0, 400.0, 300.0]),
        node("app-root/session:a", [0.0, 0.0, 300.0, 40.0]),
        text("app-root/session:a/title", [8.0, 8.0, 200.0, 16.0], "Fix the flaky login test"),
        text("app-root/session:a/updated", [260.0, 8.0, 30.0, 16.0], "1h"),
        node("app-root/chip:bug", [8.0, 50.0, 60.0, 18.0]),
        text("app-root/chip:bug/name", [12.0, 51.0, 36.0, 16.0], "bug"),
        Node { focusable: true, ..node("app-root/chip:bug/remove", [50.0, 52.0, 14.0, 14.0]) },
    ]
}

fn broken(change: impl FnOnce(&mut Vec<Node>), want: &str) {
    let mut nodes = clean();
    change(&mut nodes);
    let found = violations(&nodes, WINDOW, IDS);
    assert!(found.iter().any(|v| v.starts_with(want)), "expected a {want:?} violation, got {found:?}");
}

fn at<'a>(nodes: &'a mut [Node], path: &str) -> &'a mut Node {
    nodes.iter_mut().find(|n| n.path == path).unwrap_or_else(|| panic!("no {path}"))
}

#[test]
fn a_clean_tree_passes() {
    assert_eq!(violations(&clean(), WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn text_inked_past_its_box_onto_a_sibling_overlaps() {
    // The title's text lays out 270 wide in its 200 box, so it draws under the time.
    broken(|n| at(n, "app-root/session:a/title").text_size = Some([270.0, 16.0]), "overlap: under app-root/session:a, title");
}

#[test]
fn a_cut_text_inks_only_its_box() {
    let mut nodes = clean();
    let title = at(&mut nodes, "app-root/session:a/title");
    title.text_size = Some([270.0, 16.0]);
    title.truncate = true;
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_text_narrower_than_a_glyph_has_collapsed() {
    broken(|n| at(n, "app-root/session:a/title").rect[2] = 1.0, "collapse: title");
}

#[test]
fn a_truncating_text_squeezed_to_nothing_has_collapsed() {
    broken(
        |n| {
            let title = at(n, "app-root/session:a/title");
            (title.truncate, title.rect[2]) = (true, 0.0);
        },
        "collapse: title",
    );
}

#[test]
fn a_cut_text_with_no_room_past_its_ellipsis_has_collapsed() {
    broken(
        |n| {
            let title = at(n, "app-root/session:a/title");
            (title.truncate, title.text_cut, title.rect[2]) = (true, true, 3.0);
        },
        "collapse: title",
    );
    let mut nodes = clean();
    let title = at(&mut nodes, "app-root/session:a/title");
    (title.truncate, title.text_cut) = (true, true);
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new(), "a cut title with room to say something is fine");
}

#[test]
fn an_icon_or_a_painted_dot_on_a_text_overlaps() {
    broken(
        |n| n.push(Node { role: "icon", ..node("app-root/session:a/note", [100.0, 8.0, 12.0, 12.0]) }),
        "overlap: under app-root/session:a, title",
    );
    broken(
        |n| n.push(Node { paints: true, ..node("app-root/session:a/status", [20.0, 10.0, 8.0, 8.0]) }),
        "overlap: under app-root/session:a, title",
    );
}

#[test]
fn a_row_scrolls_under_a_stuck_header_only_where_the_headers_fill_hides_it() {
    let list = |stuck: bool, paints: bool| {
        let mut nodes = clean();
        nodes.push(node("app-root/list/section", [0.0, 100.0, 300.0, 200.0]));
        nodes.push(Node { stuck, paints, ..node("app-root/list/section/head", [0.0, 100.0, 300.0, 24.0]) });
        nodes.push(text("app-root/list/section/head/name", [8.0, 104.0, 90.0, 16.0], "OpenCode Zen"));
        nodes.push(text("app-root/list/section/row/label", [8.0, 110.0, 90.0, 16.0], "Big Pickle"));
        violations(&nodes, WINDOW, IDS)
    };
    assert_eq!(list(true, true), Vec::<String>::new());
    for (stuck, paints) in [(false, true), (true, false)] {
        let found = list(stuck, paints);
        assert!(found.iter().any(|v| v.starts_with("overlap: under app-root/list/section, name")), "{found:?}");
    }
}

#[test]
fn a_descendant_past_its_rows_edge_overflows() {
    broken(|n| at(n, "app-root/session:a/updated").rect[0] = 290.0, "overflow: updated");
}

#[test]
fn a_descendant_pushed_into_its_rows_padding_overflows() {
    broken(|n| at(n, "app-root/session:a").inset = [8.0, 8.0, 12.0, 8.0], "overflow: updated");
}

#[test]
fn a_clip_inside_the_row_cuts_what_counts() {
    let mut nodes = clean();
    at(&mut nodes, "app-root/session:a/updated").rect[0] = 290.0;
    nodes.insert(2, Node { clips: true, ..node("app-root/session:a/strip", [200.0, 0.0, 100.0, 40.0]) });
    at(&mut nodes, "app-root/session:a/updated").path = "app-root/session:a/strip/updated".into();
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_remove_button_past_its_chip_is_clipped() {
    broken(|n| at(n, "app-root/chip:bug/remove").rect[0] = 60.0, "chip ×: chip:bug");
}

#[test]
fn a_remove_button_cut_by_a_clip_is_clipped() {
    broken(|n| at(n, "app-root/chip:bug/remove").visible[2] = 6.0, "chip ×: chip:bug");
}

#[test]
fn a_control_cut_across_its_width_by_a_pane_edge_fails() {
    broken(|n| at(n, "app-root/chip:bug/remove").visible = [50.0, 52.0, 4.0, 14.0], "cut control: remove");
}

#[test]
fn a_chip_without_its_remove_button_fails() {
    broken(|n| n.retain(|x| x.key.as_deref() != Some("remove")), "chip ×: chip:bug has no remove");
}

#[test]
fn anything_drawn_past_the_window_fails_but_what_a_clip_hides_does_not() {
    broken(|n| at(n, "app-root/chip:bug").rect[1] = 290.0, "window: chip:bug");
    let mut nodes = clean();
    nodes.insert(1, Node { clips: true, ..node("app-root/list", [0.0, 0.0, 400.0, 300.0]) });
    nodes.push(text("app-root/list/far", [8.0, 600.0, 80.0, 16.0], "scrolled away"));
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn surfaces_stacked_under_the_overlay_root_may_overlap() {
    let mut nodes = clean();
    nodes.push(node("app-root/menu", [0.0, 0.0, 200.0, 100.0]));
    nodes.push(text("app-root/menu/item", [8.0, 8.0, 80.0, 16.0], "Rename"));
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_tag_chip_cut_by_a_strip_that_clips_it_fails() {
    broken(
        |n| n.push(Node { visible: [100.0, 20.0, 6.0, 16.0], ..node("app-root/session:a/tag:q3", [100.0, 20.0, 24.0, 16.0]) }),
        "cut control: tag:q3",
    );
}

#[test]
fn a_scroll_viewport_without_its_bar_fails_and_one_beside_its_bar_passes() {
    let list = |n: &mut Vec<Node>| n.push(Node { scrolls_y: true, ..node("app-root/list-scroll-area/list", [0.0, 100.0, 300.0, 100.0]) });
    broken(list, "scroll bar: list");
    let mut nodes = clean();
    nodes.push(node("app-root/list-scroll-area", [0.0, 100.0, 300.0, 100.0]));
    list(&mut nodes);
    nodes.push(node("app-root/list-scroll-area/scroll-bar", [292.0, 100.0, 8.0, 100.0]));
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_growing_fields_scroll_without_its_bar_fails_and_one_beside_its_bar_passes() {
    let grown = |n: &mut Vec<Node>| {
        n.push(Node { scrolls_y: true, ..node("app-root/scroll-scroll-area/scroll", [0.0, 100.0, 292.0, 100.0]) });
        n.push(Node { field: true, role: "textbox", ..node("app-root/scroll-scroll-area/scroll/composer", [0.0, 100.0, 292.0, 180.0]) });
    };
    broken(grown, "scroll bar: scroll");
    let mut nodes = clean();
    nodes.push(node("app-root/scroll-scroll-area", [0.0, 100.0, 300.0, 100.0]));
    grown(&mut nodes);
    nodes.push(node("app-root/scroll-scroll-area/scroll-bar", [292.0, 100.0, 8.0, 100.0]));
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_control_under_a_scroll_bar_fails_and_one_left_of_its_gutter_passes() {
    let list = |button_x: f32| {
        move |n: &mut Vec<Node>| {
            n.push(node("app-root/list-scroll-area", [0.0, 100.0, 300.0, 100.0]));
            n.push(Node { scrolls_y: true, ..node("app-root/list-scroll-area/list", [0.0, 100.0, 292.0, 100.0]) });
            n.push(Node { focusable: true, ..node("app-root/list-scroll-area/list/wide", [button_x, 110.0, 40.0, 20.0]) });
            n.push(node("app-root/list-scroll-area/scroll-bar", [292.0, 100.0, 8.0, 100.0]));
        }
    };
    broken(list(256.0), "bar clear: wide");
    let mut nodes = clean();
    list(248.0)(&mut nodes);
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_text_naming_a_window_key_fails() {
    let ids = ["main#1".to_owned()];
    let mut nodes = clean();
    at(&mut nodes, "app-root/session:a/title").text = Some("Window main#1".into());
    let found = violations(&nodes, WINDOW, &ids);
    assert!(found.iter().any(|v| v.starts_with("internal ids: title")), "{found:?}");
}

#[test]
fn a_short_name_cut_to_its_first_letter_has_collapsed() {
    broken(
        |n| {
            n.push(text("app-root/session:a/project", [100.0, 24.0, 20.0, 14.0], "core"));
            let project = at(n, "app-root/session:a/project");
            (project.truncate, project.text_cut) = (true, true);
        },
        "collapse: project",
    );
}

#[test]
fn an_option_row_with_a_tooltip_fails_and_one_with_a_description_passes() {
    let row = |help: Option<&str>| {
        let help = help.map(str::to_owned);
        move |n: &mut Vec<Node>| n.push(Node { role: "option", help, ..node("app-root/card-option-0", [0.0, 120.0, 300.0, 24.0]) })
    };
    broken(row(Some("Choose (Enter)")), "tip: card-option-0");
    let mut nodes = clean();
    row(None)(&mut nodes);
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_tooltip_repeating_its_shown_text_fails_unless_the_text_is_cut() {
    let title = |n: &mut Vec<Node>| at(n, "app-root/session:a/title").help = Some("Fix the flaky login test".into());
    broken(title, "tip: title");
    broken(|n| at(n, "app-root/session:a").help = Some("Fix the flaky  login test 1h".into()), "tip: session:a");
    let mut nodes = clean();
    title(&mut nodes);
    let cut = at(&mut nodes, "app-root/session:a/title");
    (cut.truncate, cut.text_cut) = (true, true);
    assert_eq!(violations(&nodes, WINDOW, IDS), Vec::<String>::new());
}

/// A reply paragraph whose first link wraps from the end of its first line onto its second, where a second link follows
/// it: Rune reports the wrapped one as both lines' union, the paragraph's full width.
fn wrapped_link() -> Vec<Node> {
    let lined = |n: Node| Node { line_height: Some(21.0), ..n };
    let link = |path: &str, rect: [f32; 4], s: &str| Node { focusable: true, text_size: None, ..lined(text(path, rect, s)) };
    let mut nodes = clean();
    nodes.extend([
        node("app-root/reply", [0.0, 100.0, 320.0, 60.0]),
        lined(text("app-root/reply/para", [8.0, 100.0, 300.0, 42.0], "Hold it, as the spec asks; bare.png shows it.")),
        link("app-root/reply/para#link-0", [8.0, 100.0, 300.0, 42.0], "the spec"),
        link("app-root/reply/para#link-1", [120.0, 121.0, 80.0, 21.0], "bare.png"),
    ]);
    nodes
}

/// Whether `nodes` break the overlap invariant with `a` crossing `b`.
fn crossing(nodes: &[Node], a: &str, b: &str) -> bool {
    violations(nodes, WINDOW, IDS).iter().any(|v| v.starts_with("overlap:") && v.contains(a) && v.contains(b))
}

#[test]
fn a_wrapped_link_beside_another_run_of_its_text_passes() {
    assert_eq!(violations(&wrapped_link(), WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_wrapped_link_still_overlaps_what_is_not_a_run_of_its_text() {
    let mut nodes = wrapped_link();
    nodes.push(Node { role: "icon", ..node("app-root/reply/badge", [250.0, 124.0, 12.0, 12.0]) });
    assert!(crossing(&nodes, "para#link-0", "badge"), "an icon on the wrapped link's line");
    let mut nodes = wrapped_link();
    nodes.push(Node { focusable: true, line_height: Some(21.0), ..text("app-root/reply/note#link-0", [40.0, 121.0, 60.0, 21.0], "x") });
    assert!(crossing(&nodes, "para#link-0", "note#link-0"), "another text's run on it");
}

#[test]
fn runs_of_one_text_that_cross_without_wrapping_overlap() {
    let mut nodes = wrapped_link();
    at(&mut nodes, "app-root/reply/para#link-0").rect = [8.0, 100.0, 150.0, 21.0];
    at(&mut nodes, "app-root/reply/para#link-1").rect = [100.0, 100.0, 80.0, 21.0];
    assert!(crossing(&nodes, "para#link-0", "para#link-1"));
}
