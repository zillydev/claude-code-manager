//! `torture-formatting`: content that breaks naive layout. A huge code block, wide GFM tables, deep nesting of quotes
//! and lists, a quoted passage taller than the view, RTL prompts and text, emoji with ZWJ sequences, very long unbroken
//! lines and URLs, ANSI escapes, empty and whitespace-only turns, a 10k-line tool output, a 2k-line diff, and a second
//! session of 2,000 turns of it.

mod lengthy;
mod text;

use ccm_domain::Provider;
use ccm_domain::backend::transcript::TurnKind;

use super::ScenarioData;
use super::build::{Book, Scene, text as reply_text, thinking};
use crate::fake::script::{Beat, DriverScript, Reply};
use text::{
    ANSI, ARABIC_PROMPT, DIFF, HEBREW_PROMPT, RTL, deep_nesting, huge_code, huge_edit, long_quote, long_url, long_urls, nested_mix,
    wide_cells_table, wide_table,
};

/// Lines in the tool output.
pub const TOOL_OUTPUT_LINES: usize = 10_000;
/// Paragraphs in each third of the long quote.
const QUOTED_PARAS: usize = 12;
/// Lines the huge `Edit` changes.
pub const HUGE_DIFF_LINES: usize = 2_000;

pub(super) fn torture_formatting() -> ScenarioData {
    let mut scene = Scene::new("torture-formatting");
    let mut book = Book::new(0xb01);
    book.user("Show me a huge code block.").reply(vec![reply_text(&huge_code())]);
    book.user("Now a wide table.").reply(vec![reply_text(&wide_table(40, 12))]);
    book.user("And one wide by its cells.").reply(vec![reply_text(&wide_cells_table())]);
    book.user("Nest it deeply.").reply(vec![reply_text(&deep_nesting())]);
    book.user("Mix quotes and lists.").reply(vec![reply_text(&nested_mix(24))]);
    book.user("Quote a long passage.").reply(vec![reply_text(&long_quote(QUOTED_PARAS))]);
    book.user("مرحبا! كيف حالك؟ — and שלום עולם mixed with English.").reply(vec![reply_text(RTL)]);
    book.user(ARABIC_PROMPT).reply(vec![reply_text("سأتحقق من إعدادات الخادم أولاً.")]);
    book.user(HEBREW_PROMPT).reply(vec![reply_text("אבדוק קודם את הגדרות השרת.")]);
    book.user("Emoji: 👩‍👩‍👧‍👦 🏳️‍🌈 🇯🇵 👍🏽 🧑🏻‍💻").reply(vec![reply_text("Family 👩‍👩‍👧‍👦, flag 🏳️‍🌈, skin tones 👍🏻👍🏼👍🏽👍🏾👍🏿, keycap 1️⃣.")]);
    book.user(&"x".repeat(20_000)).reply(vec![reply_text(&format!("A long unbroken token: {}", "a".repeat(12_000)))]);
    book.user(&format!("Why does {} 404?", long_url(500))).reply(vec![reply_text(&long_urls())]);
    book.user("").reply(vec![reply_text("(That prompt was empty.)")]);
    book.user("   \n\t  \n").reply(vec![reply_text(" ")]);
    let ansi = book.tool("Bash", r#"{"command":"cargo build --color=always"}"#, ANSI, false);
    book.user("Build it with colors.").reply(vec![ansi, reply_text("Built.")]);
    let lines: Vec<String> = (1..=TOOL_OUTPUT_LINES).map(|n| format!("{n:>5}: line of output number {n}")).collect();
    let big = book.tool("Bash", r#"{"command":"seq 10000"}"#, &lines.join("\n"), false);
    book.user("Print ten thousand lines.").reply(vec![big]);
    let edit = r#"{"file_path":"/fake/code/src/lib.rs","old_string":"let x = 1;","new_string":"let x = 2;"}"#;
    let diff = book.tool("Edit", edit, DIFF, false);
    book.user("Show a diff.").reply(vec![thinking("Edit the constant."), diff, reply_text(&format!("```diff\n{DIFF}\n```"))]);
    let huge = book.tool("Edit", &huge_edit(HUGE_DIFF_LINES), "The file /fake/code/core/src/values.rs has been updated.", false);
    book.user("Offset every value.").reply(vec![huge, reply_text("Offset all 2,000 values.")]);
    book.push(TurnKind::Bash { command: "printf '\\e[31mred\\e[0m'".into(), output: Some("\u{1b}[31mred\u{1b}[0m".into()), stderr: None });
    book.user("Thanks.").reply(vec![reply_text("")]);
    let id = scene.session(0xb01, Provider::Claude, "Torture the renderer", "core", book.turns());
    let reply = Reply::new(vec![Beat::text(&wide_table(40, 12)), Beat::text(RTL)]);
    scene.script(&id, DriverScript::claude(vec![reply]));
    scene.session(0xb02, Provider::Claude, "Torture at length", "core", lengthy::lengthy(0xb02).turns());
    scene.finish()
}
