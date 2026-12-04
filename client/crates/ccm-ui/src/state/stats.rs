//! Counters tests read as proxies for work per frame: the window's view runs and the transcript row bodies built.

use std::cell::Cell;

#[derive(Default)]
pub struct ViewStats {
    views: Cell<u64>,
    rows_built: Cell<u64>,
}

impl ViewStats {
    pub fn views(&self) -> u64 {
        self.views.get()
    }

    pub fn rows_built(&self) -> u64 {
        self.rows_built.get()
    }

    pub(crate) fn view_ran(&self) {
        self.views.set(self.views.get() + 1);
    }

    pub(crate) fn row_built(&self) {
        self.rows_built.set(self.rows_built.get() + 1);
    }
}
