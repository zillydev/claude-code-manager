//! The `claude-code-manager` CLI, also installed as `ccm`: what the `session-read` skill drives.
//! Read-only `session` commands and a `--print` smoke test.

use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};

use claude_code_manager_core::session::reader::view::{self, Detail, LineFilter, Opts, Zone};
use claude_code_manager_core::session::reader::{chunk, find, fmt_tok, Addr, Doc, Slice};
use claude_code_manager_core::session::summary;
use claude_code_manager_core::store;
use claude_code_manager_core::store::paths::{self, Roots};

#[derive(Parser, Debug)]
#[command(name = "claude-code-manager", about = "Read Claude Code and Antigravity CLI sessions")]
struct Cli {
    /// Read Claude Code sessions from here instead of ~/.claude. Without --agy-root, only these are read.
    #[arg(long, value_name = "PATH")]
    root: Option<PathBuf>,

    /// Read Antigravity CLI sessions from here instead of ~/.gemini/antigravity-cli. Without --root, only these are read.
    #[arg(long, value_name = "PATH")]
    agy_root: Option<PathBuf>,

    /// Print discovered sessions to stdout and exit.
    #[arg(long)]
    print: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Read a session without loading its file: sizes, outline, text, search, chunk plans.
    Session {
        #[command(subcommand)]
        op: SessionOp,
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
struct OutArgs {
    /// Stop after about this many tokens and print how to continue (6000, 20k, none). Default 6k, or none with -o.
    #[arg(long, value_name = "TOKENS")]
    budget: Option<String>,
    /// Write the output to this file and print only its size, for reading with the Read tool.
    #[arg(short = 'o', long = "out", value_name = "FILE")]
    out: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
enum SessionOp {
    /// How big the session is and which command to read it with. Start here.
    Info {
        /// Session id, a unique prefix of one, or the path of its file.
        session: String,
        #[arg(long)]
        json: bool,
    },
    /// What the user typed: prompts, slash and ! commands, answers to questions.
    Prompts {
        /// Session id, a unique prefix of one, or the path of its file.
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
        /// Session id, a unique prefix of one, or the path of its file.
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
        /// Session id, a unique prefix of one, or the path of its file.
        session: String,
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
    /// One turn in full, or one tool call's whole input and result.
    Show {
        /// Session id, a unique prefix of one, or the path of its file.
        session: String,
        /// A turn, or `<turn>.<k>` for its k-th tool call.
        id: String,
        /// Lines of the call's result to print: `a-b`, `a-` or `a`.
        #[arg(long, value_name = "A-B")]
        lines: Option<String>,
        /// Print only the result lines matching this regex (case-insensitive), numbered.
        #[arg(long, value_name = "PATTERN")]
        grep: Option<String>,
        /// Lines of context around each --grep match.
        #[arg(short = 'C', long, default_value_t = 0)]
        context: usize,
        #[command(flatten)]
        out: OutArgs,
    },
    /// Search what the conversation shows; each hit names the turn or call it is in.
    Find {
        /// Session id, a unique prefix of one, or the path of its file.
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
        /// Match the pattern literally.
        #[arg(short = 'F', long)]
        fixed: bool,
        /// Match case.
        #[arg(short = 's', long)]
        case_sensitive: bool,
        /// Hit lines to print at most.
        #[arg(long, default_value_t = find::DEFAULT_MAX)]
        max: usize,
    },
    /// Split a range into consecutive pieces of about --target tokens, for one reader each.
    Chunks {
        /// Session id, a unique prefix of one, or the path of its file.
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
        /// Session id, a unique prefix of one, or the path of its file.
        session: String,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        out: OutArgs,
    },
    /// Shell commands in order, with how each ended.
    Commands {
        /// Session id, a unique prefix of one, or the path of its file.
        session: String,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// Only the commands that failed.
        #[arg(long)]
        failed: bool,
    },
}

/// `6000`, `20k`, `1.5k`; `none` or `0` for no limit.
fn parse_tokens(s: &str) -> Result<Option<usize>> {
    let t = s.trim().to_ascii_lowercase();
    if t == "none" || t == "0" {
        return Ok(None);
    }
    let (digits, scale) = match t.strip_suffix('k') {
        Some(d) => (d, 1000.0),
        None => (t.as_str(), 1.0),
    };
    let n: f64 = digits.parse().map_err(|_| anyhow!("'{s}' is not a token count: write 6000, 20k or none"))?;
    if n <= 0.0 {
        bail!("'{s}' is not a token count: write 6000, 20k or none");
    }
    Ok(Some((n * scale) as usize))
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

/// A session opened for one command, with the range the command was given.
struct Target {
    doc: Doc,
    name: String,
    slices: Vec<Slice>,
    to: Option<Addr>,
}

impl Target {
    fn open(roots: &Roots, session: &str, range: Option<&RangeArgs>) -> Result<Target> {
        let (path, name) = paths::resolve_session(roots, session)?;
        let doc = Doc::open(&path).with_context(|| format!("could not read {}", path.display()))?;
        let from = range.and_then(|r| r.from.as_deref()).map(|a| doc.resolve(a)).transpose()?;
        let to = range.and_then(|r| r.to.as_deref()).map(|a| doc.resolve(a)).transpose()?;
        let slices = doc.slices(from, to)?;
        Ok(Target { doc, name, slices, to })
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
fn deliver(text: &str, out: &OutArgs) -> Result<()> {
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
            let t = Target::open(roots, session, None)?;
            let o = t.opts(plain.0, plain.1, None)?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&view::info_json(&t.doc, &o))?);
            } else {
                print!("{}", view::info(&t.doc, &o));
            }
        }
        SessionOp::Prompts { session, range, out, full } => {
            let t = Target::open(roots, session, Some(range))?;
            deliver(&view::prompts(&t.doc, &t.slices, t.to, *full, &t.opts(plain.0, plain.1, Some(out))?), out)?;
        }
        SessionOp::Outline { session, range, out, preview } => {
            let t = Target::open(roots, session, Some(range))?;
            deliver(&view::outline(&t.doc, &t.slices, t.to, *preview, &t.opts(plain.0, plain.1, Some(out))?), out)?;
        }
        SessionOp::Read { session, range, out, detail, cap } => {
            let t = Target::open(roots, session, Some(range))?;
            deliver(&view::read(&t.doc, &t.slices, t.to, &t.opts(Detail::parse(detail)?, *cap, Some(out))?), out)?;
        }
        SessionOp::Show { session, id, lines, grep, context, out } => {
            let t = Target::open(roots, session, None)?;
            let filter = LineFilter {
                lines: lines.as_deref().map(parse_lines).transpose()?,
                grep: grep.as_deref().map(|p| find::pattern(p, false, false)).transpose()?,
                context: *context,
            };
            let addr = t.doc.resolve(id)?;
            deliver(&view::show(&t.doc, addr, &filter, &t.opts(plain.0, plain.1, Some(out))?)?, out)?;
        }
        SessionOp::Find { session, pattern, range, out, fields, role, tool, fixed, case_sensitive, max } => {
            let t = Target::open(roots, session, Some(range))?;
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
                max: *max,
            };
            deliver(&find::find(&t.doc, &t.slices, &q, &t.opts(plain.0, plain.1, Some(out))?), out)?;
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
        SessionOp::Files { session, range, out } => {
            let t = Target::open(roots, session, Some(range))?;
            deliver(&view::files(&t.doc, &t.slices, &t.opts(plain.0, plain.1, Some(out))?), out)?;
        }
        SessionOp::Commands { session, range, out, failed } => {
            let t = Target::open(roots, session, Some(range))?;
            deliver(&view::commands(&t.doc, &t.slices, *failed, &t.opts(plain.0, plain.1, Some(out))?), out)?;
        }
    }
    Ok(())
}

/// The roots to read. Naming one root leaves the other provider out unless its root was named too,
/// by flag or by its environment variable: a fixture root must not pull in the user's real sessions.
fn roots_from(claude: Option<PathBuf>, agy: Option<PathBuf>, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Roots {
    if claude.is_none() && agy.is_none() {
        return Roots::from_env();
    }
    let named = |var: &str| env(var).filter(|v| !v.is_empty()).map(PathBuf::from);
    Roots { claude: claude.or_else(|| named("CLAUDE_CONFIG_DIR")), agy: agy.or_else(|| named("CCM_AGY_ROOT")) }
}

pub fn run() -> Result<()> {
    let cli = Cli::parse();
    let roots = roots_from(cli.root, cli.agy_root, |var| std::env::var_os(var));
    if roots.is_empty() {
        bail!("could not locate ~/.claude or ~/.gemini/antigravity-cli (HOME unset?)");
    }

    if let Some(Command::Session { op }) = &cli.command {
        return session(&roots, op);
    }

    if cli.print {
        let disc = store::discover(&roots)?;
        println!("{} sessions", disc.sessions.len());
        for s in disc.sessions.iter().take(20) {
            println!(
                "  {:6}  {:24}  {:8}  {:>7}  {}",
                s.provider.as_str(),
                truncate(&s.project_label, 24),
                summary::relative_time(s.mtime),
                summary::compact_tokens(s.total_tokens),
                truncate(&s.title, 80),
            );
        }
        if !disc.warnings.is_empty() {
            eprintln!("\n{} warnings:", disc.warnings.len());
            for w in &disc.warnings {
                eprintln!("  {}", w);
            }
        }
        return Ok(());
    }

    // Bare invocation. There is no interactive mode here — the desktop app is
    // the interface — so show what this binary can do instead of doing nothing.
    Cli::command().print_help()?;
    println!();
    Ok(())
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else if max <= 1 {
        "…".to_string()
    } else {
        let head: String = s.chars().take(max - 1).collect();
        format!("{}…", head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_count_takes_a_k_suffix_or_none() {
        assert_eq!(parse_tokens("6000").unwrap(), Some(6000));
        assert_eq!(parse_tokens("20k").unwrap(), Some(20_000));
        assert_eq!(parse_tokens("1.5K").unwrap(), Some(1500));
        assert_eq!(parse_tokens("none").unwrap(), None);
        assert_eq!(parse_tokens("0").unwrap(), None);
        assert!(parse_tokens("lots").is_err());
        assert!(parse_tokens("-5").is_err());
    }

    #[test]
    fn naming_one_root_leaves_the_other_provider_out() {
        let none = |_: &str| None;
        let both_set = |var: &str| match var {
            "CLAUDE_CONFIG_DIR" => Some("/env/claude".into()),
            "CCM_AGY_ROOT" => Some("/env/agy".into()),
            _ => None,
        };
        assert_eq!(roots_from(Some("/fx".into()), None, none), Roots { claude: Some("/fx".into()), agy: None });
        assert_eq!(roots_from(None, Some("/fx".into()), none), Roots { claude: None, agy: Some("/fx".into()) });
        assert_eq!(
            roots_from(Some("/c".into()), Some("/a".into()), both_set),
            Roots { claude: Some("/c".into()), agy: Some("/a".into()) },
            "a flag outranks the variable"
        );
        // The other root named by its variable is a root someone chose, so it is read.
        assert_eq!(roots_from(Some("/fx".into()), None, both_set), Roots { claude: Some("/fx".into()), agy: Some("/env/agy".into()) });
        assert_eq!(roots_from(None, Some("/fx".into()), both_set), Roots { claude: Some("/env/claude".into()), agy: Some("/fx".into()) });
        let empty = |_: &str| Some("".into());
        assert_eq!(roots_from(Some("/fx".into()), None, empty), Roots { claude: Some("/fx".into()), agy: None });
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
