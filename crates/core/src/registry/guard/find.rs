//! What `find` starts from, and what it does to what it comes to.
use super::{
    options::Valued,
    reach::Root,
    shell::{Action, Shell},
};
use std::path::Path;

/// The primaries that take one word, besides `-newer` and its variants. `-depth` takes one only on BSD.
#[rustfmt::skip]
const OPERANDS: &[&str] = &[
    "-name", "-iname", "-path", "-ipath", "-wholename", "-iwholename", "-regex", "-iregex",
    "-lname", "-ilname", "-samefile", "-anewer", "-cnewer", "-mnewer", "-user", "-group", "-uid",
    "-gid", "-perm", "-size", "-type", "-xtype", "-links", "-inum", "-fstype", "-flags",
    "-maxdepth", "-mindepth", "-mtime", "-atime", "-ctime", "-Btime", "-mmin", "-amin", "-cmin",
    "-Bmin", "-used", "-printf", "-regextype",
];

/// The primaries that write to the file they name.
const OUTPUTS: &[&str] = &["-fprint", "-fprint0", "-fls", "-fprintf"];

/// The options that come before the folders. BSD's `-f` names a folder.
const OPTIONS: Valued = Valued {
    short: "fD",
    attached: "O",
    long: &[],
};

/// The most folders kept for one `find`. One with more is taken to start from the whole disk.
const MAX_ROOTS: usize = 256;

/// Which links `find` goes through.
#[derive(Clone, Copy, PartialEq)]
enum Follow {
    Never,
    /// Only the ones it starts from.
    Named,
    All,
}

enum Step<'a> {
    Delete,
    Output(&'a str),
    Run { words: &'a [String], in_dir: bool },
}

struct Plan<'a> {
    roots: Vec<&'a str>,
    follow: Follow,
    steps: Vec<Step<'a>>,
}

/// Whether a word is a cluster of options rather than the first primary.
fn is_options(word: &str) -> bool {
    let Some(letters) = word.strip_prefix('-').filter(|l| !l.is_empty()) else {
        return false;
    };
    let primary =
        OPERANDS.contains(&word) || OUTPUTS.contains(&word) || matches!(word, "-follow" | "-false");
    let mut flags = letters.chars().take_while(|c| !"fDO".contains(*c));
    !primary && flags.all(|c| "HLPEXdsx".contains(c))
}

fn parse(mut args: &[String]) -> Plan<'_> {
    let mut plan = Plan {
        roots: Vec::new(),
        follow: Follow::Never,
        steps: Vec::new(),
    };
    while let Some(word) = args.first() {
        if word == "--" {
            args = &args[1..];
            break;
        }
        if !is_options(word) {
            break;
        }
        let flag = OPTIONS.read(args);
        for letter in word.chars().take_while(|c| !"fDO".contains(*c)) {
            plan.follow = match letter {
                'H' => Follow::Named,
                'L' => Follow::All,
                'P' => Follow::Never,
                _ => plan.follow,
            };
        }
        if flag.name == "f" {
            plan.roots.push(flag.value);
        }
        args = args.get(flag.words..).unwrap_or_default();
    }
    let primary = |w: &String| w.starts_with('-') || matches!(w.as_str(), "(" | ")" | "!" | ",");
    let end = args.iter().position(primary).unwrap_or(args.len());
    let (roots, mut args) = args.split_at(end);
    plan.roots.extend(roots.iter().map(String::as_str));
    if plan.roots.is_empty() {
        plan.roots.push(".");
    }
    while let Some((word, after)) = args.split_first() {
        let mut taken = 0;
        match word.as_str() {
            "-delete" => plan.steps.push(Step::Delete),
            "-follow" => plan.follow = Follow::All,
            "-exec" | "-execdir" | "-ok" | "-okdir" => {
                let ends = |i: &usize| {
                    after[*i] == ";" || after[*i] == "+" && *i > 0 && after[*i - 1] == "{}"
                };
                taken = (0..after.len()).find(ends).unwrap_or(after.len());
                plan.steps.push(Step::Run {
                    words: &after[..taken],
                    in_dir: word.ends_with("dir"),
                });
            }
            file if OUTPUTS.contains(&file) => {
                plan.steps
                    .extend(after.first().map(|file| Step::Output(file)));
                taken = 1 + usize::from(file == "-fprintf");
            }
            word if word.starts_with("-newer") || OPERANDS.contains(&word) => taken = 1,
            _ => (),
        }
        args = after.get(taken..).unwrap_or_default();
    }
    plan
}

impl Shell<'_> {
    /// Checks what `find` does. Returns the mark for what it prints.
    pub(super) fn find(&mut self, args: &[String], cwd: Option<&Path>, depth: usize) -> String {
        let plan = parse(args);
        let mut roots = Vec::new();
        'all: for word in plan.roots {
            for mut root in self.found.roots(cwd, word, self.home) {
                let reach = &mut root.reach;
                reach.folders = true;
                if plan.follow != Follow::Never && reach.glob.is_none() {
                    // A slash at the end names the folder a link leads to.
                    reach.path.push("");
                }
                reach.links |= plan.follow == Follow::All
                    || plan.follow == Follow::Named && reach.glob.is_some();
                if roots.contains(&root) {
                    continue;
                }
                if roots.len() == MAX_ROOTS {
                    roots.push(Root::disk());
                    break 'all;
                }
                roots.push(root);
            }
        }
        let mark = self.found.add(roots.clone());
        let mut removes = false;
        for step in plan.steps {
            match step {
                Step::Delete => removes = true,
                Step::Output(file) => self.write(cwd, file),
                Step::Run { words, in_dir } => {
                    let words: Vec<_> = words.iter().map(|w| w.replace("{}", &mark)).collect();
                    // The `dir` forms run in the folder that holds each match.
                    let holder = Path::new(&mark).join("..");
                    let here = if in_dir { Some(&*holder) } else { cwd };
                    removes |= self.removes(&words, here, depth);
                }
            }
        }
        if removes {
            self.removed = true;
            for root in roots {
                let action = Action::Remove(root.reach);
                if !self.actions.contains(&action) {
                    self.actions.push(action);
                }
            }
        }
        mark
    }
}
