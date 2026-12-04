//! The compiled copy of docs/rune-cheatsheet.md's multi-window (§3), transcript (§5, §6), Markdown (§7), DiffView (§8)
//! and tokens (§13) snippets, with the in-process tests behind each **Verified** line there. Edit both together. An
//! item only the doc quotes (an entry point, a builder no test calls) carries its own `#[expect(dead_code)]`.

mod diff;
mod markdown;
mod tokens;
mod transcript;
mod windows;
