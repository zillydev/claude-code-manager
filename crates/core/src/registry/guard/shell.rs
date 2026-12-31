use super::{
    agents,
    lexer::{scan, Part},
    links::{canonical, lexical},
    reach::{marked, Found, Reach},
    vars::Vars,
    words::{basename, resolve},
    wrappers::unwrap,
};
use std::{
    borrow::Cow,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Launch(Option<PathBuf>),
    Write(PathBuf),
    /// Writes to something `find` comes to.
    Sweep(Reach),
    /// Deletes or moves away.
    Remove(Reach),
    /// Runs a command nested too deep to read.
    Unread,
}

/// How deep commands may run one another before the guard stops reading them.
pub(super) const MAX_DEPTH: usize = 24;

pub(super) fn actions(command: &str, cwd: &Path, home: &Path) -> Vec<Action> {
    let mut shell = Shell {
        home,
        actions: vec![],
        found: Found::default(),
        vars: Vars::default(),
        pwd: None,
        removed: false,
    };
    shell.script(command, Some(cwd.to_owned()), 0);
    shell.actions
}

pub(super) struct Shell<'a> {
    pub home: &'a Path,
    pub actions: Vec<Action>,
    pub found: Found,
    vars: Vars,
    /// The folder the last `cd` entered and the path the shell came by. Any other folder has only the disk's own path.
    pwd: Option<(PathBuf, PathBuf)>,
    /// Whether a command deleted or moved away files, even ones no action can name.
    pub removed: bool,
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
            let Some(args) = unwrap(&words, &[], &mut here, self.home, &mut 0) else {
                self.too_deep(&words);
                continue;
            };
            if let Some((word, rest)) = args.split_first() {
                let launch = agents::launch(basename(word), rest, here.as_deref(), self.home);
                let moved = text.contains("cd ") || text.contains("-C");
                self.actions
                    .extend(launch.map(|a| if moved { Action::Launch(None) } else { a }));
            }
        }
        cwd
    }

    /// Reads a scope whose own `cd` leaves the caller where it was.
    fn apart(&mut self, read: impl FnOnce(&mut Self)) {
        let pwd = self.pwd.clone();
        read(self);
        self.pwd = pwd;
    }

    /// The folder `cd` goes to.
    fn enter(&mut self, here: Option<&Path>, word: &str, physical: bool) -> Option<PathBuf> {
        let came = self.pwd.take();
        let to = resolve(here, word, self.home)?;
        let from = here.map(|dir| match came {
            Some((entered, pwd)) if entered == dir => pwd,
            _ => canonical(dir),
        });
        if physical || marked(&to.to_string_lossy()) {
            return Some(to);
        }
        let pwd = lexical(&resolve(from.as_deref(), word, self.home)?);
        if !pwd.is_dir() && to.is_dir() {
            // The shell then goes by the disk.
            return Some(to);
        }
        let back = to.components().any(|part| part == Component::ParentDir);
        let entered = if back { pwd.clone() } else { to };
        self.pwd = Some((entered.clone(), pwd));
        Some(entered)
    }

    /// Reports a command nested past the limit, assumes it deletes files, and looks for an agent among its words.
    fn too_deep(&mut self, words: &[String]) {
        self.removed = true;
        let starts =
            |at: usize| agents::launch(basename(&words[at]), &words[at + 1..], None, self.home);
        if (0..words.len()).any(|at| starts(at).is_some()) {
            self.actions.push(Action::Launch(None));
        }
        self.actions.push(Action::Unread);
    }

    fn walk(
        &mut self,
        parts: Vec<Part>,
        mut cwd: Option<PathBuf>,
        depth: usize,
    ) -> Option<PathBuf> {
        let mut start = (cwd.clone(), self.pwd.clone());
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
            let pwd = self.pwd.clone();
            let mut here = cwd.clone();
            if let Some(before) = failure.take() {
                (here, self.pwd) = before;
            }
            for sub in part.nested {
                self.apart(|shell| drop(shell.walk(sub, here.clone(), depth + 1)));
            }
            for output in part.writes {
                self.write(here.as_deref(), &self.vars.expand(&output));
            }
            let words: Vec<_> = part.words.iter().map(|w| self.vars.expand(w)).collect();
            for (name, value) in words.iter().filter_map(|w| w.split_once('=')) {
                self.vars.set(name, value);
            }
            let input = pipe.take();
            let in_pipe = input.is_some() || part.op == "|";
            let mut stdin = if part.stdin.is_empty() {
                input.unwrap_or_default()
            } else {
                part.stdin
            };
            let mut depth = depth;
            let run = unwrap(&words, &stdin, &mut here, self.home, &mut depth);
            let args = run.unwrap_or_else(|| {
                self.too_deep(&words);
                Cow::default()
            });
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
                            [value] if cmd != "popd" => {
                                let flags = rest.iter().take_while(|w| w.starts_with('-'));
                                let physical = flags.filter(|w| w.contains(['L', 'P'])).last();
                                let physical = physical.is_some_and(|w| w.ends_with('P'));
                                self.enter(here.as_deref(), value, physical)
                            }
                            _ => {
                                self.pwd = None;
                                (cmd == "cd" && operands.is_empty()).then(|| self.home.into())
                            }
                        };
                        moved = Some(target);
                    }
                    "eval" => moved = Some(self.script(&rest.join(" "), here, depth + 1)),
                    "sh" | "bash" | "dash" | "zsh" | "ksh" | "nu" => {
                        if let Some(i) = rest.iter().position(|a| {
                            a.starts_with('-') && !a.starts_with("--") && a.contains('c')
                        }) {
                            if let Some((script, args)) = rest[i + 1..].split_first() {
                                let outer = std::mem::replace(&mut self.vars, Vars::of(args));
                                self.apart(|shell| drop(shell.script(script, here, depth + 1)));
                                self.vars = outer;
                            }
                        } else {
                            for script in &stdin {
                                let here = here.clone();
                                self.apart(|shell| drop(shell.script(script, here, depth + 1)));
                            }
                        }
                    }
                    "echo" | "printf" if part.op == "|" => stdin.push(rest.join(" ")),
                    "find" => {
                        let printed = self.find(rest, here.as_deref(), depth);
                        stdin = vec![printed];
                    }
                    "for" => {
                        if let Some((name, items)) = rest.split_first() {
                            let given = [self.vars.expand("$@")];
                            let items = if items.is_empty() { &given } else { items };
                            let item = items.iter().find(|w| marked(w));
                            self.vars.set(name, item.map_or("", String::as_str));
                        }
                    }
                    "read" => {
                        let line = stdin.iter().find(|text| marked(text));
                        for name in rest.iter().filter(|w| !w.starts_with('-')) {
                            self.vars.set(name, line.map_or("", |l| l.trim()));
                        }
                    }
                    "apply_patch" => {
                        for patch in stdin.iter().chain(rest) {
                            for path in super::patch_paths(patch) {
                                self.write(here.as_deref(), path);
                            }
                        }
                    }
                    _ => match agents::launch(cmd, rest, here.as_deref(), self.home) {
                        Some(Action::Launch(dir)) => {
                            let known = dir.filter(|d| !marked(&d.to_string_lossy()));
                            self.actions.push(Action::Launch(known));
                        }
                        _ => self.edits(cmd, rest, here.as_deref()),
                    },
                }
            }
            if let Some(dir) = moved.filter(|_| !in_pipe) {
                let before = std::mem::replace(&mut cwd, dir);
                if part.op == "||" {
                    failure = Some((before, pwd));
                }
            } else {
                self.pwd = pwd;
            }
            match part.op.as_str() {
                "|" => pipe = Some(stdin),
                "&" => (cwd, self.pwd) = start.clone(),
                "&&" | "||" => (),
                _ => start = (cwd.clone(), self.pwd.clone()),
            }
        }
        cwd
    }

    /// Checks a command another one runs. Returns whether it deletes or moves away files.
    pub(super) fn removes(&mut self, words: &[String], cwd: Option<&Path>, depth: usize) -> bool {
        if depth >= MAX_DEPTH {
            self.too_deep(words);
            return true;
        }
        let part = Part {
            words: words.to_vec(),
            ..Part::default()
        };
        let before = std::mem::take(&mut self.removed);
        let cwd = cwd.map(Path::to_owned);
        self.apart(|shell| drop(shell.walk(vec![part], cwd, depth + 1)));
        std::mem::replace(&mut self.removed, before)
    }
}
