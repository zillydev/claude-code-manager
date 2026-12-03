//! Time as the list shows and filters it: the time filter's windows and a row's "3h" since its last turn.

pub const MINUTE_MS: i64 = 60_000;
pub const HOUR_MS: i64 = 60 * MINUTE_MS;
pub const DAY_MS: i64 = 24 * HOUR_MS;
const WEEK_MS: i64 = 7 * DAY_MS;
const MONTH_MS: i64 = 30 * DAY_MS;
const YEAR_MS: i64 = 365 * DAY_MS;

/// The time filter: only sessions whose last turn falls within it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeWindow {
    Day,
    Week,
    Month,
}

impl TimeWindow {
    pub const ALL: [TimeWindow; 3] = [TimeWindow::Day, TimeWindow::Week, TimeWindow::Month];

    pub fn span_ms(self) -> i64 {
        match self {
            TimeWindow::Day => DAY_MS,
            TimeWindow::Week => WEEK_MS,
            TimeWindow::Month => MONTH_MS,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TimeWindow::Day => "Last 24 hours",
            TimeWindow::Week => "Last 7 days",
            TimeWindow::Month => "Last 30 days",
        }
    }

    /// Whether a last turn at `at_ms` falls within the window ending `now_ms`.
    pub fn admits(self, at_ms: i64, now_ms: i64) -> bool {
        at_ms >= now_ms - self.span_ms()
    }
}

/// How long before `now_ms` the moment `at_ms` was, in its largest whole unit: `now`, `5m`, `3h`, `2d`, `3w`, `4mo`,
/// `2y`. A moment past `now_ms` (another machine's clock) reads `now`.
pub fn ago(now_ms: i64, at_ms: i64) -> String {
    let gone = now_ms.saturating_sub(at_ms);
    let units = [(YEAR_MS, "y"), (MONTH_MS, "mo"), (WEEK_MS, "w"), (DAY_MS, "d"), (HOUR_MS, "h"), (MINUTE_MS, "m")];
    units.iter().find(|(span, _)| gone >= *span).map_or_else(|| "now".to_owned(), |(span, unit)| format!("{}{unit}", gone / span))
}
