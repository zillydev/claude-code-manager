//! The torture scenario's content: generators for blocks that break naive layout, and the fixed hard strings.

use serde_json::json;

/// Lines in the huge code block.
const CODE_LINES: usize = 3_000;

pub(super) fn huge_code() -> String {
    let body: Vec<String> = (0..CODE_LINES).map(|n| format!("    let value_{n} = compute({n}, \"{}\");", "z".repeat(n % 90))).collect();
    format!("```rust\nfn huge() {{\n{}\n}}\n```", body.join("\n"))
}

/// A `columns` × `rows` GFM table of short cells.
pub(super) fn wide_table(columns: usize, rows: usize) -> String {
    let header: Vec<String> = (0..columns).map(|c| format!("Column {c}")).collect();
    let rule = vec!["---"; columns];
    let rows: Vec<String> =
        (0..rows).map(|r| format!("| {} |", (0..columns).map(|c| format!("r{r}c{c}")).collect::<Vec<_>>().join(" | "))).collect();
    format!("| {} |\n| {} |\n{}", header.join(" | "), rule.join(" | "), rows.join("\n"))
}

/// A table wide by its cells: aligned columns of long sentences, inline code and an unbroken path.
pub(super) fn wide_cells_table() -> String {
    let rule = ["---", ":---", ":---:", "---:", "---", "---", "---", "---", "---", "---", "---", "---"];
    let header: Vec<String> = (0..rule.len()).map(|c| format!("A rather long heading number {c}")).collect();
    let cell = |r: usize, c: usize| match c % 4 {
        0 => format!("row {r}: a sentence long enough to wrap inside a narrow column of a wide table"),
        1 => format!("`code_span_{r}_{c}_that_does_not_break`"),
        2 => format!("/fake/code/{}/file_{r}.rs", "deeply/nested/directory".repeat(3)),
        _ => format!("**bold {r}** and _italic {c}_ and a [link](https://example.com/{r}/{c})"),
    };
    let rows: Vec<String> =
        (0..8).map(|r| format!("| {} |", (0..rule.len()).map(|c| cell(r, c)).collect::<Vec<_>>().join(" | "))).collect();
    format!("| {} |\n| {} |\n{}", header.join(" | "), rule.join(" | "), rows.join("\n"))
}

/// A 30-level list, then a 12-level blockquote.
pub(super) fn deep_nesting() -> String {
    let mut out = String::new();
    for depth in 0..30 {
        out.push_str(&format!("{}- level {depth}\n", "  ".repeat(depth)));
    }
    for depth in 1..=12 {
        out.push_str(&format!("{} quoted at depth {depth}\n", ">".repeat(depth)));
    }
    out
}

/// Quotes inside lists inside quotes, `depth` deep: an ordered, task or bullet item at each level, every other item
/// holding a quote that holds the next list (the item's content indent, then `> `), and a fenced block at the bottom.
/// Each line starts with the prefix its parents' containers set, so CommonMark nests every level. The tasks are open:
/// a ticked one this deep trips Rune's strict paint keep (`docs/rune-cheatsheet.md` §14; pinned in ccm-ui's strict gate).
pub(super) fn nested_mix(depth: usize) -> String {
    let mut out = String::new();
    let mut prefix = String::from("> ");
    for d in 0..depth {
        let (marker, item) = match d % 3 {
            0 => ("1. ", format!("ordered item at depth {d}")),
            1 => ("- ", format!("[ ] task at depth {d}")),
            _ => ("* ", format!("bullet at depth {d} with `inline code` and a [link](https://example.com/{d})")),
        };
        out.push_str(&format!("{prefix}{marker}{item}\n"));
        prefix.push_str(&" ".repeat(marker.len()));
        if d % 2 == 0 {
            prefix.push_str("> ");
        }
    }
    let blank = prefix.trim_end();
    out.push_str(&format!("{blank}\n{prefix}```rust\n{prefix}let deepest = true;\n{prefix}```\n"));
    out
}

