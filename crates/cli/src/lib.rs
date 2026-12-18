//! The `ccm` CLI: what the `session-read` and `session-run` skills drive.
//! `session` reads one conversation and runs live ones (`live`); `sessions` asks across all of them.

mod daemon;
mod live;
mod machines;
mod roots;
mod sessions;
use roots::roots_from;

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{anyhow, bail, Context, Result};
use clap::{error::ErrorKind, Args, CommandFactory, Parser, Subcommand};

use claude_code_manager_core::session::reader::view::{self, Detail, LineFilter, Opts, Zone};
use claude_code_manager_core::session::reader::about::Kin;
use claude_code_manager_core::session::reader::family::Family;
use claude_code_manager_core::session::reader::{address, chunk, fanout, find, fmt_tok, marks, sections, tree, Addr, Doc, Slice};
use claude_code_manager_core::store::paths::{self, Roots};

#[derive(Parser, Debug)]
#[command(
    name = "ccm",
    version,
    about = "Read Claude Code, Antigravity CLI and Codex CLI sessions, and run live ones (ccm session spawn, send, wait, answer, stop, close, ls, watch)"
)]
struct Cli {
    /// Read Claude Code sessions from here instead of ~/.claude. Naming any root reads only the providers whose root
    /// is named, by flag or environment variable.
    #[arg(long, value_name = "PATH")]
    root: Option<PathBuf>,

    /// Read Antigravity CLI sessions from here instead of ~/.gemini/antigravity-cli.
    #[arg(long, value_name = "PATH")]
    agy_root: Option<PathBuf>,

    /// Read Codex CLI sessions from here instead of $CODEX_HOME or ~/.codex.
    #[arg(long, value_name = "PATH")]
    codex_root: Option<PathBuf>,

    /// Keep the `sessions` store here instead of $CLAUDE_CODE_MANAGER_CACHE_DIR or the OS cache directory.
    #[arg(long, value_name = "PATH")]
    cache_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Read a session without loading its file (sizes, outline, text, search, chunk plans), or run live ones: spawn,
    /// send, wait, answer, stop, close, ls, watch.
    Session {
        #[command(subcommand)]
        op: SessionOp,
    },
    /// Ask across sessions: list them, search them, read what the user typed, count with SQL or a saved report.
    Sessions {
        #[command(subcommand)]
        op: sessions::SessionsOp,
    },
    /// Inspect the daemon or manage its Linux user service.
    Daemon {
        #[command(subcommand)]
        op: daemon::Op,
    },
    /// Configure SSH machines for the desktop app.
    Machine {
        #[command(subcommand)]
        op: machines::Op,
    },
    #[command(name = "_shim", hide = true)]
    Shim,
    #[command(name = "_attach", hide = true)]
    Attach {
        #[arg(long)]
        probe: bool,
    },
    #[command(name = "_bridge", hide = true)]
    Bridge,
    /// The session daemon, foreground under systemd or detached on demand.
    #[command(name = "_daemon", hide = true)]
    Serve {
        #[arg(long)]
        config: Option<String>,
        #[arg(long, conflicts_with = "config")]
        persist: bool,
    },
}

/// A range of the conversation. An address is a turn (its number, or 8+ hex digits of a
/// message id) or one tool call in it (`<turn>.<k>`).
#[derive(Args, Debug)]
struct RangeArgs {
    /// First turn or call to include (default: the start).
    #[arg(long, value_name = "ADDR")]
    from: Option<String>,
    /// Last turn or call to include (default: the end).
    #[arg(long, value_name = "ADDR")]
    to: Option<String>,
}

#[derive(Args, Debug)]
struct ReadTarget {
    /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
    #[arg(required_unless_present = "tail")]
    session: Option<String>,
    /// Print only the latest reply's prose, or give N to read the last N turns with headers and tool detail.
    #[arg(long, value_name = "N", num_args = 0..=1, allow_negative_numbers = true, conflicts_with_all = ["from", "to"])]
    tail: Option<Option<String>>,
}

#[derive(Debug, PartialEq)]
enum ReadMode {
    Reply,
    Turns(Option<NonZeroUsize>),
}

