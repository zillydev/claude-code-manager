//! The output of the attempt a run's page shows, followed while it runs: one read is out at a time, each asking for what
//! comes after the last, and the end of a run ends them.

use ccm_domain::ansi;
use ccm_domain::backend::automations::{AutomationsCommand, LogAt, LogChunk};
use rune::Tx;

use super::Page;
use crate::state::State;

/// The most bytes of a line one row holds: a row is shaped whole, however little of it shows.
const ROW: usize = 2048;

/// A row of the output: a line the script wrote, or the next piece of one too long for a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    /// When, by the wall clock; none for a line the runner added.
    pub time: Option<String>,
    pub stderr: bool,
    /// It goes on the row before it.
    pub continued: bool,
    pub text: String,
}

impl LogLine {
    /// The rows it takes, none over `ROW`.
    fn rows(mut self) -> Vec<LogLine> {
        if self.text.len() <= ROW {
            return vec![self];
        }
        let whole = std::mem::take(&mut self.text);
        let mut rows = Vec::with_capacity(whole.len() / ROW + 1);
        let mut rest = whole.as_str();
        while !rest.is_empty() {
            let (piece, next) = rest.split_at(rest.floor_char_boundary(ROW));
            rows.push(LogLine { text: piece.to_owned(), continued: !rows.is_empty(), ..self.clone() });
            rest = next;
        }
        rows
    }
}

#[derive(Clone, Debug)]
pub struct RunLog {
    view: u64,
    at: LogAt,
    pub rows: Vec<LogLine>,
    /// How many lines the rows are of.
    pub lines: usize,
    /// More can still come.
    pub live: bool,
    /// Whether the first answer is in.
    pub read: bool,
    pub error: Option<String>,
    /// The reader is at its end, so new lines stay in view.
    pub following: bool,
}

impl RunLog {
    fn take(&mut self, text: &str, offset_min: i32) {
        for line in text.lines() {
            self.rows.extend(parse(line, offset_min).rows());
            self.lines += 1;
        }
    }

    /// The scroll viewport, one of its own per attempt so each opens at its end.
    pub fn key(&self) -> String {
        format!("run-log-{}", self.view)
    }

    /// Everything read, as Copy log gives it.
    pub fn text(&self) -> String {
        let mut all = String::new();
        for (at, row) in self.rows.iter().enumerate() {
            if !row.continued {
                if at > 0 {
                    all.push('\n');
                }
                if let Some(time) = &row.time {
                    all.push_str(time);
                    all.push_str("  ");
                }
            }
            all.push_str(&row.text);
        }
        all
    }
}

/// Seconds into the UTC day of a stamp the runner writes: `2026-12-28T09:00:01.123Z`.
fn day_secs(stamp: &str) -> Option<i64> {
    let time = stamp.strip_suffix('Z')?.split_once('T')?.1;
    let mut parts = time.split(['.', ':']).map(|n| n.parse::<i64>().ok());
    Some(parts.next()?? * 3600 + parts.next()?? * 60 + parts.next()??)
}

/// Reads one stamped line; `offset_min` is the wall clock's from UTC.
pub(super) fn parse(line: &str, offset_min: i32) -> LogLine {
    let mut parts = line.splitn(3, ' ');
    let stamped = (|| {
        let secs = day_secs(parts.next()?)?;
        let stderr = match parts.next()? {
            "stdout" => false,
            "stderr" => true,
            _ => return None,
        };
        let local = (secs + i64::from(offset_min) * 60).rem_euclid(86_400);
        let time = format!("{:02}:{:02}:{:02}", local / 3600, local / 60 % 60, local % 60);
        Some(LogLine { time: Some(time), stderr, continued: false, text: ansi::strip(parts.next().unwrap_or_default()) })
    })();
    stamped.unwrap_or_else(|| LogLine { time: None, stderr: false, continued: false, text: line.to_owned() })
}

impl State {
    pub fn run_log(&self) -> Option<&RunLog> {
        self.automations.log.as_ref()
    }

    /// Follows the attempt the page shows, in place of any other.
    pub(super) fn follow_output(&mut self) {
        let wanted = self.shown_run().and_then(|(run, attempt)| Some((run.id.clone(), attempt?)));
        let Some((Page::Run { automation, .. }, (run, attempt))) = self.automations.page.clone().zip(wanted) else { return self.end_log() };
        let shown = |log: &RunLog| log.at.run == run && log.at.attempt == attempt;
        if self.automations.log.as_ref().is_some_and(shown) {
            return;
        }
        self.end_log();
        let at = LogAt { automation, run, attempt, from: 0 };
        let view = self.shared.claim_view(&self.key);
        self.automations.log =
            Some(RunLog { view, at: at.clone(), rows: Vec::new(), lines: 0, live: true, read: false, error: None, following: true });
        self.ask_automations(AutomationsCommand::Log { view, follow: Some(at) });
    }

