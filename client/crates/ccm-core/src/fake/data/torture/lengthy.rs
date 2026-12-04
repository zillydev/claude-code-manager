//! `torture-formatting`'s second session: two thousand turns cycling through the hard content at sizes a list of that
//! length can hold (RTL prompts, nested quotes and lists, wide tables, long URLs, ANSI output, diffs, `!` stderr).

use ccm_domain::backend::transcript::{Block, TurnKind};

use super::super::build::{Book, text, thinking};
use super::super::long::grow;
use super::text::{ANSI, ARABIC_PROMPT, HEBREW_PROMPT, RTL, long_url, nested_mix, rich_markdown, small_edit, wide_table};

/// The session's length.
pub const LENGTHY_TURNS: usize = 2_000;

/// Starts twice its length early, so it ends before "Torture the renderer" starts and that one stays the newest row.
pub(super) fn lengthy(ns: u32) -> Book {
    let mut book = Book::new(ns).rewound(2 * LENGTHY_TURNS);
    grow(&mut book, LENGTHY_TURNS, |book, step| {
        let (prompt, reply): (String, Vec<Block>) = match step % 8 {
            0 => (ARABIC_PROMPT.to_owned(), vec![text(&nested_mix(6))]),
            1 => (HEBREW_PROMPT.to_owned(), vec![text(&wide_table(20, 3))]),
            2 => (format!("Open {}", long_url(300)), vec![text(&format!("Fetched {}.", long_url(600)))]),
            3 => {
                let build = book.tool("Bash", r#"{"command":"cargo build --color=always"}"#, ANSI, (step / 8).is_multiple_of(3));
                ("Build it 👩‍👩‍👧‍👦 🏳️‍🌈".to_owned(), vec![build, text(RTL)])
            }
            4 => {
                let edit = book.tool("Edit", &small_edit(step), "The file has been updated.", false);
                (format!("Edit step {step}."), vec![thinking("Widen the types."), edit, text("Widened.")])
            }
            5 => (format!("Plan step {step}."), vec![text(&nested_mix(10))]),
            6 => (format!("Summarize step {step}."), vec![thinking(""), text(&rich_markdown(step))]),
            _ => {
                let stderr = Some(format!("ls: step_{step}: No such file or directory"));
                book.push(TurnKind::Bash { command: format!("ls step_{step}"), output: None, stderr });
                (format!("Step {step} again."), vec![text(&"x".repeat(2_000))])
            }
        };
        book.user(&prompt).reply(reply);
    });
    book
}
