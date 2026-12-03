//! Lineage as list rows show it: how many listed sessions were forked or copied from each.

use std::collections::BTreeMap;

use ccm_domain::lineage::parent_of;
use ccm_domain::{SessionId, SessionRow};

/// Each listed parent's count of listed children (forks and copies).
pub fn child_counts(rows: &[SessionRow]) -> BTreeMap<SessionId, usize> {
    let mut counts = BTreeMap::new();
    for parent in rows.iter().filter_map(parent_of) {
        *counts.entry(parent.clone()).or_default() += 1;
    }
    counts
}
