//! Paging up to the budget: a range of turns as pieces never split, one long text for `show` (a tool call's result or
//! a document's named section) by line, and the lines of a listing (`find`, `files`, `commands`).

use std::num::NonZeroUsize;
use std::ops::RangeInclusive;

use anyhow::{bail, Result};
use regex::Regex;

use super::{chars_for, fmt_tok};
use super::view::{chars, commas, Opts};

/// Which lines of a result `show` prints.
#[derive(Debug, Clone, Default)]
pub struct LineFilter {
    /// 1-based inclusive `(first, last)`; no `last` runs to the end.
    pub lines: Option<(usize, Option<usize>)>,
    pub grep: Option<Regex>,
    /// Lines shown around each `grep` match.
    pub context: usize,
    /// First output line to keep, including context from earlier matches.
    pub from_line: Option<NonZeroUsize>,
}

/// One piece of output that is never split: printed whole or left for the continuation.
pub(super) struct Piece {
    pub(super) text: String,
    /// The address a continuation starts from to begin with this piece.
    pub(super) start: String,
    /// Ordinals of the first and last turn it covers.
    pub(super) n: usize,
    pub(super) last: usize,
    /// What `show` takes to print this piece alone.
    pub(super) whole: String,
}

/// What a range opens and ends with that is not a turn, counted against the budget like the turns.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    /// Printed first; the caller gives one only when the range starts at the document's start.
    pub head: Option<String>,
    /// Printed after the last piece, only on the page that reaches it.
    pub tail: Option<Tail>,
}

#[derive(Debug, Clone)]
pub struct Tail {
    pub text: String,
    /// What `show` takes to print the whole of what it heads, when it does not fit.
    pub whole: String,
}

/// Print `frame`'s head, the pieces and its tail up to the budget, then say what is left and the command that
/// continues.
pub(super) fn emit(pieces: Vec<Piece>, frame: &Frame, o: &Opts, sub: &str, flags: &str) -> String {
    let head = frame.head.as_deref().unwrap_or_default();
    let tail = frame.tail.as_ref();
    let total: usize = chars(head) + pieces.iter().map(|p| chars(&p.text)).sum::<usize>() + tail.map_or(0, |t| chars(&t.text));
    let limit = match o.budget {
        Some(b) if total > chars_for(b) => chars_for(b),
        _ => return [head.to_string()].into_iter().chain(pieces.into_iter().map(|p| p.text)).chain(tail.map(|t| t.text.clone())).collect(),
    };
    let mut out = head.to_string();
    let mut used = chars(head);
    let mut shown = 0usize;
    for p in &pieces {
        let size = chars(&p.text);
        let room = limit.saturating_sub(used);
        if shown == 0 && size > room {
            let end = p.text.char_indices().nth(room).map_or(p.text.len(), |(i, _)| i);
            out.push_str(p.text[..end].trim_end());
            out.push_str(&format!(
                "\n…[cut at the budget, +{} of this piece left · {} show {} {} -o <file>]\n\n",
                fmt_tok(size - room).trim_start_matches('~'),
                o.cmd,
                o.session,
                p.whole
            ));
            used += size;
            shown = 1;
            break;
        }
        if used + size > limit {
            break;
        }
        out.push_str(&p.text);
        used += size;
        shown += 1;
    }
    let range = match shown {
        0 => "nothing".to_string(),
        _ => format!("#{}–#{}", pieces[0].n, pieces[shown - 1].last),
    };
    let line = match (pieces.get(shown), tail) {
        (Some(next), _) => format!(
            "── budget reached: {range} shown, {} left · continue: {} {sub} {} --from {}{flags} · or add -o <file> to write it all\n",
            fmt_tok(total - used),
            o.cmd,
            o.session,
            next.start
        ),
        (None, Some(t)) if used + chars(&t.text) > limit => {
            format!("── budget reached: {range} shown · then its {}: {} show {} {}\n", t.whole, o.cmd, o.session, t.whole)
        }
        (None, Some(t)) => format!("{}── end of range: {range} shown\n", t.text),
        (None, None) => format!("── end of range: {range} shown\n"),
    };
    out.push_str(&line);
    out
}

