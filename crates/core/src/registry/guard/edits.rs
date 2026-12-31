//! The commands that write or remove files themselves.
use super::{
    options::Valued,
    reach::Reach,
    shell::{Action, Shell},
    words::{alternatives, option, resolve},
};
use std::path::Path;

/// The files `sed` or `perl` edits in place, without the script and the backup suffix.
fn in_place<'a>(cmd: &str, args: &'a [String], is_file: impl Fn(&str) -> bool) -> Vec<&'a str> {
    let sed = cmd == "sed";
    let (flags, mut files) = if sed {
        let valued = Valued {
            short: "ef",
            attached: "iI",
            long: &["expression", "file", "line-length"],
        };
        valued.split(args)
    } else {
        let valued = Valued {
            short: "EIe",
            attached: "CFMVimx",
            ..Valued::default()
        };
        valued.leading(args)
    };
    let edits = flags.iter().any(|f| match f.name {
        "" => false,
        "I" => sed,
        name if sed => "in-place".starts_with(name),
        name => name == "i",
    });
    if !edits {
        return Vec::new();
    }
    let scripted = flags
        .iter()
        .any(|f| matches!(f.name, "e" | "E" | "f" | "expression" | "file"));
    // BSD `sed` takes the suffix as a word of its own. GNU reads that word as the script: never a dotted one, and an
    // empty one only when a file follows.
    let suffix =
        files.len() > 2 && (files[0].starts_with('.') || files[0].is_empty() && !is_file(files[1]));
    let skipped = match (scripted, sed && suffix) {
        (true, _) => 0,
        (false, true) => 2,
        (false, false) => 1,
    };
    files.drain(..skipped.min(files.len()));
    files
}

impl Shell<'_> {
    pub(super) fn write(&mut self, cwd: Option<&Path>, file: &str) {
        for root in self.found.roots(cwd, file, self.home) {
            self.actions.push(if root.reach.folders {
                Action::Sweep(root.reach)
            } else {
                Action::Write(root.reach.path)
            });
        }
    }

    fn remove(&mut self, cwd: Option<&Path>, file: &str, folders: bool) {
        for root in self.found.roots(cwd, file, self.home) {
            self.actions.push(Action::Remove(Reach {
                folders: folders || root.reach.folders,
                ..root.reach
            }));
        }
    }

    /// Checks a command that itself writes or removes files.
    pub(super) fn edits(&mut self, cmd: &str, rest: &[String], cwd: Option<&Path>) {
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
            "mv" | "cp" | "install" | "ln" => {
                let valued = Valued {
                    short: if cmd == "install" { "BSfgmot" } else { "St" },
                    long: &["group", "mode", "owner", "suffix", "target-directory"],
                    ..Valued::default()
                };
                let words: Vec<_> = rest.iter().flat_map(|w| alternatives(w)).collect();
                let (flags, mut files) = valued.split(&words);
                let named = flags
                    .iter()
                    .find(|f| matches!(f.name, "t" | "target-directory"));
                let target = named.map(|f| f.value).or_else(|| files.pop());
                if cmd == "mv" {
                    self.removed = true;
                    for file in files {
                        self.remove(cwd, file, true);
                    }
                } else if cmd == "ln" && named.is_none() && files.is_empty() {
                    // The one name given is what the new link leads to.
                    return self.write(cwd, ".");
                }
                if let Some(target) = target {
                    self.write(cwd, target);
                }
            }
            "mkdir" | "touch" | "truncate" | "tee" | "chmod" | "chown" => {
                let short = match cmd {
                    "mkdir" => "m",
                    "touch" => "Adrt",
                    "truncate" => "rs",
                    _ => "",
                };
                let valued = Valued {
                    short,
                    long: &["date", "mode", "reference", "size", "time"],
                    ..Valued::default()
                };
                for file in valued.split(rest).1 {
                    self.write(cwd, file);
                }
            }
            "sed" | "perl" => {
                let is_file =
                    |word: &str| resolve(cwd, word, self.home).is_some_and(|path| path.exists());
                for file in in_place(cmd, rest, is_file) {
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
                        "restore" | "checkout" | "reset" | "clean" | "rm" | "mv" | "apply"
                        | "switch" | "cherry-pick" | "rebase" | "commit" | "add" | "pull"
                        | "revert" | "am",
                    ) => true,
                    Some("stash") => {
                        !matches!(args.get(1).map(String::as_str), Some("list" | "show"))
                    }
                    _ => false,
                };
                if mutating {
                    self.write(dir.as_deref(), ".");
                }
            }
            _ => (),
        }
    }
}
