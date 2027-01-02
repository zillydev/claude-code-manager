//! `ccm sessions`: questions across every session, answered from the store in `crates/query`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;

use claude_code_manager_core::session::reader::{chars_for, find as reader_find, fmt_tok};
use claude_code_manager_core::store::paths::{self, Roots};
use claude_code_manager_core::store::{session_meta, spawn_parents};
use claude_code_manager_query::out::{self, commas, plural, Commands, Entry, Zone};
use claude_code_manager_query::{check, find, list, pack, prompts, report, scope, sql, store, Archived, Scope, Sessions, Store};

use crate::{deliver, parse_tokens, OutArgs};
use command::{shell_word, Command};
pub(crate) use command::flag;

mod command;
mod evidence;
mod reports;
mod search;

const DEFAULT_BUDGET: usize = 6000;

/// Which sessions and what span of time a command reads.
#[derive(Args, Debug, Clone, Default)]
pub struct ScopeArgs {
    /// Linked workspaces and legacy sessions under a folder with this repo name.
    #[arg(long)]
    repo: Option<String>,
    /// One workspace by ID, path, name or alias.
    #[arg(long)]
    workspace: Option<String>,
    /// Workspaces registered in this space.
    #[arg(long)]
    space: Option<String>,
    /// Only the sessions one CLI recorded: claude (Claude Code), agy (Antigravity CLI), codex (Codex CLI) or opencode.
    #[arg(long, value_name = "claude|agy|codex|opencode")]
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
    /// Add the IDs from a file written by list or find --ids, one per line.
    #[arg(long, value_name = "FILE")]
    session_file: Option<PathBuf>,
    /// Leave out matching session IDs or prefixes. May repeat.
    #[arg(long = "exclude-session", value_name = "ID")]
    exclude: Vec<String>,
    /// Include the turns a fork or resume copied from another session.
    #[arg(long)]
    copies: bool,
    /// Include the sessions agents spawned as workers with `ccm session spawn`. Without it they are rows of the
    /// children view and part of their owner's rollups; one named by --session is always included.
    #[arg(long)]
    workers: bool,
}

impl ScopeArgs {
    fn scope(&self) -> Result<Scope> {
        let mut sessions = self.sessions.clone();
        if let Some(path) = &self.session_file {
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            let lines = text.lines().map(str::trim).filter(|s| !s.is_empty());
            let before = sessions.len();
            for id in lines {
                if id.split_whitespace().count() != 1 {
                    bail!("{}: expected one session ID per line", path.display());
                }
                sessions.push(id.to_owned());
            }
            if sessions.len() == before {
                bail!("{}: empty session selection", path.display());
            }
        }
        Ok(Scope {
            work: claude_code_manager_core::registry::WorkFilter {
                repo: self.repo.clone(), workspace: self.workspace.clone(), space: self.space.clone(),
            },
            provider: self.provider.clone(),
            since: self.since.as_deref().map(|s| scope::when(s, false)).transpose()?,
            until: self.until.as_deref().map(|s| scope::when(s, true)).transpose()?,
            sessions,
            exclude: self.exclude.clone(),
            copies: self.copies,
            workers: self.workers,
            archived: Archived::default(),
        })
    }

    /// The flags as typed, for the command that continues a page.
    fn flags(&self) -> String {
        let mut out = String::new();
        let mut add = |name: &str, value: &str| out.push_str(&flag(name, value));
        for (name, value) in [("--repo",&self.repo),("--workspace",&self.workspace),("--space",&self.space)] {
            if let Some(v) = value { add(name,v); }
        }
        if let Some(p) = &self.provider {
            add("--provider", p);
        }
        if let Some(s) = &self.since {
            add("--since", s);
        }
        if let Some(u) = &self.until {
            add("--until", u);
        }
        for s in &self.sessions {
            add("--session", s);
        }
        if let Some(path) = &self.session_file {
            add("--session-file", &path.to_string_lossy());
        }
        for id in &self.exclude {
            add("--exclude-session", id);
        }
        if self.copies {
            out.push_str(" --copies");
        }
        if self.workers {
            out.push_str(" --workers");
        }
        out
    }

