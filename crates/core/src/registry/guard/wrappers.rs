//! Which command a line runs past `sudo`, `env` and other programs that run another.
use super::{
    options::Valued,
    shell::MAX_DEPTH,
    words::{basename, resolve},
};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

fn assigned(word: &str) -> bool {
    word.split_once('=').is_some_and(|(k, _)| {
        !k.is_empty() && k.chars().all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
    })
}

/// The words `env -S` makes of its value, whose escapes and comments are not the shell's.
fn split_string(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let literal = match c {
            '\'' | '"' if quote.is_none() || quote == Some(c) => {
                quote = if quote.is_none() { Some(c) } else { None };
                word.get_or_insert_default();
                continue;
            }
            '#' if quote.is_none() && word.is_none() => break,
            '\\' => match (chars.next(), quote) {
                (Some('_'), None) => {
                    words.extend(word.take());
                    continue;
                }
                (Some('c'), None) | (None, _) => break,
                (Some(next), Some('\'')) if !matches!(next, '\'' | '\\') => {
                    word.get_or_insert_default().push(c);
                    next
                }
                (Some('_'), Some('"')) => ' ',
                (Some('f'), _) => '\u{c}',
                (Some('n'), _) => '\n',
                (Some('r'), _) => '\r',
                (Some('t'), _) => '\t',
                (Some('v'), _) => '\u{b}',
                (Some(next), _) => next,
            },
            _ if quote.is_none() && c.is_ascii_whitespace() => {
                words.extend(word.take());
                continue;
            }
            _ => c,
        };
        word.get_or_insert_default().push(literal);
    }
    words.extend(word);
    words
}

/// The flags of a program that runs the command after them, or `None` for any other program.
fn wrapper(name: &str) -> Option<Valued> {
    let (short, long): (_, &[_]) = match name {
        "env" => ("CPSau", &["argv0", "chdir", "split-string", "unset"]),
        "exec" => ("a", &[]),
        "nohup" | "command" | "builtin" => ("", &[]),
        "time" => ("fo", &["format", "output"]),
        "sudo" => (
            "CDRTUghprtu",
            &[
                "chdir",
                "chroot",
                "close-from",
                "command-timeout",
                "group",
                "host",
                "other-user",
                "prompt",
                "role",
                "type",
                "user",
            ],
        ),
        "xargs" => (
            "EIJLPRSadns",
            &[
                "arg-file",
                "delimiter",
                "max-args",
                "max-chars",
                "max-procs",
                "process-slot-var",
            ],
        ),
        "nice" => ("n", &["adjustment"]),
        "timeout" | "gtimeout" => ("ks", &["kill-after", "signal"]),
        "caffeinate" => ("tw", &[]),
        _ => return None,
    };
    let attached = if name == "xargs" { "eil" } else { "" };
    Some(Valued {
        short,
        attached,
        long,
    })
}

/// Where `xargs` puts what it reads, instead of at the end.
enum Place {
    /// Wherever a word holds this text.
    Within(String),
    /// At the word that is this text.
    At(String),
}

/// The command `xargs` runs on the names it reads.
fn fed(words: &[String], place: Option<&Place>, names: &[&str]) -> Vec<String> {
    let given = |word: &String| -> Vec<String> {
        match place {
            Some(Place::Within(text)) if !text.is_empty() && word.contains(text) => {
                names.iter().map(|name| word.replace(text, name)).collect()
            }
            Some(Place::At(text)) if word == text => {
                names.iter().map(|name| name.to_string()).collect()
            }
            _ => vec![word.clone()],
        }
    };
    let mut all: Vec<_> = words.iter().flat_map(given).collect();
    if place.is_none() {
        all.extend(names.iter().map(|name| name.to_string()));
    }
    all
}

/// The command `words` run past keywords, assignments and programs such as `sudo` that run another. `xargs` hands on
/// what it reads from `stdin`. Each `env -S` adds one to `depth`, and `None` means that reached the limit.
pub(super) fn unwrap<'a>(
    words: &'a [String],
    stdin: &[String],
    cwd: &mut Option<PathBuf>,
    home: &Path,
    depth: &mut usize,
) -> Option<Cow<'a, [String]>> {
    let mut words = Cow::Borrowed(words);
    let mut names: Vec<_> = stdin.iter().flat_map(|s| s.split_whitespace()).collect();
    let mut at = 0;
    'command: while let Some(word) = words.get(at) {
        if matches!(
            word.as_str(),
            "!" | "{" | "}" | "if" | "elif" | "then" | "else" | "do" | "while" | "until"
        ) || assigned(word)
        {
            at += 1;
            continue;
        }
        let name = basename(word);
        let Some(valued) = wrapper(name) else {
            break;
        };
        at += 1;
        let mut place = None;
        while let Some(word) = words
            .get(at)
            .filter(|w| w.starts_with('-') && (w.len() > 1 || name == "env"))
        {
            if name == "command" && word.contains(['v', 'V']) {
                return Some(Cow::Borrowed(&[]));
            }
            let flag = valued.read(&words[at..]);
            let next = at + flag.words;
            match (name, flag.name) {
                ("env", "S" | "split-string") => {
                    *depth += 1;
                    if *depth >= MAX_DEPTH {
                        return None;
                    }
                    // What the text holds is read as `env`'s own arguments, flags and assignments included.
                    let mut again = vec![name.to_owned()];
                    again.extend(split_string(flag.value));
                    again.extend(words.iter().skip(next).cloned());
                    words = Cow::Owned(again);
                    at = 0;
                    continue 'command;
                }
                ("env", "C" | "chdir") | ("sudo", "D" | "chdir") => {
                    *cwd = resolve(cwd.as_deref(), flag.value, home);
                }
                ("xargs", "I") => place = Some(Place::Within(flag.value.to_owned())),
                ("xargs", "i" | "replace") => {
                    let text = Some(flag.value).filter(|v| !v.is_empty());
                    place = Some(Place::Within(text.unwrap_or("{}").to_owned()));
                }
                ("xargs", "J") => place = Some(Place::At(flag.value.to_owned())),
                _ => (),
            }
            at = next;
            if word == "--" {
                break;
            }
        }
        if matches!(name, "timeout" | "gtimeout") {
            at += 1;
        }
        if name == "xargs" && at < words.len() && !names.is_empty() {
            words = Cow::Owned(fed(&words[at..], place.as_ref(), &names));
            names.clear();
            at = 0;
        }
    }
    let at = at.min(words.len());
    Some(match words {
        Cow::Borrowed(words) => Cow::Borrowed(&words[at..]),
        Cow::Owned(mut words) => Cow::Owned(words.split_off(at)),
    })
}
