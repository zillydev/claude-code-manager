//! What a file-editing call changes, whichever CLI's tool made it: one replacement, a whole file written, or several
//! hunks; and the files a shell command changed. Each is rune-kit's diff, the one the card's `DiffView` draws: an
//! edit's two texts diffed once with every unchanged line kept, a shell change's hunks as Claude Code gave them. The
//! card keeps the unified patch the view reads and the rows that patch lays out, so the box's height, the part's line
//! count and find's text are the drawn rows.

use std::ops::Range;

use ccm_domain::backend::transcript::{FileChange, FileChanges};
use rune_kit::diff::{FileDiff, parse};
use serde_json::Value;

use super::json::str_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
    /// Its numbers on each side it is on, which name its row in the view.
    pub old: Option<u32>,
    pub new: Option<u32>,
}

/// A file's diff as `DiffView` lays it out under the file's header: the unified patch it reads, a row per hunk line
/// in order, and a folded row for each run of unchanged lines the patch leaves out before a hunk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Hunks {
    pub patch: String,
    pub lines: Vec<DiffLine>,
    pub gaps: Vec<Gap>,
}

/// A folded run of unchanged lines, drawn before line `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Gap {
    pub at: usize,
    pub len: u64,
}

impl Gap {
    /// What the folded row says.
    pub fn text(&self) -> String {
        unchanged_lines(self.len)
    }
}

/// A folded row's words for `n` unchanged lines, which the diff view draws in place of its own.
pub fn unchanged_lines(n: u64) -> String {
    format!("{n} unchanged line{}", if n == 1 { "" } else { "s" })
}

impl Hunks {
    /// The first file of `patch` as the view reads it. A hunk with unchanged lines before it the patch leaves out
    /// gets a folded row: rune-kit's gap rule for a patch without its texts (a hunk's first old line, or the line
    /// after its start when it has none, past the previous hunk's end).
    fn of(patch: String) -> Hunks {
        let Some(file) = parse(&patch).into_iter().next() else { return Hunks::default() };
        let (mut lines, mut gaps) = (Vec::new(), Vec::new());
        // The old side's first line not yet in a hunk (1-based).
        let mut end: u64 = 1;
        for h in &file.hunks {
            let first = if h.old_count == 0 { u64::from(h.old_start) + 1 } else { u64::from(h.old_start.max(1)) };
            if first > end {
                gaps.push(Gap { at: lines.len(), len: first - end });
            }
            end = first + u64::from(h.old_count);
            lines.extend(h.lines.iter().map(|l| DiffLine { kind: kind(l.kind), text: l.text.clone(), old: l.old, new: l.new }));
        }
        Hunks { patch, lines, gaps }
    }

    pub fn added(&self) -> usize {
        self.lines.iter().filter(|l| l.kind == LineKind::Added).count()
    }

    pub fn removed(&self) -> usize {
        self.lines.iter().filter(|l| l.kind == LineKind::Removed).count()
    }

    /// Rows under the file's header.
    pub fn rows(&self) -> usize {
        self.lines.len() + self.gaps.len()
    }

    /// The rows the diff draws under its header, in order: each line, and each folded row before the line it precedes.
    pub fn row_list(&self) -> Vec<DiffRow> {
        let mut gaps = self.gaps.iter().enumerate().peekable();
        let mut out = Vec::with_capacity(self.rows());
        for i in 0..self.lines.len() {
            while let Some((g, _)) = gaps.next_if(|(_, g)| g.at == i) {
                out.push(DiffRow::Gap(g));
            }
            out.push(DiffRow::Line(i));
        }
        out
    }

    /// The rows' text as the diff draws them, one under another: each line, and what each folded row says.
    pub fn rows_text(&self) -> Vec<String> {
        self.row_list().into_iter().map(|r| self.row_text(r)).collect()
    }

    fn row_text(&self, row: DiffRow) -> String {
        match row {
            DiffRow::Line(i) => self.lines.get(i).map(|l| l.text.clone()).unwrap_or_default(),
            DiffRow::Gap(g) => self.gaps.get(g).map(Gap::text).unwrap_or_default(),
            DiffRow::Heading | DiffRow::More => String::new(),
        }
    }

    /// Where line `i` starts under the header, in rows: it, and the folded rows before it.
    pub fn row_of(&self, i: usize) -> usize {
        i + self.gaps.iter().filter(|g| g.at <= i).count()
    }
}

/// A row a diff part draws: a file's heading, a line or folded row of its diff, or the note on files left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffRow {
    Heading,
    Line(usize),
    Gap(usize),
    More,
}

/// Where a row of a diff part sits in its find text: the file whose diff draws it, the row, and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub file: usize,
    pub row: DiffRow,
    pub range: Range<usize>,
}