    fn json(&self, scope: &Scope) -> serde_json::Value {
        json!({ "repo": self.repo, "workspace": self.workspace, "space": self.space, "provider": self.provider, "since": self.since, "until": self.until, "sessions": scope.sessions, "exclude": self.exclude, "copies": self.copies, "workers": self.workers })
    }
}

/// Which of the scope's sessions `list` shows by whether the user archived them.
#[derive(Args, Debug, Clone, Copy, Default)]
pub struct ShelfArgs {
    /// Only archived sessions.
    #[arg(long)]
    archived: bool,
    /// Archived sessions too.
    #[arg(long, conflicts_with = "archived")]
    all: bool,
}

impl ShelfArgs {
    fn scope(self) -> Archived {
        match (self.archived, self.all) {
            (true, _) => Archived::Only,
            (_, true) => Archived::Included,
            _ => Archived::LeftOut,
        }
    }

    fn flags(self) -> &'static str {
        match self.scope() {
            Archived::Only => " --archived",
            Archived::Included => " --all",
            Archived::LeftOut => "",
        }
    }
}

#[derive(Args, Debug, Clone, Default)]
pub struct Page {
    /// Continue after a printed cursor.
    #[arg(long)]
    after: Option<String>,
    /// Maximum entries on this page.
    #[arg(long)]
    limit: Option<std::num::NonZeroUsize>,
    /// One complete JSON object per entry, with totals on stderr.
    #[arg(long)]
    jsonl: bool,
}

#[derive(Args, Debug, Clone)]
pub struct TableArgs {
    /// Characters of each cell in the text output.
    #[arg(long, default_value_t = sql::DEFAULT_WIDTH)]
    width: usize,
    /// Maximum rows to emit.
    #[arg(long)]
    limit: Option<std::num::NonZeroUsize>,
    /// One JSON object per line, with scope totals on stderr.
    #[arg(long, conflicts_with_all = ["json","csv"])]
    jsonl: bool,
    /// JSON array of rows, with scope totals on stderr.
    #[arg(long, conflicts_with = "csv")]
    json: bool,
    /// CSV; cells are not cut. The scope's totals go to stderr.
    #[arg(long)]
    csv: bool,
}

