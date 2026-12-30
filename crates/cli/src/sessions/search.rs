use super::*;

#[derive(Args, Debug)]
pub struct Search {
    /// Case-insensitive regex.
    pattern: String,
    #[command(flatten)]
    pub(super) scope: ScopeArgs,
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
    /// Totals by workspace or by day instead of the hits.
    #[arg(long, value_name = "workspace|day", conflicts_with_all = ["ids", "after", "jsonl", "limit"])]
    by: Option<String>,
    /// Full session IDs, one per line.
    #[arg(long, conflicts_with = "jsonl")]
    ids: bool,
    #[command(flatten)]
    page: Page,
    /// User prompts first, then assistant prose, without tool calls and results.
    #[arg(long, conflicts_with_all = ["op", "tool", "fields"])]
    conversation: bool,
    /// Read whole child documents of the selected sessions, skipping inherited work.
    #[arg(long)]
    tree: bool,
    /// Include nearby conversation turns on each side of a hit.
    #[arg(long, default_value_t = 0)]
    context: usize,
    /// Order by most recent match instead of session start.
    #[arg(long, value_parser = ["recent", "oldest"])]
    sort: Option<String>,
}

impl Search {
    pub(super) fn run(&self, s: &Sessions) -> Result<()> {
        let Self { pattern, scope, out, fields, role, tool, op, fixed, case_sensitive, max, count, by, ids, page, .. } = self;
        let user_side = match role.as_deref() {
            None => None,
            Some("user") => Some(true),
            Some("assistant") => Some(false),
            Some(other) => bail!("--role must be user or assistant, got '{other}'"),
        };
        let q = reader_find::Query {
            re: reader_find::pattern(pattern, *fixed, *case_sensitive)?,
            fields: reader_find::Fields::parse(if self.conversation { "prose" } else { fields })?,
            user_side,
            tool: tool.clone(),
            op: op.as_deref().map(reader_find::Fields::op).transpose()?,
            max: usize::MAX,
        };
        let opts = find::Options {
            conversation: self.conversation,
            recent: self.sort.as_deref() == Some("recent"),
            tree: self.tree,
            context: if *ids || *count || by.is_some() { 0 } else { self.context },
        };
        let found = find::search_with(s.conn(), &q, s.scope.copies, &opts)?;
        let head = format!("{}{}", found.summary(pattern), s.header.coverage(self.tree));
        if *ids {
            eprint!("{head}");
            let mut seen = std::collections::HashSet::new();
            let matches: Vec<_> = found.sessions.iter().filter(|d| !d.hits.is_empty() && seen.insert(d.session.key)).collect();
            let rest = page.sessions(&matches, |d| (d.session.sid.split('/').next().unwrap_or_default(), &d.session.id))?;
            let text = rest.iter().map(|d| format!("{}\n", d.session.id)).collect::<String>();
            return deliver(&text, out);
        }
        if let Some(by) = by {
            let by_day = match by.as_str() {
                "day" => true,
                "workspace" => false,
                other => bail!("--by must be workspace or day, got '{other}'"),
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
        let more =
            |sid: &str| format!("{} find {} {}{narrow}{}", s.header.commands.session, shell_word(sid), shell_word(pattern), if self.conversation { " --in prose" } else { "" });
        let shown = if *count { 0 } else { *max };
        let mut entries = found.entries(shown, Zone::Local, &more);
        if page.jsonl {
            for (e, d) in entries.iter_mut().zip(found.sessions.iter().filter(|s| !s.hits.is_empty())) {
                let hits: Vec<_> = d
                    .hits
                    .iter()
                    .take(shown)
                    .map(|h| {
                        json!({
                            "at": format!("{} {}", e.cursor, h.at), "field": h.field, "text": h.text, "count": h.count
                        })
                    })
                    .collect();
                e.text = json!({"cursor":e.cursor, "id":d.session.id, "workspace":d.session.label, "provider":d.session.provider, "matches":d.matches(), "hits":hits}).to_string();
            }
        }
        let mut command = format!("{} find {}{}{narrow}", s.header.commands.sessions, shell_word(pattern), scope.flags());
        if self.tree {
            command.push_str(" --tree");
        }
        if self.conversation {
            command.push_str(" --conversation");
        }
        if self.context > 0 {
            command.push_str(&format!(" --context {}", self.context));
        }
        if let Some(sort) = &self.sort {
            command.push_str(&format!(" --sort {sort}"));
        }
        if *count {
            command.push_str(" --count");
        } else if *max != 2 {
            command.push_str(&format!(" --max {max}"));
        }
        deliver(&paged(&head, &entries, page, out, if self.tree { "document" } else { "session" }, &command)?, out)
    }
}