impl ReadTarget {
    fn resolve(&self) -> Result<(&str, ReadMode), clap::Error> {
        match (&self.session, &self.tail) {
            (Some(session), None) => Ok((session, ReadMode::Turns(None))),
            // With no positional argument, clap took the session as the optional value, even for a numeric id.
            (Some(session), Some(None)) | (None, Some(Some(session))) => Ok((session, ReadMode::Reply)),
            (Some(session), Some(Some(value))) => {
                let count = value.parse().map_err(|_| Cli::command().error(ErrorKind::ValueValidation, "--tail expects N >= 1"))?;
                Ok((session, ReadMode::Turns(Some(count))))
            }
            (None, _) => Err(Cli::command().error(ErrorKind::MissingRequiredArgument, "session read requires <SESSION>")),
        }
    }
}

#[derive(Args, Debug)]
pub(crate) struct OutArgs {
    /// Stop after about this many tokens and print how to continue (6000, 20k, none). Default 6k, or none with -o.
    #[arg(long, value_name = "TOKENS")]
    pub(crate) budget: Option<String>,
    /// Write the output to this file and print only its size, for reading with the Read tool.
    #[arg(short = 'o', long = "out", value_name = "FILE")]
    pub(crate) out: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
enum SessionOp {
    /// How big the session is and which command to read it with. Start here.
    Info {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        #[arg(long)]
        json: bool,
    },
    /// What the user typed: prompts, slash and ! commands, answers to questions.
    Prompts {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// Print each prompt whole instead of its first 600 characters.
        #[arg(long)]
        full: bool,
    },
    /// One entry per prompt and per reply: what was asked, and each reply's tools, size and closing text.
    Outline {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// Characters of text shown per turn.
        #[arg(long, default_value_t = view::DEFAULT_PREVIEW)]
        preview: usize,
    },
    /// The conversation as text.
    Read {
        #[command(flatten)]
        target: ReadTarget,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// prose: text only · calls: one line per tool call · results: capped inputs and results · full: everything.
        #[arg(long, default_value = "calls")]
        detail: String,
        /// Characters of each tool input and result at --detail results.
        #[arg(long, default_value_t = view::DEFAULT_CAP)]
        cap: usize,
    },
    /// The documents it started: workflow runs, its swarm, teammates and subagents, or a workflow's phases and agents.
    Tree {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        #[arg(long)]
        json: bool,
    },
    /// One turn in full, one tool call's whole input and result, or a workflow's script, args, logs, result or error.
    Show {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        /// A turn, `<turn>.<k>` for its k-th tool call, or a workflow section name.
        id: String,
        /// Lines of the call's result to print: `a-b`, `a-` or `a`.
        #[arg(long, value_name = "A-B")]
        lines: Option<String>,
        /// Print only the result lines matching this regex (case-insensitive), numbered.
        #[arg(long, value_name = "PATTERN")]
        grep: Option<String>,
        /// Resume numbered output at this line, keeping context from earlier --grep matches.
        #[arg(long, value_name = "N", requires = "grep")]
        from_line: Option<NonZeroUsize>,
        /// Lines of context around each --grep match.
        #[arg(short = 'C', long, default_value_t = 0)]
        context: usize,
        #[command(flatten)]
        out: OutArgs,
    },
    /// Search what the conversation shows; each hit names the turn or call it is in.
    Find {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        /// Case-insensitive regex.
        pattern: String,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// Where to look: any of prose, calls (tool inputs), results (tool outputs).
        #[arg(long = "in", value_name = "FIELDS", default_value = "prose,calls,results")]
        fields: String,
        /// Only what the user did, or only what the assistant did.
        #[arg(long, value_name = "user|assistant")]
        role: Option<String>,
        /// Only calls to tools whose name contains this.
        #[arg(long, value_name = "NAME")]
        tool: Option<String>,
        /// Only calls that do this, whichever CLI's tool made them: shell, read, edit, write, ask, agent,
        /// workflow, swarm or message.
        #[arg(long, value_name = "OP")]
        op: Option<String>,
        /// Match the pattern literally.
        #[arg(short = 'F', long)]
        fixed: bool,
        /// Match case.
        #[arg(short = 's', long)]
        case_sensitive: bool,
        /// Hit lines to print at most.
        #[arg(long, default_value_t = find::DEFAULT_MAX)]
        max: usize,
        /// Also every document it started, and theirs: subagents, teammates, workflow runs and agents, swarm
        /// workers and board. --from/--to cut only this one.
        #[arg(long)]
        tree: bool,
    },
    /// Split a range into consecutive pieces of about --target tokens, for one reader each.
    Chunks {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        #[command(flatten)]
        range: RangeArgs,
        /// Tokens per chunk at the given --detail (e.g. 50k).
        #[arg(long, default_value = "50k")]
        target: String,
        #[arg(long, default_value = "calls")]
        detail: String,
        #[arg(long, default_value_t = view::DEFAULT_CAP)]
        cap: usize,
        #[arg(long)]
        json: bool,
    },
    /// Files the session read, edited or wrote, with the turns that touched them.
    Files {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// Also every document it started, and theirs: subagents, teammates, workflow runs and agents, swarm
        /// workers and board. --from/--to cut only this one.
        #[arg(long)]
        tree: bool,
    },
    /// Shell commands in order, with how each ended.
    Commands {
        /// Session id, a unique prefix of one, its file's path, or a child's address (<session>/<child>).
        session: String,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// Only the commands that failed.
        #[arg(long)]
        failed: bool,
        /// Also every document it started, and theirs: subagents, teammates, workflow runs and agents, swarm
        /// workers and board. --from/--to cut only this one.
        #[arg(long)]
        tree: bool,
    },
    /// spawn, send, wait, answer, stop, close, ls and watch: sessions the `ccm session` daemon runs.
    #[command(flatten)]
    Live(live::LiveOp),
}

/// `6000`, `20k`, `1.5k`; `none` or `0` for no limit.
pub(crate) fn parse_tokens(s: &str) -> Result<Option<usize>> {
    let t = s.trim().to_ascii_lowercase();
    if t == "none" || t == "0" {
        return Ok(None);
    }
    let (digits, scale) = match t.strip_suffix('k') {
        Some(d) => (d, 1000.0),
        None => (t.as_str(), 1.0),
    };
    let n: f64 = digits.parse().map_err(|_| anyhow!("'{s}' is not a token count: write 6000, 20k or none"))?;
    if !n.is_finite() || n <= 0.0 {
        bail!("'{s}' is not a token count: write 6000, 20k or none");
    }
    // `as` saturates a huge count at usize::MAX; a fraction of a token still budgets one.
    Ok(Some(((n * scale) as usize).max(1)))
}

/// `a-b`, `a-` or `a`, 1-based and inclusive.
fn parse_lines(s: &str) -> Result<(usize, Option<usize>)> {
    let bad = || anyhow!("--lines takes a-b, a- or a (1-based), got '{s}'");
    let (a, b) = match s.split_once('-') {
        Some((a, "")) => (a, None),
        Some((a, b)) => (a, Some(b.trim().parse::<usize>().map_err(|_| bad())?)),
        None => (s, Some(s.trim().parse::<usize>().map_err(|_| bad())?)),
    };
    let a: usize = a.trim().parse().map_err(|_| bad())?;
    if a == 0 || b.is_some_and(|b| b < a) {
        return Err(bad());
    }
    Ok((a, b))
}

/// A session or one of its children opened for one command, with the range the command was given.
struct Target {
    doc: Doc,
    /// What continuation hints call it: a child's scoped address.
    name: String,
    /// The family it is a child of.
    family: Option<Family>,
    slices: Vec<Slice>,
    to: Option<Addr>,
}

impl Target {
    fn open(roots: &Roots, session: &str, range: Option<&RangeArgs>) -> Result<Target> {
        let address::Opened { doc, name, family } = address::open(roots, session)?;
        let from = range.and_then(|r| r.from.as_deref()).map(|a| doc.resolve(a)).transpose()?;
        let to = range.and_then(|r| r.to.as_deref()).map(|a| doc.resolve(a)).transpose()?;
        let slices = doc.slices(from, to)?;
        Ok(Target { doc, name, family, slices, to })
    }

