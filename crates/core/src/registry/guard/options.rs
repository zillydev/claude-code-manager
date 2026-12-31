//! Command-line flags as `getopt_long` reads them.

/// The flags of a program that come with a value.
#[derive(Default)]
pub(super) struct Valued {
    /// Letters whose value is the rest of the word, or the next word when nothing is left.
    pub short: &'static str,
    /// Letters whose value is only ever the rest of the word.
    pub attached: &'static str,
    /// Names whose value is the next word unless `=` gives it.
    pub long: &'static [&'static str],
}

pub(super) struct Flag<'a> {
    /// The letter or name without dashes. Empty when a cluster holds no flag with a value.
    pub name: &'a str,
    pub value: &'a str,
    /// How many words the flag and its value are.
    pub words: usize,
}

impl Valued {
    /// Reads the flag or cluster of flags that `args` starts with.
    pub fn read<'a>(&self, args: &'a [String]) -> Flag<'a> {
        let word = args.first().map_or("", String::as_str);
        let next = args.get(1).map_or("", String::as_str);
        let flag = |name, value, words| Flag { name, value, words };
        if let Some(long) = word.strip_prefix("--") {
            let (typed, value) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (long, None),
            };
            // Any unambiguous start of a name stands for it.
            let full = self.long.iter().find(|name| name.starts_with(typed));
            return match (full.filter(|_| !typed.is_empty()), value) {
                (Some(name), None) => flag(name, next, 2),
                (Some(name), Some(value)) => flag(name, value, 1),
                (None, value) => flag(typed, value.unwrap_or_default(), 1),
            };
        }
        for (at, letter) in word.char_indices().skip(1) {
            let (name, rest) = word[at..].split_at(letter.len_utf8());
            if self.short.contains(letter) && rest.is_empty() {
                return flag(name, next, 2);
            }
            if self.short.contains(letter) || self.attached.contains(letter) {
                return flag(name, rest, 1);
            }
        }
        flag("", "", 1)
    }

    /// The flags before the first operand, and every word from there on, for a program that reads no flag after it.
    pub fn leading<'a>(&self, mut args: &'a [String]) -> (Vec<Flag<'a>>, Vec<&'a str>) {
        let mut flags = Vec::new();
        while let Some(word) = args.first().filter(|w| w.starts_with('-') && w.len() > 1) {
            if word == "--" {
                args = &args[1..];
                break;
            }
            let flag = self.read(args);
            args = args.get(flag.words..).unwrap_or_default();
            flags.push(flag);
        }
        (flags, args.iter().map(String::as_str).collect())
    }

    /// Every flag, and the words that are neither a flag nor its value.
    pub fn split<'a>(&self, mut args: &'a [String]) -> (Vec<Flag<'a>>, Vec<&'a str>) {
        let (mut flags, mut operands) = (Vec::new(), Vec::new());
        while let Some((word, after)) = args.split_first() {
            if word == "--" {
                operands.extend(after.iter().map(String::as_str));
                break;
            }
            if word.starts_with('-') && word.len() > 1 {
                let flag = self.read(args);
                args = args.get(flag.words..).unwrap_or_default();
                flags.push(flag);
            } else {
                args = after;
                operands.push(word.as_str());
            }
        }
        (flags, operands)
    }
}
