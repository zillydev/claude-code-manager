//! A reply's `★ Insight` callouts, split out of its Markdown as `MarkdownBlock.tsx` does (`lib/insights.ts`): a line
//! that is only `` `★ Insight …` `` opens one, and a line that is only `` `─…` `` closes it; between them is the
//! callout's own Markdown.

/// A piece of a reply's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Markdown(String),
    Insight(String),
}

/// `text` in order, its Insight callouts apart; an opener with no closer stays Markdown.
pub fn split(text: &str) -> Vec<Segment> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let close = opens(lines[at]).then(|| (at + 1..lines.len()).find(|&j| closes(lines[j]))).flatten();
        match close {
            Some(end) => {
                push_prose(&mut out, &mut prose);
                out.push(Segment::Insight(lines[at + 1..end].join("\n")));
                at = end + 1;
            }
            None => {
                prose.push(lines[at]);
                at += 1;
            }
        }
    }
    push_prose(&mut out, &mut prose);
    out
}

fn push_prose(out: &mut Vec<Segment>, prose: &mut Vec<&str>) {
    let text = prose.join("\n");
    prose.clear();
    if !text.trim().is_empty() {
        out.push(Segment::Markdown(text));
    }
}

fn code_line(line: &str) -> Option<&str> {
    let inner = line.trim().strip_prefix('`')?.strip_suffix('`')?;
    (!inner.contains('`')).then_some(inner)
}

fn opens(line: &str) -> bool {
    code_line(line).is_some_and(|inner| inner.starts_with("★ Insight"))
}

fn closes(line: &str) -> bool {
    code_line(line).is_some_and(|inner| inner.starts_with('─'))
}
