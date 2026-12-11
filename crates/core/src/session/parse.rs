use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek};
use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Utc};

use super::event::Event;

/// Outcome of parsing a single jsonl file.
pub struct ParseOutcome {
    pub events: Vec<Event>,
    /// Count of unparseable lines — exposed for a future warnings surface.
    #[allow(dead_code)]
    pub parse_errors: usize,
    pub bytes_read: u64,
}

/// Read a jsonl file from the start, parsing every line. Unparseable lines
/// are counted but otherwise ignored — we never abort on a single bad line.
///
/// `bytes_read` covers exactly what was parsed, measured while reading: lines appended during the parse are
/// included once, and a half-written last line is left for [`parse_tail`] rather than skipped or read twice.
pub fn parse_file(path: &Path) -> Result<ParseOutcome> {
    let mut file = File::open(path)?;
    // Sized once: a long session's events run to tens of MB, and each block a doubling Vec outgrows stays in macOS's
    // large-allocation cache, which grew the app's footprint by ~15 MiB per open of a 2,000-turn transcript.
    let mut events = Vec::with_capacity(count_lines(&mut file)?);
    file.rewind()?;
    let mut reader = BufReader::new(file);
    let mut parse_errors = 0;
    let mut bytes_read = 0u64;
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim();
        if !line.is_empty() {
            match serde_json::from_str::<Event>(line) {
                Ok(ev) => events.push(ev),
                // A last line with no newline yet is still being written: leave it unconsumed.
                Err(_) if !buf.ends_with(b"\n") => break,
                Err(_) => parse_errors += 1,
            }
        }
        bytes_read += n as u64;
    }

    Ok(ParseOutcome {
        events,
        parse_errors,
        bytes_read,
    })
}

/// The lines in `file` from where it stands, a last one with no newline included.
fn count_lines(file: &mut File) -> Result<usize> {
    let mut buf = [0u8; 64 * 1024];
    let (mut lines, mut last) = (0, b'\n');
    loop {
        let n = file.read(&mut buf)?;
        let Some(&end) = buf[..n].last() else { break };
        lines += buf[..n].iter().filter(|&&b| b == b'\n').count();
        last = end;
    }
    Ok(lines + usize::from(last != b'\n'))
}