/// A quote of `paras` wrapping paragraphs with a quote of as many inside it, then as many again: taller than any view,
/// so a reader part way in sits inside both quotes with every paragraph above them rewrapping on a width change.
pub(super) fn long_quote(paras: usize) -> String {
    let para = |depth: &str, n: usize| format!("{depth}Paragraph {n} of the passage, {WRAPS} and then some more.\n{depth}\n");
    let mut out = String::new();
    for n in 0..paras {
        out.push_str(&para("> ", n));
    }
    for n in paras..2 * paras {
        out.push_str(&para("> > ", n));
    }
    for n in 2 * paras..3 * paras {
        out.push_str(&para("> ", n));
    }
    out
}

/// What each paragraph of the long quote says after its number: enough to wrap at every width.
const WRAPS: &str = "saying enough to wrap onto a second line at every window width, so a narrower column reflows it";

/// A URL of about `len` characters with no break opportunity.
pub(super) fn long_url(len: usize) -> String {
    let path: String = "abcdefghij0123456789".chars().cycle().take(len).collect();
    format!("https://example.com/{path}?token={}", "Z".repeat(len / 4))
}

/// Text and a link around unbroken URLs, bare and in Markdown.
pub(super) fn long_urls() -> String {
    let (a, b) = (long_url(400), long_url(1_200));
    format!("A bare one: {a}\n\nA [linked one]({b}) and the same bare: {b}\n\n`{a}`")
}

/// An `Edit` input changing every one of `lines` lines.
pub(super) fn huge_edit(lines: usize) -> String {
    let old: Vec<String> = (0..lines).map(|n| format!("    let value_{n} = {n};")).collect();
    let new: Vec<String> = (0..lines).map(|n| format!("    let value_{n} = {n} + offset;")).collect();
    json!({ "file_path": "/fake/code/core/src/values.rs", "old_string": old.join("\n"), "new_string": new.join("\n") }).to_string()
}

/// An `Edit` input of a few lines with words changed inside them.
pub(super) fn small_edit(step: u32) -> String {
    let old = format!("fn step_{step}(x: u32) -> u32 {{\n    let y = x * 2;\n    y + 1\n}}");
    let new = format!("fn step_{step}(x: u64) -> u64 {{\n    let y = x * 3;\n    y + {step}\n}}");
    json!({ "file_path": format!("/fake/code/core/src/step_{}.rs", step % 50), "old_string": old, "new_string": new }).to_string()
}

pub(super) const RTL: &str = "العربية تُكتب من اليمين إلى اليسار، وكذلك עברית. Mixed: the file \u{202b}ملف.txt\u{202c} is 12 KB.";

pub(super) const ARABIC_PROMPT: &str = "هل يمكنك أن تشرح لماذا يفشل الاختبار عند تشغيله على الخادم ولكن ينجح على جهازي؟";

pub(super) const HEBREW_PROMPT: &str = "תוכל להסביר למה הבדיקה נכשלת בשרת אבל עוברת אצלי במחשב? צירפתי את הלוג המלא.";

pub(super) const ANSI: &str = "\u{1b}[1m\u{1b}[32m   Compiling\u{1b}[0m ccm-core v0.0.1\n\u{1b}[1m\u{1b}[33mwarning\u{1b}[0m: unused variable\n\
\u{1b}[1m\u{1b}[32m    Finished\u{1b}[0m dev profile in 4.2s";

pub(super) const DIFF: &str = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let x = 1;\n+    let x = 2;\n }";

/// Markdown with headings, links, a table, a task list, emphasis and a fenced block.
pub(super) fn rich_markdown(step: u32) -> String {
    format!(
        "## Step {step}\n\nSee [the docs](https://example.com/docs/{step}) and `core/src/step_{step}.rs`.\n\n\
         | check | result |\n|---|:---:|\n| lint | ok |\n| test | **ok** |\n\n- [x] read\n- [ ] write\n\n\
         ```ts\nexport const step = {step};\n```"
    )
}
