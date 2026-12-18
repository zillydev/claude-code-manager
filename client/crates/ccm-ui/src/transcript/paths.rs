//! File paths in a reply: which inline code names a file, so it draws as a link the reader can open (no spaces, not a
//! URL, and either a path like `src/lib.rs` or `~/notes.md`, or a file name with an extension like `Cargo.toml`), and
//! where a pressed link points: a web link opens in the browser, anything else is a file in the session's folder.

use std::path::PathBuf;

pub use ccm_core::shots::{is_path, unescape};

use crate::list::paths::expand;

/// Schemes the browser opens.
const WEB: [&str; 3] = ["http://", "https://", "mailto:"];
/// Schemes whose whole rest can read as a line number (`tel:5551234` beside `Makefile:12`).
const NUMBERED: [&str; 4] = ["tel", "sms", "fax", "callto"];

/// Where a pressed link goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Web(String),
    File(PathBuf),
}

/// `dest` as a web link (its scheme in any case), or as a file: `file://` on this machine and percent escapes undone,
/// a `#L12` anchor or a `:12[:3]`/`:12-20` line suffix dropped, `~` expanded against `home`, and a relative path joined
/// to `cwd`. `None` for another scheme (`tel:`, `data:`, `ccm://`), another host's `file://`, or a relative or `~` path
/// with no folder to resolve it in.
pub fn target(dest: &str, cwd: Option<&str>, home: Option<&str>) -> Option<Target> {
    let dest = dest.trim();
    if let Some((scheme, rest)) = WEB.iter().find_map(|&scheme| Some((scheme, strip_scheme(dest, scheme)?))) {
        return Some(Target::Web(format!("{scheme}{rest}")));
    }
    if other_scheme(dest) {
        return None;
    }
    // A line or anchor comes off before decoding, so an escaped `%23` or `%3A` stays part of the file's name.
    let local = match strip_scheme(dest, "file://") {
        Some(rest) => unescape(without_lines(local_file(rest)?)),
        None if dest.contains("://") => return None,
        None => without_lines(dest).to_owned(),
    };
    let path = expand(&local, home);
    if path.is_empty() || path.starts_with('~') {
        return None;
    }
    if path.starts_with('/') {
        return Some(Target::File(PathBuf::from(path)));
    }
    let cwd = cwd.map(str::trim).filter(|c| c.starts_with('/'))?;
    Some(Target::File(PathBuf::from(cwd).join(path.trim_start_matches("./"))))
}

/// The first line a file link names: its `#L12` anchor or its `:12`, `:12:3` or `:12-20` suffix.
pub fn line_in(dest: &str) -> Option<u32> {
    let digits = |s: &str| s.split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok());
    if let Some((_, anchor)) = dest.trim().split_once('#') {
        return digits(anchor.strip_prefix('L')?);
    }
    let dest = dest.trim();
    digits(dest.get(without_lines(dest).len()..)?.strip_prefix(':')?)
}

/// `dest` after `scheme`, matched in any case as a browser does.
fn strip_scheme<'a>(dest: &'a str, scheme: &str) -> Option<&'a str> {
    let head = dest.get(..scheme.len())?;
    head.eq_ignore_ascii_case(scheme).then(|| &dest[scheme.len()..])
}

/// A `file://` URL's path when its host is this machine: none, or `localhost`.
fn local_file(rest: &str) -> Option<&str> {
    if rest.starts_with('/') {
        return Some(rest);
    }
    strip_scheme(rest, "localhost").filter(|path| path.is_empty() || path.starts_with('/'))
}

/// `dest` starts `scheme:` (two letters or more, so a drive letter is not one) and is not a file named like one with a
/// line suffix (`Makefile:12`).
fn other_scheme(dest: &str) -> bool {
    let Some((scheme, rest)) = dest.split_once(':') else { return false };
    if scheme.eq_ignore_ascii_case("file") || scheme.len() < 2 || !scheme.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    !is_line(rest) || NUMBERED.contains(&scheme.to_ascii_lowercase().as_str())
}

fn is_line(tail: &str) -> bool {
    !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit() || c == '-')
}

/// `path` without a `#L…` anchor or a trailing `:line`, `:line:column` or `:from-to`.
fn without_lines(path: &str) -> &str {
    let path = path.split_once('#').map_or(path, |(p, _)| p);
    let mut end = path;
    for _ in 0..2 {
        match end.rsplit_once(':') {
            Some((head, tail)) if is_line(tail) => end = head,
            _ => break,
        }
    }
    end
}