/// Parse new lines appended to a jsonl file since `from_offset`. Returns the
/// new events, parse error count, and the new offset to record; `None` when the
/// file is shorter than `from_offset` (truncated, or replaced under its path), so
/// what it holds no longer continues what was read and only [`parse_file`] reads it.
pub fn parse_tail(path: &Path, from_offset: u64) -> Result<Option<ParseOutcome>> {
    use std::io::SeekFrom;

    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len < from_offset {
        return Ok(None);
    }
    if len == from_offset {
        return Ok(Some(ParseOutcome {
            events: Vec::new(),
            parse_errors: 0,
            bytes_read: from_offset,
        }));
    }
    file.seek(SeekFrom::Start(from_offset))?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;

    // Only whole lines are read: a last one with no newline yet (cut anywhere, mid-character included) waits.
    let consumed = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let mut events = Vec::new();
    let mut parse_errors = 0;
    for line in buf[..consumed].split(|&b| b == b'\n') {
        let line = String::from_utf8_lossy(line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<Event>(trimmed) {
            Ok(ev) => events.push(ev),
            Err(_) => parse_errors += 1,
        }
    }

    Ok(Some(ParseOutcome {
        events,
        parse_errors,
        bytes_read: from_offset + consumed as u64,
    }))
}

/// The last real conversation turn's `(timestamp, awaiting_input)`, read from only
/// the file's tail (no full parse) — the cheap activity probe behind the sidebar
/// running/unread dots. `awaiting_input` comes from [`Event::awaits_user`], the
/// same predicate the full parse uses. Skips meta turns and the rename
/// `custom-title` line.
///
/// A pending question needs no "was it answered?" bookkeeping: the answer lands
/// as a `tool_result` user line, which is itself an activity turn, so it simply
/// becomes the last one.
pub fn last_activity(path: &Path) -> Option<(DateTime<Utc>, bool)> {
    const TAIL_BYTES: u64 = 65_536;
    let len = std::fs::metadata(path).ok()?.len();
    let outcome = parse_tail(path, len.saturating_sub(TAIL_BYTES)).ok()??;
    let ev = outcome
        .events
        .iter()
        .rev()
        .find(|ev| ev.is_activity_turn() && ev.timestamp().is_some())?;
    Some((ev.timestamp()?, ev.awaits_user()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile_lite::TempPath;

    // tiny inline tempfile helper so we don't add a dev dep just for this
    mod tempfile_lite {
        use std::path::PathBuf;
        pub struct TempPath(pub PathBuf);
        impl Drop for TempPath {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
    }

    fn tmp(name: &str) -> TempPath {
        let mut p = std::env::temp_dir();
        p.push(format!("claude-code-manager-test-{}-{}.jsonl", name, std::process::id()));
        let _ = std::fs::remove_file(&p);
        TempPath(p)
    }

    #[test]
    fn a_half_written_last_line_is_left_for_the_tail() {
        let p = tmp("half-written");
        let first = r#"{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","message":{"role":"user","content":"one"}}"#;
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, "{first}").unwrap();
        write!(f, r#"{{"type":"user","uuid":"00000000-0000-0000-0000-000000000002","message":{{"role":"#).unwrap();
        drop(f);

        let opened = parse_file(&p.0).unwrap();
        assert_eq!(opened.events.len(), 1);
        assert_eq!(opened.bytes_read, first.len() as u64 + 1, "only whole lines are consumed");

        let mut f = std::fs::OpenOptions::new().append(true).open(&p.0).unwrap();
        writeln!(f, r#""user","content":"two"}}}}"#).unwrap();
        drop(f);
        let tail = parse_tail(&p.0, opened.bytes_read).unwrap().unwrap();
        assert_eq!(tail.events.len(), 1, "the finished line arrives once, via the tail");
    }

    #[test]
    fn a_whole_last_line_without_a_newline_is_parsed_once() {
        let p = tmp("no-trailing-newline");
        let mut f = File::create(&p.0).unwrap();
        write!(f, r#"{{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","message":{{"role":"user","content":"one"}}}}"#).unwrap();
        drop(f);

        let opened = parse_file(&p.0).unwrap();
        assert_eq!(opened.events.len(), 1);

        let mut f = std::fs::OpenOptions::new().append(true).open(&p.0).unwrap();
        writeln!(f).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"00000000-0000-0000-0000-000000000002","message":{{"role":"user","content":"two"}}}}"#).unwrap();
        drop(f);
        let tail = parse_tail(&p.0, opened.bytes_read).unwrap().unwrap();
        assert_eq!(tail.events.len(), 1, "the first line isn't sent again");
    }

    #[test]
    fn parses_basic_file() {
        let p = tmp("basic");
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, r#"{{"type":"ai-title","aiTitle":"hi","sessionId":"x"}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","message":{{"role":"user","content":"hello"}}}}"#).unwrap();
        writeln!(f, "this is not json").unwrap();
        drop(f);

        let out = parse_file(&p.0).unwrap();
        assert_eq!(out.events.len(), 2);
        assert_eq!(out.parse_errors, 1);
        assert_eq!(out.events.capacity(), 3, "events are sized to the file's lines up front, never grown by doubling");
    }

    #[test]
    fn tail_only_returns_new_lines() {
        let p = tmp("tail");
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, r#"{{"type":"ai-title","aiTitle":"a","sessionId":"x"}}"#).unwrap();
        drop(f);

        let out1 = parse_file(&p.0).unwrap();
        assert_eq!(out1.events.len(), 1);

        let mut f = std::fs::OpenOptions::new().append(true).open(&p.0).unwrap();
        writeln!(f, r#"{{"type":"ai-title","aiTitle":"b","sessionId":"x"}}"#).unwrap();
        drop(f);

        let out2 = parse_tail(&p.0, out1.bytes_read).unwrap().unwrap();
        assert_eq!(out2.events.len(), 1);
    }

    #[test]
    fn whole_lines_ahead_of_a_line_cut_mid_character_are_read() {
        let p = tmp("mid-utf8");
        let whole = r#"{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","message":{"role":"user","content":"one 🙂"}}"#;
        let next = r#"{"type":"user","uuid":"00000000-0000-0000-0000-000000000002","message":{"role":"user","content":"two 🙂"}}"#;
        let cut = next.find('🙂').unwrap() + 2;
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, "{whole}").unwrap();
        f.write_all(&next.as_bytes()[..cut]).unwrap();
        drop(f);

        let tail = parse_tail(&p.0, 0).unwrap().unwrap();
        assert_eq!((tail.events.len(), tail.bytes_read), (1, whole.len() as u64 + 1), "the whole line, before the cut one");
        let mut f = std::fs::OpenOptions::new().append(true).open(&p.0).unwrap();
        f.write_all(&next.as_bytes()[cut..]).unwrap();
        writeln!(f).unwrap();
        drop(f);
        assert_eq!(parse_tail(&p.0, tail.bytes_read).unwrap().unwrap().events.len(), 1, "the cut line once it is whole");
    }

    #[test]
    fn a_file_shorter_than_the_offset_read_is_not_tailed() {
        let p = tmp("shrunk");
        let line = |n: u8| format!(r#"{{"type":"user","uuid":"00000000-0000-0000-0000-0000000000{n:02x}","message":{{"role":"user","content":"m{n}"}}}}"#);
        std::fs::write(&p.0, format!("{}\n{}\n{}\n", line(1), line(2), line(3))).unwrap();
        let read = parse_file(&p.0).unwrap().bytes_read;
        assert!(parse_tail(&p.0, read).unwrap().is_some_and(|t| t.events.is_empty() && t.bytes_read == read), "nothing new");

        // Truncated in place, then replaced under its path by a shorter file whose lines the offset would skip.
        std::fs::OpenOptions::new().write(true).open(&p.0).unwrap().set_len(read / 2).unwrap();
        assert!(parse_tail(&p.0, read).unwrap().is_none(), "truncated");
        let next = p.0.with_extension("next");
        std::fs::write(&next, format!("{}\n{}\n", line(4), line(5))).unwrap();
        std::fs::rename(&next, &p.0).unwrap();
        assert!(parse_tail(&p.0, read).unwrap().is_none(), "replaced shorter");
        assert_eq!(parse_file(&p.0).unwrap().events.len(), 2, "read whole, from its start");
    }

    #[test]
    fn last_activity_skips_trailing_custom_title() {
        let p = tmp("last_activity_title");
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","timestamp":"2026-06-22T10:00:05Z","message":{{"role":"user","content":"hello"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"custom-title","customTitle":"renamed"}}"#).unwrap();
        drop(f);

        let expected: DateTime<Utc> = "2026-06-22T10:00:05Z".parse().unwrap();
        // last real turn is a user message → not awaiting (mid-turn).
        assert_eq!(last_activity(&p.0), Some((expected, false)));
    }

    #[test]
    fn last_activity_awaiting_when_assistant_end_turn_last() {
        let p = tmp("last_activity_endturn");
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","timestamp":"2026-06-22T10:00:05Z","message":{{"role":"user","content":"hi"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-000000000002","timestamp":"2026-06-22T10:00:09Z","message":{{"stop_reason":"end_turn","content":[]}}}}"#).unwrap();
        drop(f);

        let expected: DateTime<Utc> = "2026-06-22T10:00:09Z".parse().unwrap();
        assert_eq!(last_activity(&p.0), Some((expected, true)));
    }

    #[test]
    fn last_activity_awaiting_on_a_pending_question() {
        // AskUserQuestion renders as a selection UI and blocks on the USER, but
        // its turn stops with `tool_use`, not `end_turn`. Read as mid-turn, the
        // sidebar showed "running" until RUNNING_STALE_SECS expired and then
        // nothing at all — the one state where the user most needs a nudge.
        let p = tmp("last_activity_question");
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","timestamp":"2026-06-22T10:00:05Z","message":{{"role":"user","content":"hi"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-000000000002","timestamp":"2026-06-22T10:00:09Z","message":{{"stop_reason":"tool_use","content":[{{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{{}}}}]}}}}"#).unwrap();
        drop(f);

        let expected: DateTime<Utc> = "2026-06-22T10:00:09Z".parse().unwrap();
        assert_eq!(last_activity(&p.0), Some((expected, true)));
    }

    #[test]
    fn last_activity_not_awaiting_once_the_question_is_answered() {
        // The answer arrives as a tool_result user line, which IS an activity
        // turn — so the pending-question state ends without extra bookkeeping.
        let p = tmp("last_activity_answered");
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-000000000002","timestamp":"2026-06-22T10:00:09Z","message":{{"stop_reason":"tool_use","content":[{{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{{}}}}]}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"00000000-0000-0000-0000-000000000003","timestamp":"2026-06-22T10:01:00Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t1","content":"picked"}}]}}}}"#).unwrap();
        drop(f);

        let expected: DateTime<Utc> = "2026-06-22T10:01:00Z".parse().unwrap();
        assert_eq!(last_activity(&p.0), Some((expected, false)));
    }

    #[test]
    fn last_activity_still_mid_turn_for_an_ordinary_tool_call() {
        // A Bash call blocks on CLAUDE, not the user — that must keep reading as
        // running, or every long tool would masquerade as "your turn".
        let p = tmp("last_activity_bash");
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-000000000002","timestamp":"2026-06-22T10:00:09Z","message":{{"stop_reason":"tool_use","content":[{{"type":"tool_use","id":"t1","name":"Bash","input":{{}}}}]}}}}"#).unwrap();
        drop(f);

        let expected: DateTime<Utc> = "2026-06-22T10:00:09Z".parse().unwrap();
        assert_eq!(last_activity(&p.0), Some((expected, false)));
    }

    #[test]
    fn last_activity_ignores_a_sidechain_question() {
        // A subagent's question never reaches the user's UI, so it must not mark
        // the parent session as "your turn".
        let p = tmp("last_activity_sidechain_q");
        let mut f = File::create(&p.0).unwrap();
        writeln!(f, r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-000000000002","isSidechain":true,"timestamp":"2026-06-22T10:00:09Z","message":{{"stop_reason":"tool_use","content":[{{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{{}}}}]}}}}"#).unwrap();
        drop(f);

        let expected: DateTime<Utc> = "2026-06-22T10:00:09Z".parse().unwrap();
        assert_eq!(last_activity(&p.0), Some((expected, false)));
    }

    #[test]
    fn last_activity_none_for_missing_file() {
        assert_eq!(last_activity(Path::new("/no/such/file-xyz.jsonl")), None);
    }
}
