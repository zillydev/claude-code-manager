//! `torture-formatting`: content that breaks naive layout. A huge code block, a wide GFM table, deep nesting, RTL text,
//! emoji with ZWJ sequences, a very long unbroken line, ANSI escapes, empty and whitespace-only turns, a 10k-line tool
//! output and diffs.

use ccm_domain::Provider;
use ccm_domain::backend::transcript::TurnKind;

use super::ScenarioData;
use super::build::{Book, Scene, text, thinking};
use crate::fake::script::{Beat, DriverScript, Reply};

/// Lines in the tool output and in the code block.
pub const TOOL_OUTPUT_LINES: usize = 10_000;
const CODE_LINES: usize = 3_000;

pub(super) fn torture_formatting() -> ScenarioData {
    let mut scene = Scene::new("torture-formatting");
    let mut book = Book::new(0xb01);
    book.user("Show me a huge code block.").reply(vec![text(&huge_code())]);
    book.user("Now a wide table.").reply(vec![text(&wide_table())]);
    book.user("Nest it deeply.").reply(vec![text(&deep_nesting())]);
    book.user("مرحبا! كيف حالك؟ — and שלום עולם mixed with English.").reply(vec![text(RTL)]);
    book.user("Emoji: 👩‍👩‍👧‍👦 🏳️‍🌈 🇯🇵 👍🏽 🧑🏻‍💻").reply(vec![text("Family 👩‍👩‍👧‍👦, flag 🏳️‍🌈, skin tones 👍🏻👍🏼👍🏽👍🏾👍🏿, keycap 1️⃣.")]);
    book.user(&"x".repeat(20_000)).reply(vec![text(&format!("A long unbroken token: {}", "a".repeat(12_000)))]);
    book.user("").reply(vec![text("(That prompt was empty.)")]);
    book.user("   \n\t  \n").reply(vec![text(" ")]);
    let ansi = book.tool("Bash", r#"{"command":"cargo build --color=always"}"#, ANSI, false);
    book.user("Build it with colors.").reply(vec![ansi, text("Built.")]);
    let lines: Vec<String> = (1..=TOOL_OUTPUT_LINES).map(|n| format!("{n:>5}: line of output number {n}")).collect();
    let big = book.tool("Bash", r#"{"command":"seq 10000"}"#, &lines.join("\n"), false);
    book.user("Print ten thousand lines.").reply(vec![big]);
    let edit = r#"{"file_path":"/fake/code/src/lib.rs","old_string":"let x = 1;","new_string":"let x = 2;"}"#;
    let diff = book.tool("Edit", edit, DIFF, false);
    book.user("Show a diff.").reply(vec![thinking("Edit the constant."), diff, text(&format!("```diff\n{DIFF}\n```"))]);
    book.push(TurnKind::Bash { command: "printf '\\e[31mred\\e[0m'".into(), output: Some("\u{1b}[31mred\u{1b}[0m".into()) });
    book.user("Thanks.").reply(vec![text("")]);
    let id = scene.session(0xb01, Provider::Claude, "Torture the renderer", "core", book.turns());
    let reply = Reply::new(vec![Beat::text(&wide_table()), Beat::text(RTL)]);
    scene.script(&id, DriverScript::claude(vec![reply]));
    scene.finish()
}

fn huge_code() -> String {
    let body: Vec<String> = (0..CODE_LINES).map(|n| format!("    let value_{n} = compute({n}, \"{}\");", "z".repeat(n % 90))).collect();
    format!("```rust\nfn huge() {{\n{}\n}}\n```", body.join("\n"))
}

fn wide_table() -> String {
    let columns = 40;
    let header: Vec<String> = (0..columns).map(|c| format!("Column {c}")).collect();
    let rule = vec!["---"; columns];
    let rows: Vec<String> =
        (0..12).map(|r| format!("| {} |", (0..columns).map(|c| format!("r{r}c{c}")).collect::<Vec<_>>().join(" | "))).collect();
    format!("| {} |\n| {} |\n{}", header.join(" | "), rule.join(" | "), rows.join("\n"))
}

fn deep_nesting() -> String {
    let mut out = String::new();
    for depth in 0..30 {
        out.push_str(&format!("{}- level {depth}\n", "  ".repeat(depth)));
    }
    for depth in 1..=12 {
        out.push_str(&format!("{} quoted at depth {depth}\n", ">".repeat(depth)));
    }
    out
}

const RTL: &str = "العربية تُكتب من اليمين إلى اليسار، وكذلك עברית. Mixed: the file \u{202b}ملف.txt\u{202c} is 12 KB.";

const ANSI: &str = "\u{1b}[1m\u{1b}[32m   Compiling\u{1b}[0m ccm-core v0.0.1\n\u{1b}[1m\u{1b}[33mwarning\u{1b}[0m: unused variable\n\
\u{1b}[1m\u{1b}[32m    Finished\u{1b}[0m dev profile in 4.2s";

const DIFF: &str = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let x = 1;\n+    let x = 2;\n }";
