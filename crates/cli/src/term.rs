//! What `ccm` prints holds text from sessions, which a terminal must show and never obey. The crate's `print!` family
//! goes through here; output to a pipe or a file stays as it is.

use std::borrow::Cow;
use std::fmt::Arguments;
use std::io::IsTerminal;

use anyhow::{Context, Result};
use claude_code_manager_core::session::reader::fmt_tok;

use crate::OutArgs;

macro_rules! print {
    ($($arg:tt)*) => { $crate::term::out(::std::format_args!($($arg)*)) };
}
macro_rules! println {
    () => { $crate::term::out(::std::format_args!("\n")) };
    ($($arg:tt)*) => { $crate::term::out(::std::format_args!("{}\n", ::std::format_args!($($arg)*))) };
}
macro_rules! eprint {
    ($($arg:tt)*) => { $crate::term::err(::std::format_args!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => { $crate::term::err(::std::format_args!("{}\n", ::std::format_args!($($arg)*))) };
}

pub fn out(text: Arguments) {
    std::print!("{}", for_stdout(&text.to_string()));
}

pub fn err(text: Arguments) {
    std::eprint!("{}", shown(&text.to_string(), std::io::stderr().is_terminal()));
}

pub fn for_stdout(text: &str) -> Cow<'_, str> {
    shown(text, std::io::stdout().is_terminal())
}

fn shown(text: &str, terminal: bool) -> Cow<'_, str> {
    if terminal {
        plain(text)
    } else {
        Cow::Borrowed(text)
    }
}

/// Print `text`, or write it to the `-o` file and print what was written.
pub fn deliver(text: &str, out: &OutArgs) -> Result<()> {
    match &out.out {
        None => print!("{text}"),
        Some(path) => {
            std::fs::write(path, text).with_context(|| format!("could not write {}", path.display()))?;
            println!("wrote {} · {} · {} lines", path.display(), fmt_tok(text.chars().count()), text.lines().count());
        }
    }
    Ok(())
}

/// `text` with whole color codes and every other control character dropped. The rest of any other escape stays
/// visible: dropping up to its end would let an unfinished one hide everything printed after it.
fn plain(text: &str) -> Cow<'_, str> {
    // Direction overrides reorder what is read without being control characters.
    let control = |c: char| {
        c.is_control() && !matches!(c, '\n' | '\t')
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    if !text.contains(control) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(control) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        rest = color(rest).unwrap_or_else(|| {
            let mut chars = rest.chars();
            chars.next();
            chars.as_str()
        });
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// What follows the color code `text` starts with (`ESC [ digits ; : m`).
fn color(text: &str) -> Option<&str> {
    let body = text.strip_prefix("\x1b[")?;
    body.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ';' | ':')).strip_prefix('m')
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn a_terminal_gets_no_control_character_and_loses_no_text() {
        assert_eq!(plain("a\tb\n"), "a\tb\n");
        assert_eq!(plain("\x1b[1;31mred\x1b[0m"), "red");
        assert_eq!(plain("copy \x1b]52;c;cHJvYmU=\x07 done"), "copy ]52;c;cHJvYmU= done");
        assert_eq!(plain("open \x1b]0;title\nnext session"), "open ]0;title\nnext session");
        assert_eq!(plain("\u{9b}2Jwipe \u{9d}0;t\u{9c}\r\x08\x7f"), "2Jwipe 0;t");
        assert_eq!(plain("\x1b[\x1b[31mm\x1b"), "[m", "what is left of one code forms no other");
        assert_eq!(plain("é\x1b[31é"), "é[31é");
        assert_eq!(plain("rm \u{202e}txt.\u{2066}sh"), "rm txt.sh");
    }
}
