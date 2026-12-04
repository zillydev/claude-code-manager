use super::{DockFloors, DockPart};

#[test]
fn the_floor_is_the_cards_chrome_and_its_rows_down_to_the_first_option() {
    let mut floor = DockFloors::default();
    assert_eq!(floor.px(), 0.0, "nothing until the card is laid out");
    // A 200-high card whose 120-high scroller shows rows from y 300, the first option ending 40 down.
    floor.laid(DockPart::Frame, [0.0, 250.0, 500.0, 200.0]);
    floor.laid(DockPart::Scroller, [0.0, 290.0, 500.0, 120.0]);
    floor.laid(DockPart::Rows, [0.0, 300.0, 500.0, 160.0]);
    floor.laid(DockPart::First, [0.0, 310.0, 500.0, 30.0]);
    assert_eq!(floor.px(), 80.0 + 40.0);
    // Scrolled 25 up, the rows and the first row move together.
    floor.laid(DockPart::Rows, [0.0, 275.0, 500.0, 160.0]);
    floor.laid(DockPart::First, [0.0, 285.0, 500.0, 30.0]);
    assert_eq!(floor.px(), 120.0, "the floor does not move with the scroll");
    floor.laid(DockPart::Rows, [0.0, 275.0, 500.0, 20.0]);
    assert_eq!(floor.px(), 100.0, "rows shorter than the first option's bottom count whole");
}
