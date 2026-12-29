//! The panel's rows by vendor, and where such a list opens: near the lit row, with one whole under the header at the top.

use super::ModelRow;

/// The rows one vendor's header stands over; no vendor, the model in use that no list names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub vendor: Option<String>,
    /// Their places among the panel's rows.
    pub rows: Vec<usize>,
}

/// `listed` (places in `rows`) by vendor.
pub fn groups(rows: &[ModelRow], listed: &[usize]) -> Vec<Group> {
    let vendor_of = |at: usize| rows.get(at).and_then(|r| r.vendor.clone());
    let runs = listed.chunk_by(|a, b| vendor_of(*a) == vendor_of(*b));
    runs.map(|run| Group { vendor: run.first().and_then(|at| vendor_of(*at)), rows: run.to_vec() }).collect()
}

/// The list's heights: a vendor's header and a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heights {
    pub vendor: f32,
    pub row: f32,
}

/// A row as the list lays it out: its top, and the scroll that puts it first, whole under its header.
struct Laid {
    row: usize,
    top: f32,
    first: f32,
}

impl Heights {
    pub fn header(&self, group: &Group) -> f32 {
        if group.vendor.is_some() { self.vendor } else { 0.0 }
    }

    /// Every row, and the height of the whole list.
    fn lay(&self, groups: &[Group]) -> (Vec<Laid>, f32) {
        let (mut rows, mut end) = (Vec::new(), 0.0);
        for group in groups {
            let header = self.header(group);
            rows.extend(group.rows.iter().enumerate().map(|(n, row)| {
                let first = end + n as f32 * self.row;
                Laid { row: *row, top: first + header, first }
            }));
            end += header + group.rows.len() as f32 * self.row;
        }
        (rows, end)
    }

    /// The room under the last row for a view `room` high to end, too, with its first row whole under its header.
    pub fn tail(&self, groups: &[Group], room: f32) -> f32 {
        let (rows, end) = self.lay(groups);
        let last = end - room;
        if last <= 0.0 {
            return 0.0;
        }
        rows.iter().map(|r| r.first - last).find(|over| *over >= 0.0).unwrap_or(0.0)
    }

    /// The row a view `room` high opens on, whole under its header, for `lit` to stand nearest its middle.
    pub fn opens_on(&self, groups: &[Group], room: f32, lit: usize) -> Option<usize> {
        let (rows, end) = self.lay(groups);
        let at = rows.iter().find(|r| r.row == lit)?;
        // The middle of what the header leaves of the view.
        let middle = at.top + self.row / 2.0 - (at.top - at.first + room) / 2.0;
        let off = |r: &Laid| (r.first - middle).abs();
        let last = (end + self.tail(groups, room) - room).max(0.0) + SLACK;
        let shows = |r: &&Laid| r.first <= last && r.first <= at.first && at.top + self.row <= r.first + room;
        Some(rows.iter().filter(shows).min_by(|a, b| off(a).total_cmp(&off(b))).map_or(lit, |r| r.row))
    }
}

/// Rounding in sums of row heights.
const SLACK: f32 = 0.01;

#[cfg(test)]
mod tests;
