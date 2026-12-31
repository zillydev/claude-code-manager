//! Shell variables that hold a path `find` came to. Any other variable is left as it is written.
use super::reach::marked;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Vars {
    names: BTreeMap<String, String>,
    /// The last argument when `find` or `xargs` put paths there, and its position: more of them may follow it.
    last: Option<(usize, String)>,
}

/// The variable text after a `$` starts with, and what follows it.
fn name(text: &str) -> (&str, &str) {
    if let Some((inner, after)) = text.strip_prefix('{').and_then(|t| t.split_once('}')) {
        // `${f%.txt}` still names a path beside the one `f` holds.
        return (name(inner).0, after);
    }
    let end = if text.starts_with(|c: char| c.is_ascii_digit() || "@*".contains(c)) {
        1
    } else {
        text.find(|c: char| c != '_' && !c.is_ascii_alphanumeric())
            .unwrap_or(text.len())
    };
    text.split_at(end)
}

impl Vars {
    /// The parameters of `sh -c`, `$0` first.
    pub fn of(args: &[String]) -> Self {
        let mut vars = Self::default();
        for (at, word) in args.iter().enumerate() {
            vars.set(&at.to_string(), word);
        }
        if let Some(word) = args.iter().skip(1).find(|w| marked(w)) {
            vars.set("@", word);
            vars.set("*", word);
        }
        let last = args.last().filter(|w| marked(w));
        vars.last = last.map(|w| (args.len(), w.clone()));
        vars
    }

    pub fn set(&mut self, name: &str, value: &str) {
        if marked(value) {
            self.names.insert(name.to_owned(), value.to_owned());
        } else {
            self.names.remove(name);
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        let more = || {
            let (from, word) = self.last.as_ref()?;
            (name.parse::<usize>().ok()? >= *from).then_some(word)
        };
        self.names.get(name).or_else(more).map(String::as_str)
    }

    pub fn expand(&self, word: &str) -> String {
        let mut out = String::new();
        let mut rest = word;
        while let Some((before, after)) = rest.split_once('$') {
            let (name, tail) = name(after);
            out.push_str(before);
            if let Some(value) = self.get(name) {
                out.push_str(value);
            } else {
                out.push('$');
                out.push_str(&after[..after.len() - tail.len()]);
            }
            rest = tail;
        }
        out + rest
    }
}