    /// Its relatives, without opening any of them.
    fn kin_unread(&mut self) -> Kin {
        Kin::new(&self.doc, self.family.take())
    }

    /// Its spawning calls marked with the children they started, and an Agy coordinator's board wakeups with the
    /// board they read.
    fn marked(mut self) -> Target {
        let kin = self.kin_unread();
        marks::mark(&mut self.doc, &kin);
        self
    }

    /// Its relatives, with the call that started it filled in from its spawner's transcript.
    fn kin(&mut self) -> Kin {
        let kin = self.kin_unread();
        if self.doc.origin.spawn.is_none() {
            self.doc.origin.spawn = kin.spawn(&self.doc);
        }
        kin
    }

    fn opts(&self, detail: Detail, cap: usize, out: Option<&OutArgs>) -> Result<Opts> {
        let budget = match out {
            None => None,
            Some(OutArgs { budget: Some(b), .. }) => parse_tokens(b)?,
            Some(OutArgs { out: Some(_), .. }) => None,
            Some(_) => Some(view::DEFAULT_BUDGET),
        };
        Ok(Opts { detail, cap, budget, zone: Zone::Local, cmd: "ccm session".to_string(), session: self.name.clone() })
    }
}

/// Print `text`, or write it to the `-o` file and print what was written.
pub(crate) fn deliver(text: &str, out: &OutArgs) -> Result<()> {
    match &out.out {
        None => print!("{text}"),
        Some(path) => {
            std::fs::write(path, text).with_context(|| format!("could not write {}", path.display()))?;
            println!("wrote {} · {} · {} lines", path.display(), fmt_tok(text.chars().count()), text.lines().count());
        }
    }
    Ok(())
}

fn session(roots: &Roots, op: &SessionOp) -> Result<()> {
    let plain = (Detail::Calls, view::DEFAULT_CAP);
    match op {
        SessionOp::Info { session, json } => {
            let mut t = Target::open(roots, session, None)?;
            // The parent named as `<s>` resolves, as the line suggests reading it.
            if let Some(parent) = t.doc.forked_from.take() {
                t.doc.forked_from = Some(paths::resolve_session(roots, &parent).map_or(parent, |(_, name)| name));
            }
            let kin = t.kin();
            let o = t.opts(plain.0, plain.1, None)?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&view::info_json(&t.doc, &kin, &o))?);
            } else {
                print!("{}", view::info(&t.doc, &kin, &o));
            }
        }
        SessionOp::Tree { session, json } => {
            let address::Opened { doc, name, family } = address::open_tree(roots, session)?;
            let mut t = Target { doc, name, family, slices: Vec::new(), to: None };
            let kin = t.kin_unread();
            let o = t.opts(plain.0, plain.1, None)?;
            let tree = tree::build(&t.doc, &kin, &t.name);
            if *json {
                println!("{}", serde_json::to_string_pretty(&tree::json(&tree))?);
            } else {
                print!("{}", tree::text(&tree, &o));
            }
        }
        SessionOp::Prompts { session, range, out, full } => {
            let t = Target::open(roots, session, Some(range))?;
            deliver(&view::prompts(&t.doc, &t.slices, t.to, *full, &t.opts(plain.0, plain.1, Some(out))?), out)?;
        }
        SessionOp::Outline { session, range, out, preview } => {
            let t = Target::open(roots, session, Some(range))?.marked();
            deliver(&sections::outline(&t.doc, &t.slices, t.to, *preview, &t.opts(plain.0, plain.1, Some(out))?), out)?;
        }
        SessionOp::Read { target, range, out, detail, cap } => {
            let (session, mode) = target.resolve().unwrap_or_else(|err| err.exit());
            let t = Target::open(roots, session, Some(range))?;
            match mode {
                ReadMode::Reply => {
                    let text = last_reply(&t.doc).unwrap_or_else(|| format!("{} has no reply yet", t.name));
                    deliver(&format!("{text}\n"), out)?;
                }
                ReadMode::Turns(count) => {
                    let t = t.marked();
                    let start = count.map_or(0, |n| t.slices.len().saturating_sub(n.get()));
                    let opts = t.opts(Detail::parse(detail)?, *cap, Some(out))?;
                    deliver(&sections::read(&t.doc, &t.slices[start..], t.to, &opts), out)?;
                }
            }
        }
        SessionOp::Show { session, id, lines, grep, from_line, context, out } => {
            let t = Target::open(roots, session, None)?.marked();
            let filter = LineFilter {
                lines: lines.as_deref().map(parse_lines).transpose()?,
                grep: grep.as_deref().map(|p| find::pattern(p, false, false)).transpose()?,
                context: *context,
                from_line: *from_line,
            };
            let o = t.opts(plain.0, plain.1, Some(out))?;
            let text = match sections::show(&t.doc, id, &filter, &o)? {
                Some(text) => text,
                None => view::show(&t.doc, t.doc.resolve(id)?, &filter, &o)?,
            };
            deliver(&text, out)?;
        }
        SessionOp::Find { session, pattern, range, out, fields, role, tool, op, fixed, case_sensitive, max, tree } => {
            let mut t = Target::open(roots, session, Some(range))?;
            let user_side = match role.as_deref() {
                None => None,
                Some("user") => Some(true),
                Some("assistant") => Some(false),
                Some(other) => bail!("--role must be user or assistant, got '{other}'"),
            };
            let q = find::Query {
                re: find::pattern(pattern, *fixed, *case_sensitive)?,
                fields: find::Fields::parse(fields)?,
                user_side,
                tool: tool.clone(),
                op: op.as_deref().map(find::Fields::op).transpose()?,
                max: *max,
            };
            let o = t.opts(plain.0, plain.1, Some(out))?;
            let text = if *tree {
                let kin = t.kin_unread();
                fanout::find(&t.doc, &t.name, &t.slices, &kin, &q, &o)
            } else {
                find::find(&t.doc, &t.slices, &q, &o)
            };
            deliver(&text, out)?;
        }
        SessionOp::Chunks { session, range, target, detail, cap, json } => {
            let t = Target::open(roots, session, Some(range))?;
            let o = t.opts(Detail::parse(detail)?, *cap, None)?;
            let target = parse_tokens(target)?.context("--target needs a token count, e.g. 50k")?;
            let chunks = chunk::plan(&t.doc, &t.slices, &o, target);
            if *json {
                println!("{}", serde_json::to_string_pretty(&chunk::json(&t.doc, &chunks, &o))?);
            } else {
                print!("{}", chunk::text(&chunks, &o));
            }
        }
        SessionOp::Files { session, range, out, tree } => {
            let mut t = Target::open(roots, session, Some(range))?;
            let o = t.opts(plain.0, plain.1, Some(out))?;
            let text = if *tree {
                let kin = t.kin_unread();
                fanout::files(&t.doc, &t.name, &t.slices, &kin, &o)
            } else {
                view::files(&t.doc, &t.slices, &o)
            };
            deliver(&text, out)?;
        }
        SessionOp::Live(_) => bail!("a live verb goes to the session daemon, never the reader"),
        SessionOp::Commands { session, range, out, failed, tree } => {
            let mut t = Target::open(roots, session, Some(range))?;
            let o = t.opts(plain.0, plain.1, Some(out))?;
            let text = if *tree {
                let kin = t.kin_unread();
                fanout::commands(&t.doc, &t.name, &t.slices, &kin, *failed, &o)
            } else {
                view::commands(&t.doc, &t.slices, *failed, &o)
            };
            deliver(&text, out)?;
        }
    }
    Ok(())
}

