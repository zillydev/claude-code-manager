//! `--tree`: `find`, `files` and `commands` over a document and every descendant it did not inherit (subagents,
//! teammates, swarm workers, workflow runs and their agents, the board), each line tagged with the document it is in.
//! A range cuts the root document only; each descendant is read whole.

use super::about::Kin;
use super::family::Child;
use super::find::{self, plural, Hit, Query};
use super::paging::emit_lines;
use super::touch::{self, Row};
use super::tree::WORKERS;
use super::view::Opts;
use super::{Doc, DocKind, Slice};
use crate::store::par;

/// How a `--tree` listing over more lines than the budget can be cut.
const BUDGET: &str = "one document's address in place of --tree";

/// What `f` found in each document of the tree, tagged `<addr> <kind>`, root first; and the addresses of the
/// descendants that could not be read.
struct Over<R> {
    docs: Vec<(String, R)>,
    unread: Vec<String>,
}

impl<R> Over<R> {
    /// `3 of 14 documents` hold what was asked for, or `any of 14 documents` when none does; and which could not be
    /// read.
    fn place(&self, holding: usize) -> String {
        let all = plural(self.docs.len(), "document");
        let mut place = match holding {
            0 if self.docs.len() == 1 => format!("{all} (it has no children)"),
            0 => format!("any of {all}"),
            n => format!("{n} of {all}"),
        };
        if !self.unread.is_empty() {
            const LIST: usize = 3;
            let more = self.unread.len().saturating_sub(LIST);
            let more = if more > 0 { format!(", +{more} more") } else { String::new() };
            place.push_str(&format!(", {} not read: {}{more}", self.unread.len(), self.unread[..self.unread.len().min(LIST)].join(", ")));
        }
        place
    }
}

/// `f` over `doc` within `slices` and over the whole of each descendant, opened in parallel. `name` is what the
/// command was given for `doc`.
fn over<R: Send>(doc: &Doc, name: &str, slices: &[Slice], kin: &Kin, f: impl Fn(&Doc, &[Slice]) -> R + Sync) -> Over<R> {
    // A workflow agent with no transcript is known only from its run record, which the workflow's document reads.
    let below: Vec<&Child> = kin.descendants().into_iter().filter(|c| c.kind != DocKind::WorkflowAgent || c.path.is_file()).collect();
    let read = par::map(&below, WORKERS, |c| {
        let child = kin.family.open_child(c, None).ok()?;
        Some(f(&child, &child.slices(None, None).unwrap_or_default()))
    });
    let mut out = Over { docs: vec![(format!("{name} {}", doc.origin.kind.as_str()), f(doc, slices))], unread: Vec::new() };
    for (c, r) in below.iter().zip(read) {
        let addr = kin.family.addr(c);
        match r {
            Some(r) => out.docs.push((format!("{addr} {}", c.kind.as_str()), r)),
            None => out.unread.push(addr),
        }
    }
    out
}

/// `[<tag> <loc>] <text>` for each line, the tags padded to one width.
fn tagged<'a>(lines: impl IntoIterator<Item = (&'a str, String, String)>) -> Vec<String> {
    let lines: Vec<(String, String)> = lines
        .into_iter()
        .map(|(tag, loc, text)| (if loc.is_empty() { format!("[{tag}]") } else { format!("[{tag} {loc}]") }, text))
        .collect();
    let width = lines.iter().map(|(p, _)| p.chars().count()).max().unwrap_or(0);
    lines.into_iter().map(|(p, text)| format!("{p:<width$} {text}")).collect()
}

/// `find` over the tree: every match, tagged with its document, the header's counts summed across them.
pub fn find(doc: &Doc, name: &str, slices: &[Slice], kin: &Kin, q: &Query, o: &Opts) -> String {
    let over = over(doc, name, slices, kin, |d, s| find::hits(d, s, q));
    let hits: Vec<(&str, &Hit)> = over.docs.iter().flat_map(|(tag, hits)| hits.iter().map(move |h| (tag.as_str(), h))).collect();
    let holding = over.docs.iter().filter(|(_, hits)| !hits.is_empty()).count();
    if hits.is_empty() {
        return format!("no match for /{}/ in {}\n", q.re.as_str(), over.place(0));
    }
    let turns: usize = over.docs.iter().map(|(_, hits)| hits.iter().map(|h| h.turn).collect::<std::collections::BTreeSet<_>>().len()).sum();
    let place = format!("{} across {}", plural(turns, "turn"), over.place(holding));
    let lines = tagged(hits.iter().take(q.max).map(|(tag, h)| (*tag, h.loc(), h.what())));
    let narrow = "--in, --tool, --op or --role (--from/--to cut only the root)";
    find::listing(hits.iter().map(|(_, h)| *h), &place, lines, q, o, narrow, BUDGET)
}

/// `files` over the tree: each document's files, tagged with it.
pub fn files(doc: &Doc, name: &str, slices: &[Slice], kin: &Kin, o: &Opts) -> String {
    let over = over(doc, name, slices, kin, touch::file_rows);
    rows(&over, |n, place| touch::files_head(&format!("{n} files in {place}")), touch::NO_FILES, "files", o)
}

/// `commands` over the tree: each document's shell commands, tagged with it.
pub fn commands(doc: &Doc, name: &str, slices: &[Slice], kin: &Kin, failed_only: bool, o: &Opts) -> String {
    let over = over(doc, name, slices, kin, |d, s| touch::command_rows(d, s, failed_only));
    let what = if failed_only { "commands --failed" } else { "commands" };
    rows(&over, |n, place| format!("{n} commands in {place}\n"), touch::no_commands(failed_only), what, o)
}

/// `head(rows, where they are)`, then the rows tagged with their documents; `none` when there are none.
fn rows(over: &Over<Vec<Row>>, head: impl Fn(usize, &str) -> String, none: &str, what: &str, o: &Opts) -> String {
    let holding = over.docs.iter().filter(|(_, rows)| !rows.is_empty()).count();
    if holding == 0 {
        return format!("{none} in {}\n", over.place(0));
    }
    let head = head(over.docs.iter().map(|(_, rows)| rows.len()).sum(), &over.place(holding));
    let lines = tagged(over.docs.iter().flat_map(|(tag, rows)| rows.iter().map(move |r| (tag.as_str(), r.loc.clone(), r.text.clone()))));
    emit_lines(std::iter::once(head).chain(lines.into_iter().map(|l| l + "\n")).collect(), o, what, BUDGET)
}

#[cfg(test)]
mod tests;
