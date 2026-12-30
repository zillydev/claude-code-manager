//! Saved and composed queries share the same scope and output formats.

use super::*;
use claude_code_manager_query::{analytics, family};

#[derive(Args, Debug)]
pub struct Report {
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
    /// For commands, restrict to this program or subcommand, e.g. git or 'git status'.
    #[arg(long)]
    program: Option<String>,
    /// Group command durations by program (default) or provider. Durations cover whole shell calls.
    #[arg(long, value_parser = ["program", "provider"])]
    by: Option<String>,
    /// For failures, include owned child documents of selected sessions as separate groups.
    #[arg(long, conflicts_with = "sql")]
    tree: bool,
}

impl Report {
    pub(super) fn run(&self, open: impl Fn(&ScopeArgs) -> Result<Sessions>, commands: &Commands) -> Result<()> {
        let name = self.name.as_deref();
        if (self.program.is_some() || self.by.is_some()) && name != Some("commands") {
            bail!("--program and --by apply to report commands");
        }
        if self.tree && name != Some("failures") {
            bail!("--tree applies to report failures");
        }
        let Some(name) = name else {
            let width = report::REPORTS.iter().map(|r| r.name.len()).max().unwrap_or(0);
            println!("{:<width$}  whole shell calls, exit coverage and duration percentiles (--program, --by)", "commands");
            for r in report::REPORTS {
                println!("{:<width$}  {}", r.name, r.answers);
            }
            println!("run one: {} report <name> [scope flags] · see its query: --sql", commands.sessions);
            return Ok(());
        };
        let query = if name == "commands" {
            analytics::commands(self.by.as_deref() == Some("provider"), self.program.as_deref())
        } else {
            let names = || report::REPORTS.iter().map(|r| r.name).collect::<Vec<_>>().join(", ");
            let r = report::find(name).with_context(|| format!("no report named '{name}': choose commands, {}", names()))?;
            r.sql.to_string()
        };
        if self.sql {
            println!("{query}");
            return Ok(());
        }
        let s = open(&self.scope)?;
        if self.tree {
            let unread = family::failures(s.conn())?;
            let mut head = s.header.totals(s.scope.copies) + &s.header.coverage(true);
            if unread > 0 {
                head.push_str(&format!("not searched: {} that could not be read\n", plural(unread, "document", "documents")));
            }
            return table(&s, &head, &report::family_failures(), &self.table, &self.out);
        }
        table(&s, &s.header.text(s.scope.copies), &query, &self.table, &self.out)
    }
}

#[derive(Args, Debug)]
pub struct Retro {
    #[command(flatten)]
    scope: ScopeArgs,
    #[command(flatten)]
    out: OutArgs,
    /// Rows per section.
    #[arg(long, default_value = "3")]
    limit: std::num::NonZeroUsize,
    /// One JSON record per section with rows, coverage and drill-down command.
    #[arg(long)]
    jsonl: bool,
}

impl Retro {
    pub(super) fn run(&self, open: impl Fn(&ScopeArgs) -> Result<Sessions>) -> Result<()> {
        let s = open(&self.scope)?;
        let sections = ["activity", "failures", "silent", "stops", "repeats", "questions", "slow", "delegation"];
        let mut text = s.header.text(s.scope.copies);
        if self.jsonl {
            eprint!("{text}");
            text.clear();
        }
        let mut remaining = budget(&self.out)?.map(|b| chars_for(b).saturating_sub(text.chars().count()));
        for (index, name) in sections.iter().enumerate() {
            let query = report::find(name).context("unknown retrospective section")?.sql;
            let mut result = sql::query(s.conn(), query, sql::TIME_LIMIT)?;
            let total = result.rows.len();
            result.rows.truncate(self.limit.get());
            let more = format!("{} report {name}{}", s.header.commands.sessions, self.scope.flags());
            if self.jsonl {
                text.push_str(&format!("{}\n", json!({"section":name, "total":total, "rows":result.json()?, "more":more})));
                continue;
            }
            let allowance = remaining.map_or(usize::MAX, |n| n / (sections.len() - index));
            let section = loop {
                let mut block = format!("\n{name} · {}/{} · {more}\n", result.rows.len(), total);
                if !result.rows.is_empty() {
                    block.push_str(&result.text(54, None));
                }
                if block.chars().count() <= allowance || result.rows.pop().is_none() {
                    break block;
                }
            };
            if let Some(left) = &mut remaining {
                if section.chars().count() > *left {
                    text.push_str("Budget reached. Increase --budget or use -o for all sections.\n");
                    break;
                }
                *left -= section.chars().count();
            }
            text.push_str(&section);
        }
        deliver(&text, &self.out)
    }
}
