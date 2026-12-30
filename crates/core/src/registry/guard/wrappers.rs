//! Which command a line runs past `sudo`, `env` and other programs that run another.
use super::{
    lexer::scan,
    shell::{basename, option, resolve},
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

/// Whether a flag, alone or as the last of a cluster such as `-nu`, takes the next word as its value.
fn takes_next(flag: &str, values: &[&str]) -> bool {
    let valued = |c: char| {
        values
            .iter()
            .any(|v| v.strip_prefix('-').is_some_and(|v| v.chars().eq([c])))
    };
    values.contains(&flag)
        || !flag.starts_with("--") && flag.find(valued).is_some_and(|at| at + 1 == flag.len())
}

/// The words `env -S` makes of its value, and those after it, when `args` starts with that flag.
fn split_string(args: &[String]) -> Option<Vec<String>> {
    let (text, n) = option(args, &["--split-string"]).or_else(|| {
        let valueless = args
            .first()?
            .strip_prefix('-')?
            .trim_start_matches(['i', '0', 'v']);
        match valueless.strip_prefix('S')? {
            "" => Some((args.get(1)?.as_str(), 2)),
            text => Some((text, 1)),
        }
    })?;
    let (parts, _) = scan(text)?;
    let words = parts.into_iter().flat_map(|part| part.words);
    Some(words.chain(args.iter().skip(n).cloned()).collect())
}

/// The command `words` run past keywords, assignments and programs such as `sudo` that run another.
pub(super) fn unwrap<'a>(
    mut words: &'a [String],
    cwd: &mut Option<PathBuf>,
    home: &Path,
) -> Cow<'a, [String]> {
    while let Some(word) = words.first() {
        if matches!(
            word.as_str(),
            "!" | "{" | "}" | "if" | "elif" | "then" | "else" | "do" | "while" | "until"
        ) || assigned(word)
        {
            words = &words[1..];
            continue;
        }
        let name = basename(word);
        let values: &[&str] = match name {
            "env" => &["-u", "--unset", "-P"],
            "exec" => &["-a"],
            "nohup" | "command" | "builtin" => &[],
            "time" => &["-f", "-o", "--format", "--output"],
            "sudo" => &[
                "-u",
                "--user",
                "-g",
                "--group",
                "-C",
                "--close-from",
                "-h",
                "--host",
                "-p",
                "--prompt",
                "-R",
                "--chroot",
                "-r",
                "--role",
                "-t",
                "--type",
                "-U",
                "--other-user",
                "-T",
                "--command-timeout",
            ],
            "xargs" => &[
                "-I", "-J", "-n", "-P", "-L", "-R", "-S", "-d", "-E", "-s", "-a",
            ],
            "nice" => &["-n", "--adjustment"],
            "timeout" | "gtimeout" => &["-k", "-s", "--signal", "--kill-after"],
            "caffeinate" => &["-t", "-w"],
            _ => break,
        };
        words = &words[1..];
        while let Some(flag) = words.first().filter(|s| s.starts_with('-') && s.len() > 1) {
            if name == "command" && flag.contains(['v', 'V']) {
                return Cow::Borrowed(&[]);
            }
            if let Some(split) = (name == "env").then(|| split_string(words)).flatten() {
                // What the text holds is read as `env`'s own arguments, flags and assignments included.
                let again = [vec![name.to_owned()], split].concat();
                return Cow::Owned(unwrap(&again, cwd, home).into_owned());
            }
            let dirs: &[&str] = match name {
                "env" => &["-C", "--chdir"],
                "sudo" => &["-D", "--chdir"],
                _ => &[],
            };
            let consumed = if let Some((value, n)) = option(words, dirs) {
                *cwd = resolve(cwd.as_deref(), value, home);
                n
            } else {
                1 + usize::from(takes_next(flag, values))
            };
            words = words.get(consumed..).unwrap_or_default();
            if flag == "--" {
                break;
            }
        }
        if matches!(name, "timeout" | "gtimeout") {
            words = words.get(1..).unwrap_or_default();
        }
    }
    Cow::Borrowed(words)
}
