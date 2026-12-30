//! The invariants on transcript rows: on a real transcript's tree, a body past a turn row's edge overflows it through
//! the column that clips each body, a shallow Markdown list may not run past its row (Markdown nested past `DEEP_NESTING` blocks may),
//! and an inline link lies inside its text; a text run past its row into a clip that does not scroll (a wide table's
//! cell) is cut, and one a sideways scroll holds is not, so long as that scroll draws its bar at rest; a floating jump
//! button may cross the rows it floats over (and nothing else may), so the transcript cases' green means their layouts
//! hold. A diff box with no height, a diff view short of its box or over its rule, and a card reaching past its row
//! break the cards' invariants, as does a clamp's fade reaching below the body it fades.

use ccm_ui::WindowShell;
use rune::Runtime;

use super::invariants::{DEEP_NESTING, Node, violations};
use crate::support::{Seed, TestApp, messages, prompt, reply};
use crate::transcript::opened;

const WINDOW: (f32, f32) = (400.0, 300.0);
const IDS: &[String] = &[];

fn node(path: &str, rect: [f32; 4]) -> Node {
    let key = path.rsplit('/').next().map(str::to_owned);
    Node { key, path: path.to_owned(), rect, visible: rect, live: true, ..Node::default() }
}

fn text(path: &str, rect: [f32; 4], s: &str) -> Node {
    Node { text: Some(s.to_owned()), text_size: Some([rect[2], rect[3]]), ..node(path, rect) }
}

/// A transcript holding one turn row with its text, and the jump buttons floating at its bottom right.
fn transcript() -> Vec<Node> {
    vec![
        node("app-root", [0.0, 0.0, 400.0, 300.0]),
        node("app-root/transcript", [0.0, 0.0, 400.0, 300.0]),
        node("app-root/transcript/turn:a1", [20.0, 200.0, 360.0, 60.0]),
        text("app-root/transcript/turn:a1/text", [36.0, 210.0, 330.0, 40.0], "A reply long enough to run under the buttons."),
        node("app-root/transcript/transcript-jump", [340.0, 220.0, 28.0, 64.0]),
        Node { focusable: true, ..node("app-root/transcript/transcript-jump/jump-latest", [340.0, 250.0, 28.0, 28.0]) },
    ]
}

