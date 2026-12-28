//! An attempt's output as the desktop follows it. Each ask is answered by one chunk of whole lines, held until there is
//! one or the attempt is over, so a reader never has more on its way than it asked for.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use ccm_domain::Event;
use ccm_domain::backend::automations::{LogAt, LogChunk};
use claude_code_manager_core::automations::plan::Phase;
use uuid::Uuid;

use super::Automations;
use crate::real::client::Shared;
use crate::util::lock;

/// The least a chunk reads before it is cut at a line; one longer line is read whole.
const CHUNK: usize = 256 * 1024;

/// What there is from `from` on: whole lines, and everything once `live` is over. None while nothing new stands there.
fn read(mut file: impl Read + Seek, from: u64, live: bool) -> std::io::Result<Option<(String, u64, bool)>> {
    file.seek(SeekFrom::Start(from))?;
    let (mut bytes, mut ended) = (Vec::new(), false);
    let cut = loop {
        let got = file.by_ref().take(CHUNK as u64).read_to_end(&mut bytes)?;
        ended |= got < CHUNK;
        let line = bytes.iter().rposition(|b| *b == b'\n').map(|at| at + 1);
        match (line, ended) {
            (_, true) if !live => break bytes.len(),
            (Some(line), _) => break line,
            (None, true) => return Ok(None),
            (None, false) => {}
        }
    };
    bytes.truncate(cut);
    Ok(Some((String::from_utf8_lossy(&bytes).into_owned(), from + cut as u64, live || !ended)))
}

impl Automations {
    fn chunk(&self, view: u64, at: &LogAt) -> Option<LogChunk> {
        let answer = |text, next, live, error| Some(LogChunk { view, at: at.clone(), text, next, live, error });
        let failed = |error: String| answer(String::new(), at.from, false, Some(error));
        let (Ok(automation), Ok(run)) = (Uuid::parse_str(&at.automation), Uuid::parse_str(&at.run)) else {
            return failed("invalid run".to_owned());
        };
        // Asked before the read, so what an ending attempt wrote last is in it.
        let live = lock(&self.seen).stored.as_ref().is_some_and(|stored| {
            let active = stored.1.automations.get(&automation).and_then(|r| r.active.as_ref());
            active.is_some_and(|a| a.run_id == run && a.attempt == at.attempt && !matches!(a.phase, Phase::Settling | Phase::RetryWait))
        });
        match File::open(self.store.automations().log(automation, run, at.attempt)) {
            Ok(file) => match read(file, at.from, live) {
                Ok(read) => read.and_then(|(text, next, more)| answer(text, next, more, None)),
                Err(e) => failed(e.to_string()),
            },
            Err(_) if live => None,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => failed("No output was kept for this attempt.".to_owned()),
            Err(e) => failed(e.to_string()),
        }
    }
}

impl Shared {
    pub(super) fn follow_log(&self, view: u64, follow: Option<LogAt>) {
        match follow {
            Some(at) => drop(lock(&self.logs).insert(view, at)),
            None => drop(lock(&self.logs).remove(&view)),
        }
        self.serve_own_logs();
    }

    /// Answers every log ask there is something for, of every client.
    pub(in crate::real) fn serve_logs(&self) {
        self.serve_own_logs();
        for client in self.attached() {
            client.serve_own_logs();
        }
    }

    fn serve_own_logs(&self) {
        // Held through the reads, so two passes never answer one ask.
        let mut logs = lock(&self.logs);
        logs.retain(|view, at| match self.automations.chunk(*view, at) {
            Some(chunk) => {
                self.push([Event::AutomationLog(chunk)]);
                false
            }
            None => true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::read;
    use std::io::Cursor;

    fn from(text: &str, at: u64, live: bool) -> Option<(String, u64, bool)> {
        read(Cursor::new(text.as_bytes().to_vec()), at, live).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn a_live_log_gives_whole_lines_and_an_ended_one_everything() {
        assert_eq!(from("one\ntw", 0, true), Some(("one\n".to_owned(), 4, true)));
        assert_eq!(from("one\ntw", 4, true), None, "half a line waits for the rest");
        assert_eq!(from("one\ntw", 4, false), Some(("tw".to_owned(), 6, false)));
        assert_eq!(from("one\n", 4, false), Some((String::new(), 4, false)), "the end is said even with nothing left");
    }

    #[test]
    fn a_long_log_comes_in_chunks_and_a_long_line_whole() {
        let lines = "0123456789\n".repeat(super::CHUNK / 8);
        let Some((first, next, more)) = from(&lines, 0, false) else { panic!("no chunk") };
        assert!(first.ends_with('\n') && first.len() <= super::CHUNK && more);
        let Some((rest, end, more)) = from(&lines, next, false) else { panic!("no rest") };
        assert_eq!((first + &rest, end, more), (lines.clone(), lines.len() as u64, false));
        let line = format!("{}\n", "x".repeat(3 * super::CHUNK));
        assert_eq!(from(&line, 0, true), Some((line.clone(), line.len() as u64, true)));
    }
}