#[derive(Subcommand, Debug)]
pub enum SessionsOp {
    /// One line per session in scope: when it was last active, its prompts, calls and failures, its size. Start here.
    /// Leaves archived sessions out unless one is named by --session; see --archived and --all.
    List {
        #[command(flatten)]
        scope: ScopeArgs,
        #[command(flatten)]
        out: OutArgs,
        /// recent, size, failed or prompts.
        #[arg(long, default_value = "recent")]
        sort: String,
        #[arg(long, conflicts_with_all = ["jsonl", "ids"])]
        json: bool,
        /// Full session IDs, one per line.
        #[arg(long, conflicts_with = "jsonl")]
        ids: bool,
        #[command(flatten)]
        shelf: ShelfArgs,
        #[command(flatten)]
        page: Page,
    },
    /// Search what every session in scope shows: `ccm session find` across sessions, hits grouped by session.
    Find(search::Search),
    /// What the user typed across the scope, each prompt with the end of the reply it answers.
    Prompts {
        #[command(flatten)]
        scope: ScopeArgs,
        #[command(flatten)]
        out: OutArgs,
        #[command(flatten)]
        show: PromptArgs,
        #[command(flatten)]
        page: Page,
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
    Schema { views: Vec<String> },
    /// Compare scoped session activity, models, reply times and delegated work.
    Compare {
        #[command(flatten)]
        scope: ScopeArgs,
        #[command(flatten)]
        out: OutArgs,
        #[command(flatten)]
        table: TableArgs,
    },
    /// A compact retrospective with commands to expand each section.
    Retro(reports::Retro),
    /// A saved query: failures, stops, repeats and more. Without a name, lists them.
    Report(reports::Report),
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
    Check(evidence::Check),
    /// Read several cited turns or calls in one invocation.
    Show(evidence::Show),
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
    fn options(&self, commands: &Commands) -> Result<prompts::Options> {
        Ok(prompts::Options {
            context: self.context,
            full: self.full,
            grep: self.grep.as_deref().map(|p| reader_find::pattern(p, false, false)).transpose()?,
            after_interrupt: self.after_interrupt,
            zone: Zone::Local,
            commands: commands.clone(),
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
            out.push_str(&flag("--grep", p));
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

impl Page {
    fn sessions<'a, T>(&self, rows: &'a [T], keys: impl Fn(&T) -> (&str, &str)) -> Result<&'a [T]> {
        let rest = out::resume_by(rows, self.after.as_deref(), |r| {
            let (sid, id) = keys(r);
            if self.after.as_deref() == Some(id) { id } else { sid }
        })?;
        Ok(self.take(rest))
    }

    fn take<'a, T>(&self, rows: &'a [T]) -> &'a [T] {
        &rows[..self.limit.map_or(rows.len(), |n| rows.len().min(n.get()))]
    }
}

fn lines(rows: &serde_json::Value) -> String {
    rows.as_array().into_iter().flatten().map(|row| format!("{row}\n")).collect()
}

/// `head`, then the entries that fit the budget, then the command that continues. `what` names one entry.
fn paged(head: &str, entries: &[Entry], page: &Page, out: &OutArgs, what: &str, command: &Command) -> Result<String> {
    let rest = out::resume(entries, page.after.as_deref())?;
    let slice = page.take(rest);
    if page.jsonl {
        eprint!("{head}");
        return Ok(slice.iter().map(|entry| format!("{}\n", entry.text)).collect());
    }
    let (body, more) = out::page(slice, budget(out)?);
    let reason = if more.is_some() { "budget" } else { "limit" };
    let more = more.map(|(cursor, n)| (cursor, n + rest.len() - slice.len())).or_else(|| {
        slice.last().filter(|_| rest.len() > slice.len()).map(|e| (e.cursor.as_str(), rest.len() - slice.len()))
    });
    let mut text = format!("{head}{body}");
    if let Some((cursor, left)) = more {
        let limit = page.limit.map(|n| format!(" --limit {n}")).unwrap_or_default();
        let size = out.budget.as_ref().map(|v| flag("--budget", v)).unwrap_or_default();
        let next = command.with(&format!("{limit}{size}{}", flag("--after", cursor)));
        let all = if page.limit.is_some() { "remove --limit and add" } else { "add" };
        let place = if command.ends_in_pattern() { " before --" } else { "" };
        text.push_str(&format!(
            "── {reason} reached: {} · continue: {next} · or {all} -o <file>{place} to write it all\n",
            plural(left, &format!("more {what}"), &format!("more {what}s"))
        ));
    }
    Ok(text)
}

/// `query`'s rows under `head`, which goes to stderr when the rows are for a machine.
fn table(s: &Sessions, head: &str, query: &str, t: &TableArgs, out: &OutArgs) -> Result<()> {
    let result = sql::query_rows(s.conn(), query, sql::TIME_LIMIT, t.limit.map_or(usize::MAX, |n| n.get()))?;
    if t.json || t.csv || t.jsonl {
        eprint!("{head}");
        let text = if t.jsonl { lines(&result.json()?) } else if t.json { serde_json::to_string_pretty(&result.json()?)? + "\n" } else { result.csv() };
        return deliver(&text, out);
    }
    deliver(&format!("{head}{}", result.text(t.width, budget(out)?)), out)
}

pub fn run(roots: &Roots, cache: Option<&Path>, commands: Commands, op: &SessionsOp) -> Result<()> {
    let open_shelf = |args: &ScopeArgs, archived: Archived| {
        let scope = Scope { archived, ..args.scope()? };
        let registry = crate::registry::session_registry(scope.work != Default::default())?;
        let config = paths::default_config_dir();
        let parents = spawn_parents::load(&paths::spawn_parents_json(&config));
        let marks = session_meta::load(&paths::session_meta_json(&config));
        let mut s = Sessions::open_with(roots, &cache_dir(cache)?, scope, &registry, &parents, &marks)?;
        s.header.commands = commands.clone();
        Ok(s)
    };
    let open = |args: &ScopeArgs| open_shelf(args, Archived::default());
    match op {
        SessionsOp::List { scope, out, sort, json, ids, shelf, page } => {
            let s = open_shelf(scope, shelf.scope())?;
            let rows = list::rows(s.conn(), list::Sort::parse(sort)?)?;
            if *json || *ids || page.jsonl {
                eprint!("{}", s.header.text(s.scope.copies));
                let rows = page.sessions(&rows, |row| (&row.sid, &row.id))?;
                let text = if *ids {
                    rows.iter().map(|r| format!("{}\n", r.id)).collect()
                } else if page.jsonl {
                    lines(&list::json(rows))
                } else {
                    serde_json::to_string_pretty(&list::json(rows))? + "\n"
                };
                return deliver(&text, out);
            }
            let (columns, entries) = list::entries(&rows, Zone::Local);
            let sorted = if sort == "recent" { String::new() } else { format!(" --sort {sort}") };
            let command = Command::new(format!("{} list{}{}{sorted}", s.header.commands.sessions, scope.flags(), shelf.flags()));
            let head = format!("{}{columns}", s.header.text(s.scope.copies));
            deliver(&paged(&head, &entries, page, out, "session", &command)?, out)
        }
        SessionsOp::Find(args) => args.run(&open(&args.scope)?),
        SessionsOp::Prompts { scope, out, show, page } => {
            let s = open(scope)?;
            let (entries, counts) = prompts::listing(s.conn(), &show.options(&s.header.commands)?, page.jsonl)?;
            let mut head = plural(counts.prompts, "prompt", "prompts");
            if counts.answers > 0 {
                head.push_str(&format!(" · {}", plural(counts.answers, "answer", "answers")));
            }
            head.push_str(&format!(" in {}, oldest first\n{}\n", plural(counts.sessions, "session", "sessions"), s.header.left_out()));
            let command = Command::new(format!("{} prompts{}{}", s.header.commands.sessions, scope.flags(), show.flags()));
            deliver(&paged(&head, &entries, page, out, "prompt", &command)?, out)
        }
        SessionsOp::Sql { query, scope, out, table: t } => {
            let s = open(scope)?;
            table(&s, &s.header.text(s.scope.copies), query, t, out)
        }
        SessionsOp::Schema { views } => {
            print!("{}", report::schema(views)?);
            Ok(())
        }
        SessionsOp::Report(args) => args.run(open, &commands),
        SessionsOp::Retro(args) => args.run(open),
        SessionsOp::Compare { scope, out, table: t } => {
            let s = open(scope)?;
            table(&s, &s.header.text(s.scope.copies), claude_code_manager_query::analytics::COMPARE, t, out)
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
            println!("opencode  {}", root(&roots.opencode.as_ref().map(|home| home.db.clone())));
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
                pack::View::Prompts => (pack::prompt_blocks(prompts::entries(s.conn(), &show.options(&s.header.commands)?)?.0), 0),
                _ => pack::rendered_blocks(s.conn(), view, s.scope.copies, Zone::Local, &s.header.commands.session)?,
            };
            let chunks = pack::plan(&blocks, target);
            let files = pack::write(&chunks, dir)?;
            if *json {
                let not_read = json!({
                    "subagents": s.header.subagents,
                    "workflows": s.header.workflows,
                    "spawned_workers": s.header.excluded_workers,
                    "failed_to_load": s.header.unreadable + unread,
                });
                println!("{}", serde_json::to_string_pretty(&pack::plan_json(view, scope.json(&s.scope), not_read, &chunks, &files))?);
            } else {
                print!("{}", pack::text(view, &chunks, &files, &s.header.left_out()));
            }
            Ok(())
        }
        SessionsOp::Check(args) => args.run(roots, cache),
        SessionsOp::Show(args) => args.run(roots, &commands),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use claude_code_manager_core::store::Provider;

    use super::*;

    fn entries(n: usize) -> Vec<Entry> {
        (1..=n).map(|i| Entry { text: format!("entry number {i}\n"), cursor: format!("s{i}") }).collect()
    }

    #[test]
    fn a_cut_page_ends_with_the_command_that_continues_it() {
        let scope = ScopeArgs { repo: Some("my app".into()), since: Some("7d".into()), sessions: vec!["59a0dc6a".into()], copies: true, workers: true, ..Default::default() };
        let command = format!("ccm sessions list{}", scope.flags());
        assert_eq!(command, "ccm sessions list --repo 'my app' --since 7d --session 59a0dc6a --copies --workers");

        let out = OutArgs { budget: Some("8".into()), out: None };
        let first = paged("head\n", &entries(5), &Page::default(), &out, "session", &Command::new(command.clone())).unwrap();
        assert_eq!(
            first,
            format!("head\nentry number 1\nentry number 2\n── budget reached: 3 more sessions · continue: {command} --budget 8 --after s2 · or add -o <file> to write it all\n")
        );
        let rest = paged("head\n", &entries(5), &Page { after: Some("s2".into()), ..Page::default() }, &OutArgs { budget: None, out: Some("f".into()) }, "session", &Command::new(command.clone())).unwrap();
        assert_eq!(rest, "head\nentry number 3\nentry number 4\nentry number 5\n");
        assert!(paged("", &entries(2), &Page { after: Some("s9".into()), ..Page::default() }, &out, "session", &Command::new(command.clone())).is_err());
    }

    #[test]
    fn a_command_ending_in_its_pattern_says_to_put_the_file_flag_before_it() {
        let page = Page { limit: std::num::NonZeroUsize::new(1), ..Page::default() };
        let command = Command::search("ccm sessions find".into(), "--tree");
        let text = paged("", &entries(2), &page, &OutArgs { budget: None, out: None }, "session", &command).unwrap();
        assert!(text.contains("continue: ccm sessions find --limit 1 --after s1 -- --tree · or "), "{text}");
        assert!(text.ends_with(" -o <file> before -- to write it all\n"), "{text}");
    }

    #[test]
    fn a_page_that_leaves_one_entry_counts_it_in_the_singular() {
        let page = Page { limit: std::num::NonZeroUsize::new(1), ..Page::default() };
        let left = |n: usize, what: &str| {
            let text = paged("", &entries(n), &page, &OutArgs { budget: None, out: None }, what, &Command::new("ccm sessions list".into())).unwrap();
            text.split_once("reached: ").unwrap().1.split_once(" · ").unwrap().0.to_string()
        };
        assert_eq!([left(2, "session"), left(3, "session"), left(2, "document")], ["1 more session", "2 more sessions", "1 more document"]);
    }

    #[test]
    fn the_provider_flag_names_every_cli_whose_sessions_are_read() {
        let ccm = crate::Cli::command();
        let list = ccm.find_subcommand("sessions").and_then(|sessions| sessions.find_subcommand("list")).unwrap();
        let flag = list.get_arguments().find(|arg| arg.get_long() == Some("provider")).unwrap();
        assert_eq!(flag.get_value_names().unwrap()[0].as_str(), Provider::ALL.map(Provider::as_str).join("|"));
    }

    #[test]
    fn output_is_budgeted_unless_it_goes_to_a_file() {
        assert_eq!(budget(&OutArgs { budget: None, out: None }).unwrap(), Some(DEFAULT_BUDGET));
        assert_eq!(budget(&OutArgs { budget: None, out: Some("f".into()) }).unwrap(), None);
        assert_eq!(budget(&OutArgs { budget: Some("2k".into()), out: Some("f".into()) }).unwrap(), Some(2000));
    }

    #[test]
    fn the_prompt_flags_are_printed_as_typed() {
        let show = PromptArgs { context: 0, full: true, grep: Some("why do I".into()), after_interrupt: true };
        assert_eq!(show.flags(), " --context 0 --full --grep 'why do I' --after-interrupt");
    }
}
