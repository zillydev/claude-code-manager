//! A document's named sections, the text it holds that is not a turn (a workflow's `script`, `args`, `logs`,
//! `result` and `error`): `read` frames the turns with them and `show <s> <section>` prints one whole. A fork's copy
//! of a swarm board is framed by a note naming its owner.

use anyhow::{bail, Result};

use super::about::{run_line, short};
use super::paging::{page, Frame, LineFilter, Tail};
use super::view::{self, chars, line_count, Opts};
use super::{fmt_tok, one_line, Addr, Doc, DocKind, Section, Slice};

/// Lines of the result `read` ends a workflow with.
const HEAD_LINES: usize = 20;
/// Characters of each of those lines.
const HEAD_WIDTH: usize = 200;

/// The conversation in `slices`, as [`view::read`] prints it: a workflow's read opens with its run and sections when
/// it starts at the first turn and ends with the head of its result, and a fork's copy of a board opens naming the
/// board's owner.
pub fn read(doc: &Doc, slices: &[Slice], to: Option<Addr>, o: &Opts) -> String {
    let frame = match doc.origin.kind {
        DocKind::Workflow => Frame { head: from_start(slices).then(|| header(doc, o)), tail: to.map_or_else(|| footer(doc, o), |_| None) },
        _ => Frame { head: owner_note(doc, slices, o), tail: None },
    };
    view::read_framed(doc, slices, to, o, &frame)
}

/// The outline of `slices`, as [`view::outline`] prints it, with a fork's board opening naming the board's owner.
pub fn outline(doc: &Doc, slices: &[Slice], to: Option<Addr>, preview: usize, o: &Opts) -> String {
    view::outline_framed(doc, slices, to, preview, o, &Frame { head: owner_note(doc, slices, o), tail: None })
}

fn from_start(slices: &[Slice]) -> bool {
    slices.first().is_none_or(|s| s.turn == 0 && s.lo == 0)
}

/// For a fork's copy of a swarm board read from its start: where the board the swarm writes to is.
fn owner_note(doc: &Doc, slices: &[Slice], o: &Opts) -> Option<String> {
    let owner = doc.origin.meta.get("inherited_from").and_then(|v| v.as_str()).filter(|_| doc.origin.kind == DocKind::SwarmBoard)?;
    let owner = short(owner);
    let note = format!("note     a fork's copy: the swarm and its board are {owner}'s → {} read {owner}/board\n\n", o.cmd);
    from_start(slices).then_some(note)
}

fn header(doc: &Doc, o: &Opts) -> String {
    let m = &doc.origin.meta;
    let mut out = format!("workflow {} · {}\n", o.session, run_line(m));
    if let Some(summary) = m.get("summary").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        out.push_str(&format!("summary  {}\n", one_line(summary, 300)));
    }
    for s in &doc.origin.sections {
        out.push_str(&format!(
            "section  {:<6} {} · {} · {} show {} {}\n",
            s.name,
            fmt_tok(chars(&s.text)),
            line_count(s.text.lines().count()),
            o.cmd,
            o.session,
            s.name
        ));
    }
    out.push('\n');
    out
}

/// The first lines of the run's result, or its error when it has no result.
fn footer(doc: &Doc, o: &Opts) -> Option<Tail> {
    let s = section(doc, "result").or_else(|| section(doc, "error"))?;
    let lines: Vec<&str> = s.text.lines().collect();
    let mut out = format!("── {} · {} · {}\n", s.name, fmt_tok(chars(&s.text)), line_count(lines.len()));
    for line in lines.iter().take(HEAD_LINES) {
        out.push_str(&format!("    {}\n", cut(line, HEAD_WIDTH)));
    }
    let cut_lines = lines.len() > HEAD_LINES || lines.iter().take(HEAD_LINES).any(|l| chars(l) > HEAD_WIDTH);
    if cut_lines {
        out.push_str(&format!("    …[all of it: {} show {} {}]\n", o.cmd, o.session, s.name));
    }
    Some(Tail { text: out, whole: s.name.clone() })
}

fn cut(line: &str, max: usize) -> String {
    match line.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.to_string(),
    }
}

fn section<'a>(doc: &'a Doc, name: &str) -> Option<&'a Section> {
    doc.origin.sections.iter().find(|s| s.name == name)
}

/// The section `id` names, paged by `filter`; `None` when `id` is not a section name, so it is a turn or call.
pub fn show(doc: &Doc, id: &str, filter: &LineFilter, o: &Opts) -> Result<Option<String>> {
    let id = id.trim();
    if doc.origin.kind != DocKind::Workflow || !super::workflow::SECTIONS.contains(&id) {
        return Ok(None);
    }
    let Some(s) = section(doc, id) else {
        let present: Vec<&str> = doc.origin.sections.iter().map(|s| s.name.as_str()).collect();
        let recorded = doc.origin.meta.get("status").and_then(|v| v.as_str()) != Some(super::workflow::NO_RECORD);
        match present.as_slice() {
            [] if !recorded => bail!(
                "{} has no run record, so no script, args, logs, result or error: its agents' transcripts are all there is → {} tree {}",
                o.session,
                o.cmd,
                o.session
            ),
            [] => bail!("{} has no {id}: its run record holds no script, args, logs, result or error", o.session),
            _ => bail!("{} has no {id}; its sections are {}", o.session, present.join(", ")),
        }
    };
    let head = format!("── {} {} · {} · {}:\n", o.session, s.name, fmt_tok(chars(&s.text)), line_count(s.text.lines().count()));
    page(head, &s.text, filter, o, &s.name).map(Some)
}

#[cfg(test)]
mod tests;