/// A diff part's find text, a line per row (each file's heading, then its rows; then the note on files left out), and
/// where each row sits in it.
pub fn placed<'a>(files: impl IntoIterator<Item = (Heading, &'a Hunks)>, more: Option<String>) -> (String, Vec<Placed>) {
    let (mut text, mut out) = (String::new(), Vec::new());
    let mut put = |file: usize, row: DiffRow, says: &str| {
        if !out.is_empty() {
            text.push('\n');
        }
        let at = text.len();
        text.push_str(says);
        out.push(Placed { file, row, range: at..text.len() });
    };
    let mut count = 0;
    for (file, (head, hunks)) in files.into_iter().enumerate() {
        put(file, DiffRow::Heading, &head.text().0);
        for row in hunks.row_list() {
            put(file, row, &hunks.row_text(row));
        }
        count = file + 1;
    }
    if let Some(m) = more {
        put(count, DiffRow::More, &m);
    }
    (text, out)
}

fn kind(k: rune_kit::diff::LineKind) -> LineKind {
    match k {
        rune_kit::diff::LineKind::Context => LineKind::Context,
        rune_kit::diff::LineKind::Added => LineKind::Added,
        rune_kit::diff::LineKind::Removed => LineKind::Removed,
    }
}

/// One edited file: where it is (when the call says) and its diff.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DiffFile {
    pub path: Option<String>,
    pub hunks: Hunks,
}

impl DiffFile {
    fn new(path: Option<&str>, old: &str, new: &str) -> DiffFile {
        let (old, new) = (whole_lines(old), whole_lines(new));
        // Context as long as the longer text keeps every unchanged line in the card.
        let context = old.lines().count().max(new.lines().count()) + 1;
        let context = u32::try_from(context).unwrap_or(u32::MAX);
        let file = FileDiff::from_texts_with_context(path.unwrap_or_default(), &old, &new, context);
        DiffFile { path: path.map(str::to_owned), hunks: Hunks::of(file.patch()) }
    }

    /// Its path and counts, the removed count only where it removed lines (a write's reads `+N` alone).
    pub fn heading(&self) -> Heading {
        let removed = Some(self.hunks.removed()).filter(|&r| r > 0);
        Heading { verb: None, path: self.path.clone().unwrap_or_default(), added: self.hunks.added(), removed }
    }

    /// Its find text (the heading, then a line per row) and where each row sits in it.
    pub fn placed(&self) -> (String, Vec<Placed>) {
        placed([(self.heading(), &self.hunks)], None)
    }
}

/// `text` with its last line ended: an edit's texts are fragments, so their missing last line break is no "No newline
/// at end of file", and a fragment ending one way and its replacement the other is no change to that line.
fn whole_lines(text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') { text.to_owned() } else { format!("{text}\n") }
}

/// The diff a file-editing call draws, or `None` for any other tool or a malformed input (it reads as JSON then).
/// Several hunks diff as one text, each hunk's old and new text a blank line from the next, as the card shows them.
pub fn edit(name: &str, input: &Value) -> Option<DiffFile> {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let replace = |old: Option<&str>, new: &str, path: &str| Some(DiffFile::new(str_of(input, path), old?, new));
    let write = |content: &str, path: &str| Some(DiffFile::new(str_of(input, path), "", s(content)?));
    match name {
        "Edit" | "Update" => replace(s("old_string"), s("new_string")?, "file_path"),
        "Write" => write("content", "file_path"),
        "edit" => replace(s("oldString"), s("newString")?, "path"),
        "write" => write("content", "path"),
        "NotebookEdit" => replace(Some(s("old_source").unwrap_or_default()), s("new_source")?, "notebook_path"),
        "MultiEdit" => multi(input.get("edits")?, "old_string", "new_string", str_of(input, "file_path")),
        "edit_file" => replace(s("Target"), s("Replacement")?, "Path"),
        "replace_file_content" => replace(s("TargetContent"), s("ReplacementContent")?, "TargetFile"),
        "write_file" => write("Content", "Path"),
        "write_to_file" => write("CodeContent", "TargetFile"),
        "multi_replace_file_content" => {
            multi(input.get("ReplacementChunks")?, "TargetContent", "ReplacementContent", str_of(input, "TargetFile"))
        }
        "apply_patch" => patch(input),
        _ => None,
    }
}

/// Codex's `apply_patch`, one file of it: the hunks Codex wrote, or the whole of a file it added or deleted.
fn patch(input: &Value) -> Option<DiffFile> {
    let path = str_of(input, "path");
    let body = input.get("unified_diff").and_then(Value::as_str)?;
    if !body.starts_with("@@") {
        return Some(match input.get("kind").and_then(Value::as_str) {
            Some("delete") => DiffFile::new(path, body, ""),
            _ => DiffFile::new(path, "", body),
        });
    }
    Some(unified(path, body))
}

