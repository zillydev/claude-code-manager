//! `ccm sessions`: questions across every session, answered from the store in `crates/query`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;

use claude_code_manager_core::session::reader::{find as reader_find, fmt_tok};
use claude_code_manager_core::store::paths::{self, Roots};
use claude_code_manager_query::out::{self, commas, Entry, Zone};
use claude_code_manager_query::{check, find, list, pack, prompts, report, scope, sql, store, Scope, Sessions, Store};

use crate::{deliver, parse_tokens, OutArgs};

const DEFAULT_BUDGET: usize = 6000;

/// Which sessions and what span of time a command reads.
#[derive(Args, Debug, Clone, Default)]
pub struct ScopeArgs {
    /// Sessions started in a directory whose path contains this, whatever its case.
    #[arg(long, value_name = "TEXT")]
    project: Option<String>,
    /// Only the sessions one CLI recorded: claude (Claude Code), agy (Antigravity CLI) or codex (Codex CLI).
    #[arg(long, value_name = "claude|agy|codex")]
    provider: Option<String>,
    /// Only what happened after this: an age (7d, 36h) or a local date or date-time (2026-11-23, 2026-11-23T14:30).
    #[arg(long, value_name = "WHEN")]
    since: Option<String>,
    /// Only what happened before this; a bare date means the end of that day.
    #[arg(long, value_name = "WHEN")]
    until: Option<String>,
    /// Only this session (an id or a prefix of one); may repeat.
    #[arg(long = "session", value_name = "ID")]
    sessions: Vec<String>,
    /// Include the turns a fork or resume copied from another session.
    #[arg(long)]
    copies: bool,
}

impl ScopeArgs {
    fn scope(&self) -> Result<Scope> {
        Ok(Scope {
            project: self.project.clone(),
            provider: self.provider.clone(),
            since: self.since.as_deref().map(|s| scope::when(s, false)).transpose()?,
            until: self.until.as_deref().map(|s| scope::when(s, true)).transpose()?,
            sessions: self.sessions.clone(),
            copies: self.copies,
        })
    }

    /// The flags as typed, for the command that continues a page.
    fn flags(&self) -> String {
        let mut out = String::new();
        let mut flag = |name: &str, value: &str| out.push_str(&format!(" {name} {}", shell_word(value)));
        if let Some(p) = &self.project {
            flag("--project", p);
        }
        if let Some(p) = &self.provider {
            flag("--provider", p);
        }
        if let Some(s) = &self.since {
            flag("--since", s);
        }
        if let Some(u) = &self.until {
            flag("--until", u);
        }
        for s in &self.sessions {
            flag("--session", s);
        }
        if self.copies {
            out.push_str(" --copies");
        }
        out
    }

    fn json(&self) -> serde_json::Value {
        json!({ "project": self.project, "provider": self.provider, "since": self.since, "until": self.until, "sessions": self.sessions, "copies": self.copies })
    }
}

