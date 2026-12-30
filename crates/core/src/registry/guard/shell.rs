use super::{
    agents,
    lexer::{scan, Part},
    wrappers::unwrap,
};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(super) enum Action {
    Launch(Option<PathBuf>),
    Write(PathBuf),
    /// Deletes or moves away a path.
    Remove(Removal),
}

#[derive(Debug, PartialEq)]
pub(super) struct Removal {
    pub path: PathBuf,
    /// Only the entries of `path` this glob matches, instead of `path` itself.
    pub glob: Option<String>,
    /// Folders go with everything in them. Without this only files do.
    pub folders: bool,
}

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
fn alternatives(word: &str) -> Vec<String> {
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
    if path.is_absolute() {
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

/// How deep commands may run one another before the guard stops reading them.
const MAX_DEPTH: usize = 24;

/// The `find` primaries that take one word, besides `-newer` and its variants. `-depth` takes one only on BSD.
#[rustfmt::skip]
const FIND_OPERANDS: &[&str] = &[
    "-name", "-iname", "-path", "-ipath", "-wholename", "-iwholename", "-regex", "-iregex",
    "-lname", "-ilname", "-samefile", "-anewer", "-cnewer", "-mnewer", "-user", "-group", "-uid",
    "-gid", "-perm", "-size", "-type", "-xtype", "-links", "-inum", "-fstype", "-flags",
    "-maxdepth", "-mindepth", "-mtime", "-atime", "-ctime", "-Btime", "-mmin", "-amin", "-cmin",
    "-Bmin", "-used", "-printf", "-fprint", "-fprint0", "-fls", "-regextype",
];

pub(super) fn actions(command: &str, cwd: &Path, home: &Path) -> Vec<Action> {
    let mut shell = Shell {
        home,
        actions: vec![],
        removed: false,
    };
    shell.script(command, Some(cwd.to_owned()), 0);
    shell.actions
}

struct Shell<'a> {
    home: &'a Path,
    actions: Vec<Action>,
    /// Whether a command deleted or moved away files, even ones no action can name.
    removed: bool,
}

impl Shell<'_> {
    fn script(&mut self, text: &str, cwd: Option<PathBuf>, depth: usize) -> Option<PathBuf> {
        if depth < MAX_DEPTH {
            if let Some((parts, incomplete)) = scan(text) {
                let start = self.actions.len();
                let end = self.walk(parts, cwd, depth);
                if incomplete {
                    // Keep command positions from truncated quotes, but never infer edits from unreadable input.
                    let mut candidates = self.actions.split_off(start);
                    candidates.retain(|a| matches!(a, Action::Launch(_)));
                    self.actions.extend(candidates);
                }
                return end;
            }
        }
        // Broken syntax alone is never a refusal. Look only for plausible executable positions.
        for segment in text.split([';', '&', '|', '\n', '(', '`', ')']) {
            let words: Vec<_> = segment
                .split_whitespace()
                .map(|s| s.trim_matches(['\'', '"']).to_owned())
                .collect();
            let mut here = cwd.clone();
            let args = unwrap(&words, &mut here, self.home);
            if let Some((word, rest)) = args.split_first() {
                let launch = agents::launch(basename(word), rest, here.as_deref(), self.home);
                let moved = text.contains("cd ") || text.contains("-C");
                self.actions
                    .extend(launch.map(|a| if moved { Action::Launch(None) } else { a }));
            }
        }
        cwd
    }

    fn write(&mut self, cwd: Option<&Path>, file: &str) {
        if let Some(path) = resolve(cwd, file, self.home) {
            self.actions.push(Action::Write(path));
        }
    }

    fn remove(&mut self, cwd: Option<&Path>, file: &str, folders: bool) {
        for word in alternatives(file) {
            let trimmed = word.trim_end_matches('/');
            let (dir, name) = trimmed.rsplit_once('/').unwrap_or((".", trimmed));
            let glob = name.contains(['*', '?', '[']);
            let target = match (glob, dir) {
                (true, "") => "/",
                (true, dir) => dir,
                _ => word.as_str(),
            };
            if let Some(path) = resolve(cwd, target, self.home) {
                self.actions.push(Action::Remove(Removal {
                    path,
                    glob: glob.then(|| name.to_owned()),
                    folders,
                }));
            }
        }
    }

    fn walk(
        &mut self,
        parts: Vec<Part>,
        mut cwd: Option<PathBuf>,
        depth: usize,
    ) -> Option<PathBuf> {
        let mut start = cwd.clone();
        let mut failure = None;
        let mut pipe = None;
        for part in parts {
            if part.words.is_empty()
                && part.nested.is_empty()
                && part.writes.is_empty()
                && part.op == "\n"
            {
                continue;
            }
            let mut here = failure.take().unwrap_or_else(|| cwd.clone());
            for sub in part.nested {
                self.walk(sub, here.clone(), depth + 1);
            }
            for output in part.writes {
                self.write(here.as_deref(), &output);
            }
            let args = unwrap(&part.words, &mut here, self.home);
            let input = pipe.take();
            let in_pipe = input.is_some() || part.op == "|";
            let mut stdin = if part.stdin.is_empty() {
                input.unwrap_or_default()
            } else {
                part.stdin
            };
            let mut moved = None;
            if let Some((word, rest)) = args.split_first() {
                let cmd = basename(word);
                match cmd {
                    "cd" | "pushd" | "popd" => {
                        let operands = rest
                            .iter()
                            .filter(|s| s.as_str() == "-" || !s.starts_with('-'))
                            .collect::<Vec<_>>();
                        let target = match operands.as_slice() {
                            [value] if cmd != "popd" => resolve(here.as_deref(), value, self.home),
                            [] if cmd == "cd" => Some(self.home.into()),
                            _ => None,
                        };
                        moved = Some(target);
                    }
                    "eval" => moved = Some(self.script(&rest.join(" "), here, depth + 1)),
                    "sh" | "bash" | "dash" | "zsh" | "ksh" | "nu" => {
                        if let Some(i) = rest.iter().position(|a| {
                            a.starts_with('-') && !a.starts_with("--") && a.contains('c')
                        }) {
                            if let Some(script) = rest.get(i + 1) {
                                self.script(script, here, depth + 1);
                            }
                        } else {
                            for script in &stdin {
                                self.script(script, here.clone(), depth + 1);
                            }
                        }
                    }
                    "echo" | "printf" if part.op == "|" => stdin.push(rest.join(" ")),
                    "apply_patch" => {
                        for patch in stdin.iter().chain(rest) {
                            for path in super::patch_paths(patch) {
                                self.write(here.as_deref(), path);
                            }
                        }
                    }
                    _ => match agents::launch(cmd, rest, here.as_deref(), self.home) {
                        Some(launch) => self.actions.push(launch),
                        None => self.edits(cmd, rest, here.as_deref(), depth),
                    },
                }
            }
            if !in_pipe {
                if let Some(dir) = moved {
                    if part.op == "||" {
                        failure = Some(cwd.clone())
                    }
                    cwd = dir;
                }
            }
            match part.op.as_str() {
                "|" => pipe = Some(stdin),
                "&" => cwd = start.clone(),
                "&&" | "||" => (),
                _ => start = cwd.clone(),
            }
        }
        cwd
    }

    /// Checks a command another one runs. Returns whether it deletes or moves away files.
    fn removes(&mut self, words: &[String], cwd: Option<&Path>, depth: usize) -> bool {
        if depth >= MAX_DEPTH {
            return true;
        }
        let part = Part {
            words: words.to_vec(),
            ..Part::default()
        };
        let before = std::mem::take(&mut self.removed);
        self.walk(vec![part], cwd.map(Path::to_owned), depth + 1);
        std::mem::replace(&mut self.removed, before)
    }

    /// Whether `find` deletes with `-delete` or a command it runs.
    fn find_removes(&mut self, mut args: &[String], cwd: Option<&Path>, depth: usize) -> bool {
        let mut removes = false;
        while let Some((word, after)) = args.split_first() {
            args = after;
            if word.starts_with("-newer") || FIND_OPERANDS.contains(&word.as_str()) {
                args = args.get(1..).unwrap_or_default();
                continue;
            }
            removes |= word == "-delete";
            if matches!(word.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
                let ends = |i: &usize| {
                    args[*i] == ";" || args[*i] == "+" && *i > 0 && args[*i - 1] == "{}"
                };
                let end = (0..args.len()).find(ends).unwrap_or(args.len());
                let (run, after) = args.split_at(end);
                // The `dir` forms run in the folder of each match, which is unknown.
                let here = cwd.filter(|_| !word.ends_with("dir"));
                removes |= self.removes(run, here, depth);
                args = after;
            }
        }
        removes
    }

    fn edits(&mut self, cmd: &str, rest: &[String], cwd: Option<&Path>, depth: usize) {
        let operands = || rest.iter().filter(|v| !v.starts_with('-'));
        match cmd {
            "rm" | "rmdir" => {
                self.removed = true;
                let folders = rest.iter().any(|a| {
                    a == "--recursive"
                        || a.starts_with('-') && !a.starts_with("--") && a.contains(['r', 'R'])
                });
                for file in operands() {
                    self.remove(cwd, file, folders);
                }
            }
            "mv" => {
                self.removed = true;
                let words: Vec<_> = rest.iter().flat_map(|w| alternatives(w)).collect();
                let mut files = Vec::new();
                let mut target = None;
                let mut args = words.as_slice();
                while let Some(word) = args.first() {
                    let grouped = word
                        .strip_prefix('-')
                        .filter(|s| !s.starts_with('-'))
                        .and_then(|s| Some(s.split_once('t')?.1));
                    let n = if let Some((dir, n)) = option(args, &["--target-directory"]) {
                        target = Some(dir);
                        n
                    } else if let Some(attached) = grouped {
                        let next = args.get(1).map_or("", String::as_str);
                        target = Some(if attached.is_empty() { next } else { attached });
                        1 + usize::from(attached.is_empty())
                    } else {
                        if !word.starts_with('-') {
                            files.push(word.as_str());
                        }
                        1
                    };
                    args = args.get(n..).unwrap_or_default();
                }
                if let Some(target) = target.or_else(|| files.pop()) {
                    for file in files {
                        self.remove(cwd, file, true);
                    }
                    self.write(cwd, target);
                }
            }
            "find" if self.find_removes(rest, cwd, depth) => {
                self.removed = true;
                // Options such as -L come before the folders, and -f names one.
                let leading = |a: &&String| {
                    a.len() > 1 && a.starts_with('-') && a[1..].chars().all(|c| "HLPEXdfsx".contains(c))
                };
                let dirs = rest
                    .iter()
                    .skip_while(leading)
                    .take_while(|a| !a.starts_with(['-', '(', '!', '\\']))
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                for dir in if dirs.is_empty() { vec!["."] } else { dirs } {
                    self.remove(cwd, dir, true);
                }
            }
            "mkdir" | "touch" | "truncate" | "tee" | "chmod" | "chown" => {
                for file in operands() {
                    self.write(cwd, file);
                }
            }
            "cp" | "install" | "ln" => {
                if let Some(file) = operands().next_back() {
                    self.write(cwd, file);
                }
            }
            "sed" | "perl"
                if rest
                    .iter()
                    .any(|a| a.starts_with("-i") || a.starts_with("-pi")) =>
            {
                for file in operands().skip(1) {
                    self.write(cwd, file);
                }
            }
            "git" => {
                let mut dir = cwd.map(Path::to_owned);
                let mut args = rest;
                while let Some(word) = args.first().filter(|word| word.starts_with('-')) {
                    let n = if let Some((target, n)) = option(args, &["-C", "--work-tree"]) {
                        dir = resolve(dir.as_deref(), target, self.home);
                        n
                    } else if matches!(
                        word.as_str(),
                        "-c" | "--git-dir" | "--namespace" | "--config-env"
                    ) {
                        2
                    } else {
                        1
                    };
                    args = args.get(n..).unwrap_or_default();
                }
                let mutating = match args.first().map(String::as_str) {
                    Some(
                        "restore"
                        | "checkout"
                        | "reset"
                        | "clean"
                        | "rm"
                        | "mv"
                        | "apply"
                        | "switch"
                        | "cherry-pick"
                        | "rebase"
                        | "commit"
                        | "add"
                        | "pull"
                        | "revert"
                        | "am",
                    ) => true,
                    Some("stash") => {
                        !matches!(args.get(1).map(String::as_str), Some("list" | "show"))
                    }
                    _ => false,
                };
                if mutating {
                    if let Some(dir) = dir {
                        self.actions.push(Action::Write(dir));
                    }
                }
            }
            _ => (),
        }
    }
}