#[test]
fn a_jump_button_floats_over_the_rows_it_crosses() {
    assert_eq!(violations(&transcript(), WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn anything_else_crossing_a_turns_text_overlaps() {
    let mut nodes = transcript();
    nodes.push(Node { focusable: true, ..node("app-root/transcript/stray", [340.0, 220.0, 28.0, 28.0]) });
    let found = violations(&nodes, WINDOW, IDS);
    assert!(found.iter().any(|v| v.starts_with("overlap: under app-root/transcript, text")), "{found:?}");
}

/// Two turn rows, each text in the body that clips it sideways, the first text `h` tall in a 40-point row.
fn stacked(h: f32) -> Vec<Node> {
    let mut nodes = vec![node("app-root", [0.0, 0.0, 400.0, 300.0]), node("app-root/transcript", [0.0, 0.0, 400.0, 300.0])];
    for (id, y, h) in [("a1", 100.0, h), ("a2", 140.0, 30.0)] {
        let (row, body) = (format!("app-root/transcript/turn:{id}"), format!("app-root/transcript/turn:{id}/body:turn:{id}"));
        nodes.push(node(&row, [20.0, y, 360.0, 40.0]));
        nodes.push(Node { clips: true, ..node(&body, [17.0, y, 366.0, 40.0]) });
        nodes.push(text(&format!("{body}/{id}-text"), [20.0, y, 330.0, h], "A reply."));
    }
    nodes
}

#[test]
fn a_rows_text_spilling_below_its_body_overlaps_the_next_rows() {
    assert_eq!(violations(&stacked(40.0), WINDOW, IDS), Vec::<String>::new());
    let found = violations(&stacked(60.0), WINDOW, IDS);
    assert!(found.iter().any(|v| v.starts_with("overlap: under app-root/transcript, a1-text")), "{found:?}");
}

/// The turn row holding a table cell that clips, its text laid out past the row's right edge; the cell sits in a
/// sideways scroll when `scrolls`, whose scroll area draws its bar when `bar` (a bar faded out at rest is not live).
fn wide_cell(scrolls: bool, bar: bool) -> Vec<Node> {
    let mut nodes = transcript();
    let area = "app-root/transcript/turn:a1/table-scroll-area";
    let table = format!("{area}/table");
    nodes.push(node(area, [36.0, 250.0, 330.0, 18.0]));
    nodes.push(Node { clips: scrolls, scrolls_x: scrolls, ..node(&table, [36.0, 250.0, 330.0, 10.0]) });
    nodes.push(Node { clips: true, ..node(&format!("{table}/cell"), [300.0, 250.0, 60.0, 10.0]) });
    nodes.push(text(&format!("{table}/cell/says"), [306.0, 250.0, 200.0, 10.0], "A cell wider than the row"));
    nodes.push(Node { live: bar, ..node(&format!("{area}/scroll-bar"), [36.0, 260.0, 330.0, 8.0]) });
    nodes
}

#[test]
fn a_cells_text_past_its_row_is_cut_unless_a_sideways_scroll_holds_it() {
    let found = violations(&wide_cell(false, true), WINDOW, IDS);
    assert!(found.iter().any(|v| v.starts_with("cut text: says") && v.contains("inside turn:a1")), "{found:?}");
    assert_eq!(violations(&wide_cell(true, true), WINDOW, IDS), Vec::<String>::new());
}

#[test]
fn a_sideways_scroll_holding_more_than_it_shows_draws_its_bar_at_rest() {
    let found = violations(&wide_cell(true, false), WINDOW, IDS);
    assert_eq!(found, ["sideways bar: table scrolls sideways with no bar drawn at rest"]);
}

/// `shapes/links`: a prompt and a reply holding a path in inline code, a web link and a `~` link.
const LINKS: &str = "shapes/links";

/// The prompt's row key and the reply's.
fn rows() -> (String, String) {
    (format!("turn:{}", prompt(LINKS, 0)), format!("turn:{}", reply(LINKS, 0)))
}

/// `shapes/links` opened in the window with the pointer gone from the row it pressed (as the matrix's pictures are
/// taken), and its laid-out tree.
fn real() -> (TestApp, Vec<Node>) {
    let mut app = opened(Seed::new(), LINKS);
    app.rt.pointer_leave();
    crate::support::settle(&mut app.rt);
    let nodes = app.rt.elements().into_iter().map(Node::from_info).collect();
    (app, nodes)
}

fn real_violations(rt: &Runtime<WindowShell>, nodes: &[Node]) -> Vec<String> {
    let ids: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    violations(nodes, ccm_ui::tokens::WINDOW, &ids)
}

/// The path of the live node keyed `key` whose path holds `under`.
fn path_of(nodes: &[Node], under: &str, key: &str) -> String {
    let found = nodes.iter().find(|n| n.live && n.path.contains(under) && n.key.as_deref() == Some(key));
    found.map(|n| n.path.clone()).unwrap_or_else(|| panic!("no {key:?} under {under:?}"))
}

#[test]
fn a_real_transcript_keeps_its_layout_with_a_link_inside_its_text() {
    let (app, nodes) = real();
    assert!(nodes.iter().any(|n| n.path.contains("#link-")), "the reply's link is reported");
    assert_eq!(real_violations(&app.rt, &nodes), Vec::<String>::new());
}

#[test]
fn a_prompt_past_its_rows_edge_overflows_through_the_clipping_body() {
    let (app, mut nodes) = real();
    let (u1, _) = rows();
    let body = path_of(&nodes, &u1, &format!("body:{u1}"));
    assert!(nodes.iter().any(|n| n.path == body && n.clips), "the body column clips sideways");
    let said = messages(LINKS).into_iter().find(|m| m.user).map(|m| m.text).unwrap_or_default();
    let Some(text) = nodes.iter_mut().find(|n| n.path.contains(&u1) && n.text.as_deref() == Some(said.as_str())) else {
        panic!("no prompt text")
    };
    text.rect[2] = WIDE;
    let found = real_violations(&app.rt, &nodes);
    assert!(found.iter().any(|v| v.starts_with("overflow:") && v.contains(&format!("past {u1}"))), "{found:?}");
}

/// Pushes a list item nested `depth` deep under the reply's body, laid out past its row's right edge (its parents are
/// not in the tree, so only the overflow check reads it).
fn nested_item(nodes: &mut Vec<Node>, depth: usize) {
    let (_, a1) = rows();
    let body = path_of(nodes, &a1, &format!("body:{a1}"));
    let Some(row) = nodes.iter().find(|n| n.key.as_deref() == Some(a1.as_str())) else { panic!("no reply row") };
    let past = [row.rect[0] + row.rect[2] - 1.0, row.rect[1], WIDE, row.rect[3]];
    let mut path = format!("{body}/list");
    for _ in 0..depth {
        path.push_str("/i0/b1");
    }
    nodes.push(Node {
        key: Some("item".to_owned()),
        path: format!("{path}/item"),
        rect: past,
        visible: past,
        live: true,
        ..Node::default()
    });
}

#[test]
fn a_shallow_list_past_its_rows_edge_overflows_and_one_nested_past_the_column_may() {
    let (app, mut nodes) = real();
    nested_item(&mut nodes, DEEP_NESTING + 1);
    let found = real_violations(&app.rt, &nodes);
    assert!(!found.iter().any(|v| v.starts_with("overflow:")), "{found:?}");
    let (app, mut nodes) = real();
    nested_item(&mut nodes, 2);
    let found = real_violations(&app.rt, &nodes);
    assert!(found.iter().any(|v| v.starts_with("overflow: item") && v.contains(&format!("past {}", rows().1))), "{found:?}");
}

/// Wider than any row.
const WIDE: f32 = 5000.0;

/// A transcript row holding a diff box `h` tall whose diff view, past its rule, is `view_h` tall, and a card reaching
/// `card_bottom`.
fn diff_row(h: f32, view_h: f32, card_bottom: f32) -> Vec<Node> {
    diff_rows(h, view_h, h, card_bottom)
}

/// `diff_row` with the view's rows `rows_h` tall.
fn diff_rows(h: f32, view_h: f32, rows_h: f32, card_bottom: f32) -> Vec<Node> {
    let row = "app-root/transcript/turn:d1";
    let card = format!("{row}/body:turn:d1/card");
    let frame = format!("{card}/parts/diff:turn:d1:0-box");
    vec![
        node(row, [20.0, 50.0, 360.0, 200.0]),
        node(&format!("{row}/body:turn:d1"), [20.0, 50.0, 360.0, 200.0]),
        node(&card, [20.0, 50.0, 360.0, card_bottom - 50.0]),
        node(&format!("{card}/parts"), [36.0, 140.0, 330.0, 100.0]),
        node(&frame, [36.0, 140.0, 330.0, h]),
        node(&format!("{frame}/diff:turn:d1:0"), [38.0, 140.0, 328.0, view_h]),
        node(&format!("{frame}/diff:turn:d1:0/scroll/rows"), [38.0, 140.0, 328.0, rows_h]),
    ]
}

#[test]
fn a_diff_box_with_no_height_or_a_view_short_of_it_and_a_card_past_its_row_break_the_cards_invariants() {
    let clean = violations(&diff_row(100.0, 100.0, 250.0), WINDOW, IDS);
    assert!(!clean.iter().any(|v| v.starts_with("diff box") || v.starts_with("card in row")), "{clean:?}");
    let flat = violations(&diff_row(0.0, 0.0, 250.0), WINDOW, IDS);
    assert!(flat.iter().any(|v| v.starts_with("diff box: diff:turn:d1:0 is")), "{flat:?}");
    let short = violations(&diff_row(100.0, 0.0, 250.0), WINDOW, IDS);
    assert!(short.iter().any(|v| v.contains("view is")), "{short:?}");
    let past = violations(&diff_row(100.0, 100.0, 290.0), WINDOW, IDS);
    assert!(past.iter().any(|v| v.starts_with("card in row")), "{past:?}");
    let cut = violations(&diff_rows(100.0, 100.0, 118.0, 250.0), WINDOW, IDS);
    assert!(cut.iter().any(|v| v.contains("rows are 118 tall")), "{cut:?}");
    let mut over = diff_row(100.0, 100.0, 250.0);
    over[5].rect[0] = 36.0;
    let over = violations(&over, WINDOW, IDS);
    assert!(over.iter().any(|v| v.contains("paints over the box's left rule")), "{over:?}");
}

#[test]
fn a_clamps_fade_reaching_below_its_body_or_over_its_rule_breaks_the_cards_invariants() {
    let clamp = "app-root/transcript/turn:d1/body:turn:d1/card/parts/input";
    let faded = |fade_x: f32, fade_bottom: f32| {
        vec![
            node(clamp, [36.0, 140.0, 330.0, 104.0]),
            node(&format!("{clamp}/input-box"), [36.0, 140.0, 330.0, 100.0]),
            node(&format!("{clamp}/fade"), [fade_x, fade_bottom - 30.0, 366.0 - fade_x, 30.0]),
        ]
    };
    let clean = violations(&faded(38.0, 240.0), WINDOW, IDS);
    assert!(!clean.iter().any(|v| v.starts_with("fade")), "{clean:?}");
    let past = violations(&faded(38.0, 244.0), WINDOW, IDS);
    assert!(past.iter().any(|v| v.contains("ends at 244 past its body's 240")), "{past:?}");
    let over = violations(&faded(36.0, 240.0), WINDOW, IDS);
    assert!(over.iter().any(|v| v.contains("paints over its box's left rule")), "{over:?}");
}
