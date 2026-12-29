//! What the calls in a range touched: the files the file tools read, edited or wrote, and the shell commands run.

use std::collections::HashMap;

use super::paging::emit_lines;
use super::view::Opts;
use super::{call_summary, Doc, Op, Part, Slice};

fn relative<'a>(doc: &Doc, path: &'a str) -> &'a str {
    doc.cwd
        .as_deref()
        .and_then(|cwd| path.strip_prefix(cwd))
        .map(|p| p.trim_start_matches('/'))
        .filter(|p| !p.is_empty())
        .unwrap_or(path)
}

/// One line of a listing: where in its document it is, and what it says.
pub(super) struct Row {
    /// What a single document's listing starts the line with: `#n <turn id>.<k>`; empty for a file's row.
    pub(super) head: String,
    /// `#n.k`, where `--tree` puts it; empty for a file's row.
    pub(super) loc: String,
    pub(super) text: String,
}

impl Row {
    fn line(&self) -> String {
        if self.head.is_empty() {
            format!("{}\n", self.text)
        } else {
            format!("{} {}\n", self.head, self.text)
        }
    }
}

pub(super) const NO_FILES: &str = "no file was read, edited or written through the file tools";

/// `files`' header, after how many files there are and where.
pub(super) fn files_head(place: &str) -> String {
    format!("{place} · R read · E edit · W write (files touched only by shell commands are not listed)\n")
}

/// One row per file the range read, edited or wrote, in order of first touch.
pub(super) fn file_rows(doc: &Doc, slices: &[Slice]) -> Vec<Row> {
    #[derive(Default)]
    struct Touch {
        read: usize,
        edit: usize,
        write: usize,
        turns: Vec<usize>,
    }
    let mut order: Vec<String> = Vec::new();
    let mut by_path: HashMap<String, Touch> = HashMap::new();
    for s in slices {
        let turn = &doc.turns[s.turn];
        for part in &turn.parts[s.lo..s.hi] {
            let Part::Call(c) = part else { continue };
            for (kind, path) in c.files() {
                let touch = by_path.entry(path.to_string()).or_insert_with(|| {
                    order.push(path.to_string());
                    Touch::default()
                });
                match kind {
                    Op::Read => touch.read += 1,
                    Op::Write => touch.write += 1,
                    _ => touch.edit += 1,
                }
                if touch.turns.last() != Some(&turn.n) {
                    touch.turns.push(turn.n);
                }
            }
        }
    }
    order
        .iter()
        .map(|path| {
            let t = &by_path[path];
            let ops: Vec<String> =
                [("R", t.read), ("E", t.edit), ("W", t.write)].into_iter().filter(|(_, n)| *n > 0).map(|(tag, n)| format!("{tag}{n}")).collect();
            let turns = match t.turns.as_slice() {
                [one] => format!("#{one}"),
                many => format!("#{}–#{} ({} turns)", many[0], many[many.len() - 1], many.len()),
            };
            Row { head: String::new(), loc: String::new(), text: format!("{:<10} {}  {turns}", ops.join(" "), relative(doc, path)) }
        })
        .collect()
}

/// Every file the range read, edited or wrote, in order of first touch.
pub fn files(doc: &Doc, slices: &[Slice], o: &Opts) -> String {
    let rows = file_rows(doc, slices);
    if rows.is_empty() {
        return format!("{NO_FILES} in this range\n");
    }
    let lines = std::iter::once(files_head(&format!("{} files", rows.len()))).chain(rows.iter().map(Row::line)).collect();
    emit_lines(lines, o, "files", "--from/--to")
}

/// One row per shell command in the range, in order, with how it ended.
pub(super) fn command_rows(doc: &Doc, slices: &[Slice], failed_only: bool) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for s in slices {
        let turn = &doc.turns[s.turn];
        for part in &turn.parts[s.lo..s.hi] {
            let Part::Call(c) = part else { continue };
            if c.op() != Some(Op::Shell) {
                continue;
            }
            let failed = c.failed();
            if failed_only && !failed {
                continue;
            }
            let mark = match &c.result {
                None => "none ",
                Some(_) if failed => "ERROR",
                Some(_) => "ok   ",
            };
            let who = if c.name == "!" { " (user)" } else { "" };
            rows.push(Row {
                head: format!("#{} {}.{}", turn.n, turn.addr(), c.k),
                loc: format!("#{}.{}", turn.n, c.k),
                text: format!("{mark} {}{who}", call_summary(&c.name, &c.input)),
            });
        }
    }
    rows
}

/// What `commands` says when it lists none.
pub(super) fn no_commands(failed_only: bool) -> &'static str {
    if failed_only {
        "no shell command failed"
    } else {
        "no shell commands"
    }
}

/// The shell commands in the range, in order, with how each ended.
pub fn commands(doc: &Doc, slices: &[Slice], failed_only: bool, o: &Opts) -> String {
    let rows = command_rows(doc, slices, failed_only);
    if rows.is_empty() {
        return format!("{} in this range\n", no_commands(failed_only));
    }
    let lines = std::iter::once(format!("{} commands\n", rows.len())).chain(rows.iter().map(Row::line)).collect();
    emit_lines(lines, o, if failed_only { "commands --failed" } else { "commands" }, "--from/--to")
}

#[cfg(test)]
mod tests {
    use super::super::testkit::sample;
    use super::super::view::{Detail, Zone, DEFAULT_CAP};
    use super::*;

    #[test]
    fn files_and_commands_list_what_the_calls_touched() {
        let doc = sample();
        let o = Opts { detail: Detail::Calls, cap: DEFAULT_CAP, budget: None, zone: Zone::Utc, cmd: "ccm session".into(), session: "S".into() };
        let f = files(&doc, &doc.slices(None, None).unwrap(), &o);
        assert!(f.contains("R1 E1      src/lib.rs  #2\n"), "{f}");
        let c = commands(&doc, &doc.slices(None, None).unwrap(), false, &o);
        assert!(c.contains("#2 b1b1b1b1.2 ERROR cargo test\n"), "{c}");
        assert_eq!(commands(&doc, &doc.slices(None, None).unwrap(), true, &o).lines().count(), 2);
    }

    #[test]
    fn each_file_of_an_opencode_patch_is_listed() {
        let patch = "*** Begin Patch\n*** Add File: new.txt\n+a\n*** Update File: old.txt\n@@\n-a\n+b\n*** End Patch";
        let mut lines = super::super::testkit::Lines::new();
        let doc = lines.user("a1", "go").assistant("b1", "", &[("t1", "patch", serde_json::json!({ "patchText": patch }))]).doc();
        let rows: Vec<String> = file_rows(&doc, &doc.slices(None, None).unwrap()).into_iter().map(|r| r.text).collect();
        assert_eq!(rows, ["W1         new.txt  #2", "E1         old.txt  #2"]);
    }
}