/// The latest turn's reply: the text of every assistant turn after the last prompt.
fn last_reply(doc: &Doc) -> Option<String> {
    use claude_code_manager_core::session::reader::Kind;
    let after = doc.turns.iter().rposition(|t| t.kind == Kind::User).map_or(0, |i| i + 1);
    let texts: Vec<String> = doc.turns[after..].iter().filter(|t| t.kind == Kind::Assistant).map(|t| t.prose()).filter(|p| !p.trim().is_empty()).collect();
    (!texts.is_empty()).then(|| texts.join("\n\n"))
}

/// Runs `ccm`. A command line it cannot read exits 2 as clap's do, but 64 for a live verb, whose 2 means a session
/// awaits input.
pub fn run() -> Result<ExitCode> {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) if err.use_stderr() && live_verb(std::env::args()) => {
            err.print().ok();
            return Ok(ExitCode::from(64));
        }
        Err(err) => err.exit(),
    };
    match &cli.command {
        Some(Command::Machine { op }) => return machines::run(op),
        Some(Command::Shim) => {
            claude_code_manager_orch::serve_shim(std::io::stdin().lock())?;
            return Ok(ExitCode::SUCCESS);
        }
        Some(Command::Attach { probe }) => return live::attach(*probe),
        Some(Command::Daemon { op }) => return daemon::run(op),
        Some(Command::Serve { config, persist }) => return live::daemon(config.as_deref(), *persist),
        Some(Command::Bridge) => return live::bridge(),
        Some(Command::Session { op: SessionOp::Live(op) }) => return live::run(op, &cli.root_flags()),
        _ => {}
    }
    let roots = roots_from(Roots { claude: cli.root, agy: cli.agy_root, codex: cli.codex_root }, |var| std::env::var_os(var))
        .context("cannot resolve session roots against the current directory")?;
    if roots.is_empty() {
        bail!("could not locate ~/.claude, ~/.gemini/antigravity-cli or ~/.codex (HOME unset?)");
    }

    match &cli.command {
        Some(Command::Session { op }) => session(&roots, op)?,
        Some(Command::Sessions { op }) => sessions::run(&roots, cli.cache_dir.as_deref(), op)?,
        Some(Command::Daemon { .. } | Command::Serve { .. } | Command::Shim | Command::Attach { .. } | Command::Bridge | Command::Machine { .. }) => {}
        None => {
            // Bare invocation. There is no interactive mode here — the desktop app is
            // the interface — so show what this binary can do instead of doing nothing.
            Cli::command().print_help()?;
            println!();
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Whether `args` run a live verb (`ccm session <verb>`), whatever flags come before it.
fn live_verb(args: impl Iterator<Item = String>) -> bool {
    let args: Vec<String> = args.collect();
    args.windows(2).any(|w| w[0] == "session" && live::VERBS.contains(&w[1].as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_read(args: &[&str]) -> Result<(String, ReadMode), clap::Error> {
        let command = ["ccm", "session", "read"];
        let cli = Cli::try_parse_from(command.into_iter().chain(args.iter().copied()))?;
        let Some(Command::Session { op: SessionOp::Read { target, .. } }) = cli.command else {
            panic!("expected session read");
        };
        let (session, mode) = target.resolve()?;
        Ok((session.to_owned(), mode))
    }

    #[test]
    fn a_live_verb_refuses_each_reader_root_flag_with_the_variable_that_names_it() {
        for (args, flags, vars) in [
            (&["--root", "/c"][..], "no --root (", "CLAUDE_CONFIG_DIR"),
            (&["--agy-root", "/a"], "no --agy-root (", "CCM_AGY_HOME (its store is <home>/.gemini/antigravity-cli)"),
            (&["--codex-root", "/x"], "no --codex-root (", "CODEX_HOME"),
            (&["--codex-root", "/x", "--root", "/c"], "no --root or --codex-root (", "CLAUDE_CONFIG_DIR, CODEX_HOME"),
        ] {
            let line = ["ccm"].iter().chain(args).chain(&["session", "stop", "s"]).copied();
            let cli = Cli::try_parse_from(line).unwrap();
            let Some(Command::Session { op: SessionOp::Live(op) }) = &cli.command else { panic!("expected a live verb") };
            let err = live::run(op, &cli.root_flags()).unwrap_err().to_string();
            let named = err.contains(flags) && err.contains(&format!("Set {vars} instead"));
            assert!(named && err.contains("CCM_ORCH_RUNTIME_DIR"), "{args:?}: {err}");
        }
        let cli = Cli::try_parse_from(["ccm", "session", "stop", "s"]).unwrap();
        assert!(cli.root_flags().is_empty());
    }

    #[test]
    fn tail_only_takes_a_count_when_the_session_is_also_present() -> Result<(), clap::Error> {
        use ReadMode::{Reply, Turns};
        let uuid = "12345678-0000-4000-8000-00000000abcd";
        let four = NonZeroUsize::new(4);
        for (args, session, mode) in [
            (&["s"][..], "s", Turns(None)),
            (&["--tail", uuid], uuid, Reply),
            (&["--tail", "12345678"], "12345678", Reply),
            (&["s", "--tail"], "s", Reply),
            (&["s", "--tail", "4"], "s", Turns(four)),
            (&["--tail", "4", "s"], "s", Turns(four)),
            (&["--tail=4", "s"], "s", Turns(four)),
        ] {
            assert_eq!(parse_read(args)?, (session.to_owned(), mode), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn read_rejects_invalid_counts_missing_sessions_and_conflicting_ranges() {
        for count in ["0", "-1", "abc"] {
            let err = parse_read(&["s", "--tail", count]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ValueValidation, "{err}");
            assert!(err.to_string().contains("--tail expects N >= 1"), "{err}");
        }
        for args in [&[][..], &["--tail"]] {
            assert_eq!(parse_read(args).unwrap_err().kind(), ErrorKind::MissingRequiredArgument);
        }
        for bound in ["--from", "--to"] {
            assert_eq!(parse_read(&["s", "--tail", bound, "1"]).unwrap_err().kind(), ErrorKind::ArgumentConflict);
            assert_eq!(parse_read(&["s", "--tail", "2", bound, "1"]).unwrap_err().kind(), ErrorKind::ArgumentConflict);
        }
        assert_eq!(parse_read(&["s", "--last"]).unwrap_err().kind(), ErrorKind::UnknownArgument);
    }

    #[test]
    fn a_token_count_takes_a_k_suffix_or_none() {
        assert_eq!(parse_tokens("6000").unwrap(), Some(6000));
        assert_eq!(parse_tokens("20k").unwrap(), Some(20_000));
        assert_eq!(parse_tokens("1.5K").unwrap(), Some(1500));
        assert_eq!(parse_tokens("none").unwrap(), None);
        assert_eq!(parse_tokens("0").unwrap(), None);
        assert!(parse_tokens("lots").is_err());
        assert!(parse_tokens("-5").is_err());
        assert_eq!(parse_tokens("18446744073709551615").unwrap(), Some(usize::MAX));
        assert_eq!(parse_tokens("1e30k").unwrap(), Some(usize::MAX));
        assert_eq!(parse_tokens("0.1").unwrap(), Some(1));
        for bad in ["nan", "inf", "-inf", "infk"] {
            assert!(parse_tokens(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn relative_env_roots_alongside_a_flag_use_the_callers_directory() -> Result<()> {
        let cwd = std::env::current_dir()?;
        let env = |key: &str| match key {
            "CLAUDE_CONFIG_DIR" => Some("claude".into()),
            "CCM_AGY_HOME" => Some("sandbox".into()),
            "CODEX_HOME" => Some("codex".into()),
            _ => None,
        };
        let flag = Roots { claude: Some("/fx".into()), ..Roots::default() };
        let roots = roots_from(flag, env)?;
        assert_eq!(roots.claude, Some("/fx".into()));
        assert_eq!(roots.agy, Some(paths::agy_store(&cwd.join("sandbox"))));
        assert_eq!(roots.codex, Some(cwd.join("codex")));
        let flag = Roots { codex: Some("/fx".into()), ..Roots::default() };
        assert_eq!(roots_from(flag, env)?.claude, Some(cwd.join("claude")));
        Ok(())
    }

    #[test]
    fn naming_one_root_leaves_the_other_providers_out() -> Result<()> {
        let none = |_: &str| None;
        let all_set = |var: &str| match var {
            "CLAUDE_CONFIG_DIR" => Some("/env/claude".into()),
            "CCM_AGY_ROOT" => Some("/env/agy".into()),
            "CODEX_HOME" => Some("/env/codex".into()),
            _ => None,
        };
        let r = |c: Option<&str>, a: Option<&str>, x: Option<&str>| Roots { claude: c.map(PathBuf::from), agy: a.map(PathBuf::from), codex: x.map(PathBuf::from) };
        assert_eq!(roots_from(r(Some("/fx"), None, None), none)?, r(Some("/fx"), None, None));
        assert_eq!(roots_from(r(None, Some("/fx"), None), none)?, r(None, Some("/fx"), None));
        assert_eq!(roots_from(r(None, None, Some("/fx")), none)?, r(None, None, Some("/fx")));
        assert_eq!(roots_from(r(Some("/c"), Some("/a"), Some("/x")), all_set)?, r(Some("/c"), Some("/a"), Some("/x")), "a flag outranks the variable");
        // Another root named by its variable is a root someone chose, so it is read.
        assert_eq!(roots_from(r(Some("/fx"), None, None), all_set)?, r(Some("/fx"), Some("/env/agy"), Some("/env/codex")));
        assert_eq!(roots_from(r(None, None, Some("/fx")), all_set)?, r(Some("/env/claude"), Some("/env/agy"), Some("/fx")));
        let empty = |_: &str| Some("".into());
        assert_eq!(roots_from(r(None, None, Some("/fx")), empty)?, r(None, None, Some("/fx")));
        Ok(())
    }

    #[test]
    fn a_line_range_is_a_span_an_open_end_or_one_line() {
        assert_eq!(parse_lines("10-20").unwrap(), (10, Some(20)));
        assert_eq!(parse_lines("10-").unwrap(), (10, None));
        assert_eq!(parse_lines("7").unwrap(), (7, Some(7)));
        assert!(parse_lines("0-3").is_err());
        assert!(parse_lines("9-3").is_err());
        assert!(parse_lines("a-b").is_err());
    }
}