fn shell_word(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:,=@".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[derive(Args, Debug, Clone)]
pub struct TableArgs {
    /// Characters of each cell in the text output.
    #[arg(long, default_value_t = sql::DEFAULT_WIDTH)]
    width: usize,
    /// One JSON object per row; cells are not cut. The scope's totals go to stderr.
    #[arg(long, conflicts_with = "csv")]
    json: bool,
    /// CSV; cells are not cut. The scope's totals go to stderr.
    #[arg(long)]
    csv: bool,
}

#[derive(Subcommand, Debug)]
pub enum SessionsOp {
    /// One line per session in scope: when it was last active, its prompts, calls and failures, its size. Start here.
    List {
        #[command(flatten)]
        scope: ScopeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// recent, size, failed or prompts.
        #[arg(long, default_value = "recent")]
        sort: String,
        #[arg(long)]
        json: bool,
        /// Continue after this session: the cursor a cut-off page printed.
        #[arg(long, value_name = "SID")]
        after: Option<String>,
    },
    /// Search what every session in scope shows: `ccm session find` across sessions, hits grouped by session.
    Find {
        /// Case-insensitive regex.
        pattern: String,
        #[command(flatten)]
        scope: ScopeArgs,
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
        /// Hit lines printed per session.
        #[arg(long, default_value_t = 2)]
        max: usize,
        /// One line per session, without the hits.
        #[arg(long)]
        count: bool,
        /// Totals by project or by day instead of the hits.
        #[arg(long, value_name = "project|day")]
        by: Option<String>,
        /// Continue after this session: the cursor a cut-off page printed.
        #[arg(long, value_name = "SID")]
        after: Option<String>,
    },
    /// What the user typed across the scope, each prompt with the end of the reply it answers.
    Prompts {
        #[command(flatten)]
        scope: ScopeArgs,
        #[command(flatten)]
        out: OutArgs,
        #[command(flatten)]
        show: PromptArgs,
        /// Continue after this prompt: the cursor a cut-off page printed.
        #[arg(long, value_name = "SID/N")]
        after: Option<String>,
    },
    /// Run one SELECT over the views `sessions schema` describes.
    Sql {
        query: String,
        #[command(flatten)]
        scope: ScopeArgs,
        #[command(flatten)]
        out: OutArgs,
        #[command(flatten)]
        table: TableArgs,
    },
    /// The views, their columns, the functions and worked queries.
    Schema,
    /// A saved query: failures, stops, repeats and more. Without a name, lists them.
    Report {
        name: Option<String>,
        #[command(flatten)]
        scope: ScopeArgs,
        #[command(flatten)]
        out: OutArgs,
        #[command(flatten)]
        table: TableArgs,
        /// Print the report's query instead of running it.
        #[arg(long)]
        sql: bool,
    },
    /// The store these commands answer from: its file, size and session count.
    Cache {
        /// Delete the store and build it again from the transcripts.
        #[arg(long, conflicts_with = "drop")]
        rebuild: bool,
        /// Delete the store. The next command builds it again.
        #[arg(long)]
        drop: bool,
        /// List the sessions that could not be loaded, with why.
        #[arg(long)]
        errors: bool,
    },
    /// Write a view of the scope as reader-sized files and print the plan: what a workflow's readers open.
    Pack {
        #[command(flatten)]
        scope: ScopeArgs,
        /// prompts: what `sessions prompts` prints · outline: each reply's tools, size and closing text · read: the conversation at --detail.
        #[arg(long, default_value = "prompts")]
        view: String,
        /// The directory the chunk files go in; chunk files of an earlier pack there are replaced.
        #[arg(long, value_name = "DIR")]
        dir: PathBuf,
        /// Tokens per chunk (e.g. 50k).
        #[arg(long, default_value = "50k")]
        target: String,
        /// For --view read: prose, calls, results or full.
        #[arg(long, default_value = "calls")]
        detail: String,
        #[command(flatten)]
        show: PromptArgs,
        #[arg(long)]
        json: bool,
    },
    /// Check that each quote in a file of `{"addr", "quote"}` lines is in the turn its address names.
    Check {
        /// JSON lines; `addr` is `<s> #n` or `<s> <turn id>`, where `<s>` is a session or a child's scoped address.
        file: PathBuf,
        /// Rewrite the file: a quote found on one nearby turn gets that address; any other line that fails gets a `check` field.
        #[arg(long)]
        fix: bool,
    },
}

#[derive(Args, Debug, Clone)]
pub struct PromptArgs {
    /// Characters of the reply shown above each prompt; 0 for none.
    #[arg(long, value_name = "CHARS", default_value_t = prompts::DEFAULT_CONTEXT)]
    context: usize,
    /// Print each prompt whole instead of its first 600 characters.
    #[arg(long)]
    full: bool,
    /// Only prompts matching this regex (case-insensitive).
    #[arg(long, value_name = "PATTERN")]
    grep: Option<String>,
    /// Only prompts typed after the user interrupted the agent.
    #[arg(long)]
    after_interrupt: bool,
}

impl PromptArgs {
    fn options(&self) -> Result<prompts::Options> {
        Ok(prompts::Options {
            context: self.context,
            full: self.full,
            grep: self.grep.as_deref().map(|p| reader_find::pattern(p, false, false)).transpose()?,
            after_interrupt: self.after_interrupt,
            zone: Zone::Local,
        })
    }

    fn flags(&self) -> String {
        let mut out = String::new();
        if self.context != prompts::DEFAULT_CONTEXT {
            out.push_str(&format!(" --context {}", self.context));
        }
        if self.full {
            out.push_str(" --full");
        }
        if let Some(p) = &self.grep {
            out.push_str(&format!(" --grep {}", shell_word(p)));
        }
        if self.after_interrupt {
            out.push_str(" --after-interrupt");
        }
        out
    }
}

fn budget(out: &OutArgs) -> Result<Option<usize>> {
    match (&out.budget, &out.out) {
        (Some(b), _) => parse_tokens(b),
        (None, Some(_)) => Ok(None),
        (None, None) => Ok(Some(DEFAULT_BUDGET)),
    }
}

fn cache_dir(named: Option<&Path>) -> Result<PathBuf> {
    named.map(Path::to_path_buf).or_else(paths::default_cache_dir).context("could not locate a cache directory (HOME unset?)")
}

/// `head`, then the entries that fit the budget, then the command that continues.
fn paged(head: &str, entries: &[Entry], after: Option<&str>, out: &OutArgs, what: &str, command: &str) -> Result<String> {
    let rest = out::resume(entries, after)?;
    let (body, more) = out::page(rest, budget(out)?);
    let mut text = format!("{head}{body}");
    if let Some((cursor, left)) = more {
        text.push_str(&format!(
            "── budget reached: {} more {what} · continue: {command} --after {cursor} · or add -o <file> to write it all\n",
            commas(left)
        ));
    }
    Ok(text)
}

fn table(s: &Sessions, query: &str, t: &TableArgs, out: &OutArgs) -> Result<()> {
    let result = sql::query(s.conn(), query, sql::TIME_LIMIT)?;
    let head = s.header.text(s.scope.copies);
    if t.json || t.csv {
        eprint!("{head}");
        let text = if t.json { serde_json::to_string_pretty(&result.json())? + "\n" } else { result.csv() };
        return deliver(&text, out);
    }
    deliver(&format!("{head}{}", result.text(t.width, budget(out)?)), out)
}

pub fn run(roots: &Roots, cache: Option<&Path>, op: &SessionsOp) -> Result<()> {
    let open = |scope: &ScopeArgs| Sessions::open(roots, &cache_dir(cache)?, scope.scope()?);
    match op {
        SessionsOp::List { scope, out, sort, json, after } => {
            let s = open(scope)?;
            let rows = list::rows(s.conn(), list::Sort::parse(sort)?)?;
            if *json {
                eprint!("{}", s.header.text(s.scope.copies));
                return deliver(&(serde_json::to_string_pretty(&list::json(&rows))? + "\n"), out);
            }
            let (columns, entries) = list::entries(&rows, Zone::Local);
            let sorted = if sort == "recent" { String::new() } else { format!(" --sort {sort}") };
            let command = format!("ccm sessions list{}{sorted}", scope.flags());
            let head = format!("{}{columns}", s.header.text(s.scope.copies));
            deliver(&paged(&head, &entries, after.as_deref(), out, "sessions", &command)?, out)
        }
        SessionsOp::Find { pattern, scope, out, fields, role, tool, op, fixed, case_sensitive, max, count, by, after } => {
            let user_side = match role.as_deref() {
                None => None,
                Some("user") => Some(true),
                Some("assistant") => Some(false),
                Some(other) => bail!("--role must be user or assistant, got '{other}'"),
            };
            let q = reader_find::Query {
                re: reader_find::pattern(pattern, *fixed, *case_sensitive)?,
                fields: reader_find::Fields::parse(fields)?,
                user_side,
                tool: tool.clone(),
                op: op.as_deref().map(reader_find::Fields::op).transpose()?,
                max: usize::MAX,
            };
            let s = open(scope)?;
            let found = find::search(s.conn(), &q, s.scope.copies)?;
            let head = format!("{}{}", found.summary(pattern), s.header.left_out());
            if let Some(by) = by {
                let by_day = match by.as_str() {
                    "day" => true,
                    "project" => false,
                    other => bail!("--by must be project or day, got '{other}'"),
                };
                return deliver(&format!("{head}{}", found.totals(by_day, Zone::Local)), out);
            }
            let mut narrow = String::new();
            for (flag, on) in [(" -F", *fixed), (" -s", *case_sensitive)] {
                if on {
                    narrow.push_str(flag);
                }
            }
            if fields != "prose,calls,results" {
                narrow.push_str(&format!(" --in {fields}"));
            }
            if let Some(r) = role {
                narrow.push_str(&format!(" --role {r}"));
            }
            if let Some(t) = tool {
                narrow.push_str(&format!(" --tool {}", shell_word(t)));
            }
            if let Some(o) = op {
                narrow.push_str(&format!(" --op {}", shell_word(o)));
            }
            let more = |sid: &str| format!("ccm session find {sid} {}{narrow}", shell_word(pattern));
            let entries = found.entries(if *count { 0 } else { *max }, Zone::Local, &more);
            let mut command = format!("ccm sessions find {}{}{narrow}", shell_word(pattern), scope.flags());
            if *count {
                command.push_str(" --count");
            } else if *max != 2 {
                command.push_str(&format!(" --max {max}"));
            }
            deliver(&paged(&head, &entries, after.as_deref(), out, "sessions", &command)?, out)
        }
        SessionsOp::Prompts { scope, out, show, after } => {
            let s = open(scope)?;
            let (entries, counts) = prompts::entries(s.conn(), &show.options()?)?;
            let plural = |n: usize, one: &str| format!("{} {one}{}", commas(n), if n == 1 { "" } else { "s" });
            let mut head = plural(counts.prompts, "prompt");
            if counts.answers > 0 {
                head.push_str(&format!(" · {}", plural(counts.answers, "answer")));
            }
            head.push_str(&format!(" in {}, oldest first\n{}\n", plural(counts.sessions, "session"), s.header.left_out()));
            let command = format!("ccm sessions prompts{}{}", scope.flags(), show.flags());
            deliver(&paged(&head, &entries, after.as_deref(), out, "prompts", &command)?, out)
        }
        SessionsOp::Sql { query, scope, out, table: t } => table(&open(scope)?, query, t, out),
        SessionsOp::Schema => {
            print!("{}", report::SCHEMA);
            Ok(())
        }
        SessionsOp::Report { name, scope, out, table: t, sql } => {
            let Some(name) = name else {
                let width = report::REPORTS.iter().map(|r| r.name.len()).max().unwrap_or(0);
                for r in report::REPORTS {
                    println!("{:<width$}  {}", r.name, r.answers);
                }
                println!("run one: ccm sessions report <name> [scope flags] · see its query: --sql");
                return Ok(());
            };
            let names = || report::REPORTS.iter().map(|r| r.name).collect::<Vec<_>>().join(", ");
            let r = report::find(name).with_context(|| format!("no report named '{name}': there are {}", names()))?;
            if *sql {
                println!("{}", r.sql);
                return Ok(());
            }
            table(&open(scope)?, r.sql, t, out)
        }
        SessionsOp::Cache { rebuild, drop, errors } => {
            let dir = cache_dir(cache)?;
            let path = store::db_path(roots, &dir);
            if *drop || *rebuild {
                Store::delete(&path)?;
                if *drop {
                    println!("removed {}", path.display());
                    return Ok(());
                }
            }
            let started = Instant::now();
            let mut st = Store::open(roots, &dir)?;
            let synced = st.sync()?;
            let info = st.info()?;
            if *errors {
                for (path, why) in &info.errors {
                    println!("{path}\n  {why}");
                }
                if info.errors.is_empty() {
                    println!("every session loaded");
                }
                return Ok(());
            }
            let root = |r: &Option<PathBuf>| r.as_ref().map_or_else(|| "(not read)".to_string(), |p| p.display().to_string());
            println!("file      {}", info.path.display());
            println!("claude    {}", root(&roots.claude));
            println!("agy       {}", root(&roots.agy));
            println!("codex     {}", root(&roots.codex));
            println!("size      {:.1} MB", info.bytes as f64 / 1e6);
            let by: Vec<String> = info.providers.iter().map(|(p, n)| format!("{} {p}", commas(*n))).collect();
            println!("sessions  {} ({}) · {} failed to load", commas(info.sessions), by.join(" · "), info.errors.len());
            println!("version   {}", store::VERSION);
            if synced.read + synced.removed > 0 {
                println!(
                    "synced    {} read, {} removed in {:.1} s",
                    commas(synced.read),
                    commas(synced.removed),
                    started.elapsed().as_secs_f64()
                );
            }
            Ok(())
        }
        SessionsOp::Pack { scope, view, dir, target, detail, show, json } => {
            let view = pack::View::parse(view, detail)?;
            let target = parse_tokens(target)?.context("--target needs a token count, e.g. 50k")?;
            let s = open(scope)?;
            let (blocks, unread) = match view {
                pack::View::Prompts => (pack::prompt_blocks(prompts::entries(s.conn(), &show.options()?)?.0), 0),
                _ => pack::rendered_blocks(s.conn(), view, s.scope.copies, Zone::Local)?,
            };
            let chunks = pack::plan(&blocks, target);
            let files = pack::write(&chunks, dir)?;
            if *json {
                let not_read = json!({
                    "subagents": s.header.subagents,
                    "workflows": s.header.workflows,
                    "failed_to_load": s.header.unreadable + unread,
                });
                println!("{}", serde_json::to_string_pretty(&pack::plan_json(view, scope.json(), not_read, &chunks, &files))?);
            } else {
                print!("{}", pack::text(view, &chunks, &files, &s.header.left_out()));
            }
            Ok(())
        }
        SessionsOp::Check { file, fix } => {
            let text = std::fs::read_to_string(file).with_context(|| format!("could not read {}", file.display()))?;
            // A quote is checked where it is, whatever the scope and whether or not the turn is a copy.
            let s = Sessions::open(roots, &cache_dir(cache)?, Scope { copies: true, ..Scope::default() })?;
            let checked = check::check(&mut check::Sources::new(s.conn(), roots), &text)?;
            print!("{}", checked.report);
            if *fix && checked.fixed != text {
                std::fs::write(file, &checked.fixed).with_context(|| format!("could not write {}", file.display()))?;
                println!("rewrote {} · {}", file.display(), fmt_tok(checked.fixed.chars().count()));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(n: usize) -> Vec<Entry> {
        (1..=n).map(|i| Entry { text: format!("entry number {i}\n"), cursor: format!("s{i}") }).collect()
    }

    #[test]
    fn a_cut_page_ends_with_the_command_that_continues_it() {
        let scope = ScopeArgs { project: Some("my app".into()), since: Some("7d".into()), sessions: vec!["59a0dc6a".into()], copies: true, ..Default::default() };
        let command = format!("ccm sessions list{}", scope.flags());
        assert_eq!(command, "ccm sessions list --project 'my app' --since 7d --session 59a0dc6a --copies");

        let out = OutArgs { budget: Some("8".into()), out: None };
        let first = paged("head\n", &entries(5), None, &out, "sessions", &command).unwrap();
        assert_eq!(
            first,
            format!("head\nentry number 1\nentry number 2\n── budget reached: 3 more sessions · continue: {command} --after s2 · or add -o <file> to write it all\n")
        );
        let rest = paged("head\n", &entries(5), Some("s2"), &OutArgs { budget: None, out: Some("f".into()) }, "sessions", &command).unwrap();
        assert_eq!(rest, "head\nentry number 3\nentry number 4\nentry number 5\n");
        assert!(paged("", &entries(2), Some("s9"), &out, "sessions", &command).is_err());
    }

    #[test]
    fn output_is_budgeted_unless_it_goes_to_a_file() {
        assert_eq!(budget(&OutArgs { budget: None, out: None }).unwrap(), Some(DEFAULT_BUDGET));
        assert_eq!(budget(&OutArgs { budget: None, out: Some("f".into()) }).unwrap(), None);
        assert_eq!(budget(&OutArgs { budget: Some("2k".into()), out: Some("f".into()) }).unwrap(), Some(2000));
    }

    #[test]
    fn a_flag_value_is_quoted_when_the_shell_would_split_it() {
        assert_eq!(shell_word("force-push"), "force-push");
        assert_eq!(shell_word("it's|that"), "'it'\\''s|that'");
        assert_eq!(shell_word(""), "''");
        let show = PromptArgs { context: 0, full: true, grep: Some("why do I".into()), after_interrupt: true };
        assert_eq!(show.flags(), " --context 0 --full --grep 'why do I' --after-interrupt");
    }
}