    /// Nothing shows the output any more: the read waiting for more of it ends.
    pub(in crate::state) fn end_log(&mut self) {
        if let Some(log) = self.automations.log.take() {
            self.ask_automations(AutomationsCommand::Log { view: log.view, follow: None });
            self.shared.release_view(log.view);
        }
    }

    pub(in crate::state) fn log_read(&mut self, chunk: LogChunk) {
        // Chunks of a log since left, or read twice across a reconnect, say nothing new.
        let Some(log) = self.automations.log.as_mut().filter(|log| log.view == chunk.view && log.at == chunk.at) else { return };
        let offset = self.shared.backend().utc_offset_min(self.shared.now_ms());
        log.take(&chunk.text, offset);
        log.at.from = chunk.next;
        (log.live, log.read, log.error) = (chunk.live, true, chunk.error);
        if log.live {
            let (view, follow) = (log.view, Some(log.at.clone()));
            self.ask_automations(AutomationsCommand::Log { view, follow });
        }
    }

    /// The viewport's word on whether it shows the log's end; true when the footer reads differently for it.
    pub fn log_at_end(&mut self, at_end: bool) -> bool {
        let Some(log) = &mut self.automations.log else { return false };
        std::mem::replace(&mut log.following, at_end) != at_end
    }

    pub fn jump_log_end(&mut self, tx: &mut Tx) {
        if let Some(log) = &self.automations.log {
            tx.scroll_to_bottom_instant(log.key());
        }
    }

    pub fn copy_log(&mut self, tx: &mut Tx) {
        if let Some(log) = &self.automations.log {
            tx.copy(log.text());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamped_line_reads_by_the_wall_clock_without_its_escapes() {
        let read = |line, offset| parse(line, offset);
        let line =
            |time: &str, stderr, text: &str| LogLine { time: Some(time.to_owned()), stderr, continued: false, text: text.to_owned() };
        assert_eq!(read("2026-12-28T09:00:01.123Z stdout git fetch  --tags", 0), line("09:00:01", false, "git fetch  --tags"));
        assert_eq!(read("2026-12-28T23:59:59.000Z stderr \u{1b}[31mbad\u{1b}[0m", 330), line("05:29:59", true, "bad"));
        assert_eq!(read("2026-12-28T00:00:00.000Z stdout ", -60), line("23:00:00", false, ""));
        for plain in ["[log truncated at 10 MiB]", "", "2026 stdout x", "2026-12-28T09:00:01.123Z other x"] {
            assert_eq!(read(plain, 0), LogLine { time: None, stderr: false, continued: false, text: plain.to_owned() }, "{plain:?}");
        }
    }

    fn log() -> RunLog {
        let at = LogAt { automation: "a".into(), run: "r".into(), attempt: 1, from: 0 };
        RunLog { view: 1, at, rows: Vec::new(), lines: 0, live: true, read: true, error: None, following: true }
    }

    #[test]
    fn a_line_too_long_for_a_row_is_cut_at_characters_and_copied_whole() {
        // Characters of one to four bytes, so cuts fall inside some of them.
        let line = "aé漢🦀".repeat(2 * 1024 * 1024 / 10 + 1);
        assert!(line.len() > 2 * 1024 * 1024);
        let mut log = log();
        log.take("2026-12-28T09:00:00.000Z stdout before\n", 0);
        log.take(&format!("2026-12-28T09:00:01.000Z stderr {line}\n[log truncated at 10 MiB]\n"), 0);
        log.take("2026-12-28T09:00:02.000Z stdout after", 0);
        let long = &log.rows[1..log.rows.len() - 2];
        assert!(long.iter().all(|r| r.text.len() <= ROW) && long.len() <= line.len() / (ROW - 3) + 1);
        assert!(long.iter().all(|r| r.stderr && r.time.as_deref() == Some("09:00:01")), "each row keeps its line's ink");
        assert_eq!(long.iter().position(|r| r.continued), Some(1));
        assert!(long[1..].iter().all(|r| r.continued) && log.rows[log.rows.len() - 2..].iter().all(|r| !r.continued));
        assert_eq!(log.lines, 4);
        assert!(log.text() == format!("09:00:00  before\n09:00:01  {line}\n[log truncated at 10 MiB]\n09:00:02  after"), "not the output");
    }

    #[test]
    fn a_line_that_fills_a_row_is_one_and_an_empty_one_still_is() {
        let rows = |text: String| parse(&format!("2026-12-28T09:00:01.000Z stdout {text}"), 0).rows();
        assert_eq!([0, 1, ROW, ROW + 1, 2 * ROW].map(|n| rows("x".repeat(n)).len()), [1, 1, 1, 2, 2]);
        let mut log = log();
        log.take("\n\n", 0);
        assert_eq!((log.lines, log.text().as_str()), (2, "\n"));
    }
}