fn context_windows(matches: impl Iterator<Item = usize>, context: usize, start: usize, last: usize) -> impl Iterator<Item = RangeInclusive<usize>> {
    let mut after = start.saturating_sub(1);
    matches.map(move |i| {
        let lo = i.saturating_sub(context);
        let hi = i.saturating_add(context).min(last);
        let window = lo.max(after.saturating_add(1))..=hi;
        after = after.max(hi);
        window
    })
}

/// `out` followed by the lines of `text` that `filter` keeps, up to the budget, then the command that continues from
/// the first line left out. `me` is what `show` takes to print `text`.
pub(super) fn page(mut out: String, text: &str, filter: &LineFilter, o: &Opts, me: &str) -> Result<String> {
    let all: Vec<&str> = text.lines().collect();
    let (first, last) = match filter.lines {
        Some((a, b)) => (a.max(1), b.unwrap_or(all.len()).min(all.len())),
        None => (1, all.len()),
    };
    if first > all.len() && !all.is_empty() {
        bail!("--lines starts at {first} but {me} has {} lines", all.len());
    }
    let wanted: Vec<usize> = match &filter.grep {
        None => (first..=last).collect(),
        Some(re) => {
            let start = filter.from_line.map_or(first, NonZeroUsize::get).max(first);
            // Earlier matches can still contribute up to `context` lines after the match.
            let search = start.saturating_sub(filter.context).max(first);
            let matches = (search..=last).filter(|&i| re.is_match(all[i - 1]));
            let keep: Vec<_> = context_windows(matches, filter.context, start, last).flatten().collect();
            if keep.is_empty() {
                out.push_str("    (no line matches)\n");
            }
            keep
        }
    };
    let limit = o.budget.map(chars_for);
    let numbered = filter.grep.is_some();
    let mut used = chars(&out);
    let mut printed = 0usize;
    for (idx, i) in wanted.iter().enumerate() {
        let mut line = if numbered { format!("    {i}: {}\n", all[i - 1]) } else { format!("    {}\n", all[i - 1]) };
        if let Some(limit) = limit {
            let size = chars(&line);
            if idx > 0 && used + size > limit {
                break;
            }
            if size > limit {
                let end = line.char_indices().nth(limit).map_or(line.len(), |(j, _)| j);
                line = format!("{}…[+{} chars of this line; -o <file> writes it whole]\n", &line[..end], commas(size - limit));
            }
        }
        used += chars(&line);
        out.push_str(&line);
        printed += 1;
    }
    if printed < wanted.len() {
        let next = wanted[printed];
        let mut cont = format!("{} show {} {me}", o.cmd, o.session);
        let lines = match &filter.grep {
            Some(re) => {
                cont.push_str(&format!(" --grep='{}' --from-line {next}", re.as_str().replace('\'', "'\\''")));
                if filter.context > 0 {
                    cont.push_str(&format!(" -C {}", filter.context));
                }
                filter.lines
            }
            None => Some((next, filter.lines.and_then(|(_, end)| end))),
        };
        if let Some((start, end)) = lines {
            cont.push_str(&format!(" --lines {start}-"));
            if let Some(end) = end {
                cont.push_str(&end.to_string());
            }
        }
        out.push_str(&format!(
            "── budget reached: lines {}–{} of {} shown · continue: {cont} · or add -o <file> to write it all\n",
            wanted[0],
            wanted[printed - 1],
            commas(all.len())
        ));
    }
    Ok(out)
}

/// Lines up to the budget, then how many were left out and how to `narrow` what the command prints.
pub(super) fn emit_lines(lines: Vec<String>, o: &Opts, what: &str, narrow: &str) -> String {
    let Some(limit) = o.budget.map(chars_for) else { return lines.concat() };
    let mut out = String::new();
    let mut used = 0usize;
    for (i, line) in lines.iter().enumerate() {
        let size = chars(line);
        if i > 1 && used + size > limit {
            out.push_str(&format!(
                "── budget reached: {} of {} lines shown · narrow with {narrow}, or add -o <file> to write all of `{what}`\n",
                i,
                lines.len()
            ));
            return out;
        }
        out.push_str(line);
        used += size;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::context_windows;

    #[test]
    fn overlapping_windows_visit_each_selected_line_once() {
        let last = 20_000;
        for context in [4096, usize::MAX] {
            let windows = context_windows(1..=last, context, 3, last);
            assert!(windows.flatten().eq(3..=last), "trim overlap before walking each context window");
        }
    }
}
