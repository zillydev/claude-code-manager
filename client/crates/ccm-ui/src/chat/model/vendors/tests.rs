//! Where a list by vendor opens, whichever row is lit and however high the view.

use super::*;

const H: Heights = Heights { vendor: 24.0, row: 28.0 };

/// Groups of `sizes` rows, the first of no vendor when `unlisted`.
fn list(sizes: &[usize], unlisted: bool) -> Vec<Group> {
    let mut next = 0;
    let group = |(at, size): (usize, &usize)| {
        let rows = (next..next + size).collect();
        next += size;
        Group { vendor: (at > 0 || !unlisted).then(|| format!("v{at}")), rows }
    };
    sizes.iter().enumerate().map(group).collect()
}

/// Each row's top and its header's height, laid out here on their own.
fn tops(groups: &[Group]) -> Vec<(f32, f32)> {
    let mut y = 0.0;
    let mut out = Vec::new();
    for g in groups {
        let header = H.header(g);
        y += header;
        for _ in &g.rows {
            out.push((y, header));
            y += H.row;
        }
    }
    out
}

/// Where the view starts once `first` is put under its header, as far as the list and its tail let it scroll.
fn scrolled(groups: &[Group], room: f32, first: usize) -> f32 {
    let (top, header) = tops(groups)[first];
    let end = tops(groups).last().map_or(0.0, |(top, _)| top + H.row) + H.tail(groups, room);
    (top - header).min(end - room).max(0.0)
}

#[test]
fn it_opens_with_a_row_whole_under_its_header_and_the_lit_one_in_view() {
    for (sizes, unlisted) in [(vec![34, 9], false), (vec![1, 32, 9], true), (vec![9, 7, 5, 10, 10, 7], false), (vec![1, 1, 1, 2], false)] {
        let groups = list(&sizes, unlisted);
        let tops = tops(&groups);
        for room in (80..700).step_by(7).map(|r| r as f32) {
            for lit in 0..tops.len() {
                let first = H.opens_on(&groups, room, lit).unwrap();
                let at = scrolled(&groups, room, first);
                let ((top, header), (first_top, first_header)) = (tops[lit], tops[first]);
                let says = format!("{sizes:?}, {room} high, {lit} lit, opened on {first} at {at}");
                assert!((first_top - first_header - at).abs() < 0.1, "a row is cut by its header: {says}");
                assert!(top - header >= at - 0.1 && top + H.row <= at + room + 0.1, "the lit row is out of view: {says}");
            }
        }
    }
}

#[test]
fn the_lit_row_stands_in_the_middle_where_rows_allow() {
    let groups = list(&[34, 9], false);
    let nine = H.vendor + 9.0 * H.row;
    assert_eq!(H.opens_on(&groups, nine, 17), Some(13), "four above, four below");
    assert_eq!(H.opens_on(&groups, nine, 1), Some(0), "the list has a top");
    assert_eq!(H.opens_on(&groups, 100.0, 17), Some(16), "two rows and a bit: one above");
    assert_eq!(H.opens_on(&groups, nine, 99), None, "a row the search hides");
}

#[test]
fn a_list_that_fits_gets_no_tail() {
    let groups = list(&[2, 1], false);
    let all = 2.0 * H.vendor + 3.0 * H.row;
    assert_eq!((H.tail(&groups, all), H.tail(&groups, all + 100.0)), (0.0, 0.0));
    assert_eq!(H.tail(&list(&[34], false), H.vendor + 3.5 * H.row), 0.5 * H.row, "the end leaves no row half under the header");
    assert_eq!(H.tail(&[], 100.0), 0.0);
}
