//! What a word of a command stands for.
use super::reach::OPEN;
use std::path::{Path, PathBuf};

/// The words the first `{a,b}` group stands for.
fn expand(word: &str) -> Option<Vec<String>> {
    word.match_indices('{').find_map(|(start, _)| {
        let mut depth = 0;
        let mut cuts = vec![start];
        for (at, c) in word[start..].char_indices().map(|(i, c)| (start + i, c)) {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                ',' if depth == 1 => cuts.push(at),
                _ => (),
            }
            if depth == 0 {
                cuts.push(at);
                let parts = cuts.windows(2).map(|w| &word[w[0] + 1..w[1]]);
                let (before, after) = (&word[..start], &word[at + 1..]);
                return (cuts.len() > 2)
                    .then(|| parts.map(|p| format!("{before}{p}{after}")).collect());
            }
        }
        None
    })
}

/// The words a word with `{a,b}` groups stands for in order, up to a bound no command a person types reaches.
pub(super) fn alternatives(word: &str) -> Vec<String> {
    let mut words = vec![word.to_owned()];
    let mut at = 0;
    while at < words.len() && words.len() < 256 {
        match expand(&words[at]) {
            Some(more) => drop(words.splice(at..=at, more)),
            None => at += 1,
        }
    }
    words
}

enum Token {
    Any,
    One,
    Exact(char),
    Set(bool, Vec<(char, char)>),
}

fn tokens(glob: &str) -> Vec<Token> {
    let chars: Vec<_> = glob.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        at += 1;
        found.push(match c {
            '*' if matches!(found.last(), Some(Token::Any)) => continue,
            '*' => Token::Any,
            '?' => Token::One,
            '[' => {
                let not = matches!(chars.get(at), Some('!' | '^'));
                let first = at + usize::from(not);
                // A `]` right after the opening stands for itself.
                let Some(end) = (first + 1..chars.len()).find(|i| chars[*i] == ']') else {
                    found.push(Token::Exact(c));
                    continue;
                };
                let mut ranges = Vec::new();
                let mut i = first;
                while i < end {
                    if i + 2 < end && chars[i + 1] == '-' {
                        ranges.push((chars[i], chars[i + 2]));
                        i += 3;
                    } else {
                        ranges.push((chars[i], chars[i]));
                        i += 1;
                    }
                }
                at = end + 1;
                Token::Set(not, ranges)
            }
            c => Token::Exact(c),
        });
    }
    found
}

/// Whether a shell glob matches a name.
pub(super) fn matches(glob: &str, name: &str) -> bool {
    let (glob, name) = (tokens(glob), name.chars().collect::<Vec<_>>());
    let (mut g, mut n) = (0, 0);
    // Only the last `*` can need more characters, which keeps this from trying every split.
    let mut star = None;
    while n < name.len() {
        let one = match glob.get(g) {
            Some(Token::Any) => {
                star = Some((g, n));
                g += 1;
                continue;
            }
            Some(Token::One) => true,
            Some(Token::Exact(c)) => *c == name[n],
            Some(Token::Set(not, ranges)) => {
                ranges.iter().any(|(a, b)| (*a..=*b).contains(&name[n])) != *not
            }
            None => false,
        };
        if one {
            g += 1;
            n += 1;
        } else if let Some((at, taken)) = star {
            star = Some((at, taken + 1));
            g = at + 1;
            n = taken + 1;
        } else {
            return false;
        }
    }
    glob[g..].iter().all(|t| matches!(t, Token::Any))
}

pub(super) fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// The path a word names when it starts at the home folder.
pub(super) fn from_home(word: &str, home: &Path) -> Option<PathBuf> {
    let (first, rest) = word.split_once('/').unwrap_or((word, ""));
    matches!(first, "~" | "$HOME" | "${HOME}").then(|| home.join(rest.trim_start_matches('/')))
}

pub(super) fn resolve(cwd: Option<&Path>, word: &str, home: &Path) -> Option<PathBuf> {
    let path = if let Some(path) = from_home(word, home) {
        path
    } else {
        if word.is_empty() || word.starts_with('~') || word == "-" {
            return None;
        }
        PathBuf::from(word)
    };
    if path
        .to_string_lossy()
        .contains(['$', '`', '*', '?', '[', '{'])
    {
        return None;
    }
    if path.is_absolute() || word.starts_with(OPEN) {
        Some(path)
    } else {
        Some(cwd?.join(path))
    }
}

pub(super) fn option<'a>(args: &'a [String], names: &[&str]) -> Option<(&'a str, usize)> {
    let word = args.first()?;
    for name in names {
        if word == name {
            return Some((args.get(1).map_or("", String::as_str), 2));
        }
        if let Some(value) = word.strip_prefix(name) {
            if let Some(target) = value.strip_prefix('=') {
                return Some((target, 1));
            }
            if name.len() == 2 {
                return Some((value, 1));
            }
        }
    }
    None
}