/// `hunks`, a file's part of a unified diff from its first `@@` on, as the diff of the file at `path`.
fn unified(path: Option<&str>, hunks: &str) -> DiffFile {
    let name = path.unwrap_or_default().trim_start_matches('/');
    DiffFile { path: path.map(str::to_owned), hunks: Hunks::of(format!("--- a/{name}\n+++ b/{name}\n{hunks}")) }
}

/// What a waiting call would do to each file, where its permission says so: OpenCode's `files`, each with its patch.
pub fn asked(input: &Value) -> Vec<DiffFile> {
    let files = input.get("files").and_then(Value::as_array).into_iter().flatten();
    files
        .filter_map(|f| {
            let patch = str_of(f, "patch")?;
            Some(unified(Some(str_of(f, "file")?), &patch[patch.find("@@")?..]))
        })
        .collect()
}

fn multi(list: &Value, old: &str, new: &str, path: Option<&str>) -> Option<DiffFile> {
    let hunks = list.as_array().filter(|l| !l.is_empty())?;
    let mut sides: (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    for h in hunks {
        sides.0.push(h.get(old)?.as_str()?);
        sides.1.push(h.get(new)?.as_str()?);
    }
    Some(DiffFile::new(path, &sides.0.join(HUNK_GAP), &sides.1.join(HUNK_GAP)))
}

/// Between two hunks of one edit: a blank line, unchanged on both sides.
const HUNK_GAP: &str = "\n\n";

/// A diff's file header: `Updated /repo/a.md +1 −1`, `Created /repo/b.md +12`, or for an edit its path and counts.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Heading {
    pub verb: Option<&'static str>,
    pub path: String,
    pub added: usize,
    /// Left out for a created file.
    pub removed: Option<usize>,
}

/// Where a heading's coloured runs lie in its text.
pub struct HeadingRuns {
    pub verb: Option<Range<usize>>,
    pub added: Range<usize>,
    pub removed: Option<Range<usize>>,
}

impl Heading {
    /// The text drawn, and where its verb and counts lie in it.
    pub fn text(&self) -> (String, HeadingRuns) {
        let mut says = String::new();
        let verb = self.verb.map(|v| {
            says.push_str(v);
            says.push(' ');
            0..v.len()
        });
        says.push_str(&self.path);
        let at = says.len() + 1;
        says.push_str(&format!(" +{}", self.added));
        let added = at..says.len();
        let removed = self.removed.map(|r| {
            let at = says.len() + 1;
            says.push_str(&format!(" −{r}"));
            at..says.len()
        });
        (says, HeadingRuns { verb, added, removed })
    }
}

/// The files a shell command changed, as its card's changes part draws them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Changes {
    pub files: Vec<FileView>,
    /// Changed files Claude Code left out.
    pub more: u64,
}

/// One changed file: created or updated, and its hunks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileView {
    pub created: bool,
    pub path: String,
    pub hunks: Hunks,
}

impl FileView {
    pub fn heading(&self) -> Heading {
        Heading {
            verb: Some(if self.created { "Created" } else { "Updated" }),
            path: self.path.clone(),
            added: self.hunks.added(),
            removed: (!self.created).then(|| self.hunks.removed()),
        }
    }
}

pub fn changes(c: &FileChanges) -> Changes {
    Changes { files: c.files.iter().map(file_view).collect(), more: c.more }
}

/// The file's hunks as a patch (`\ No newline` notes left out).
fn file_view(f: &FileChange) -> FileView {
    let path = f.path.trim_start_matches('/');
    let old = if f.created { "/dev/null".to_owned() } else { format!("a/{path}") };
    let mut patch = format!("--- {old}\n+++ b/{path}\n");
    for h in &f.hunks {
        patch.push_str(&format!("@@ -{},{} +{},{} @@\n", h.old_start, h.old_lines, h.new_start, h.new_lines));
        for raw in h.lines.iter().filter(|l| !l.starts_with('\\')) {
            patch.push_str(raw);
            patch.push('\n');
        }
    }
    FileView { created: f.created, path: f.path.clone(), hunks: Hunks::of(patch) }
}

impl Changes {
    /// Files changed, Claude Code's left-out ones included.
    pub fn count(&self) -> u64 {
        self.files.len() as u64 + self.more
    }

    pub fn added(&self) -> usize {
        self.files.iter().map(|f| f.hunks.added()).sum()
    }

    pub fn removed(&self) -> usize {
        self.files.iter().map(|f| f.hunks.removed()).sum()
    }

    /// `…and 2 more files` when Claude Code left files out.
    pub fn more_text(&self) -> Option<String> {
        (self.more > 0).then(|| format!("…and {}", files_label(self.more).replace("file", "more file")))
    }

    /// Every line the changes part draws (each file's heading and lines, then the files left out), and where each
    /// row sits in it.
    pub fn placed(&self) -> (String, Vec<Placed>) {
        placed(self.files.iter().map(|f| (f.heading(), &f.hunks)), self.more_text())
    }
}

/// `1 file`, `3 files`.
pub fn files_label(n: u64) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}
