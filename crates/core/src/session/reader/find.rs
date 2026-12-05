//! Search over the rendered conversation: each piece of text is matched once, where the reader shows it.

use anyhow::{bail, Context, Result};
use regex::{Regex, RegexBuilder};

use super::paging::emit_lines;
use super::view::Opts;
use super::tool::WORKFLOW_AGENT;
use super::workflow::is_preview;
use super::{input_text, one_line, op, Doc, Kind, Op, Part, Slice};

/// Which parts of the conversation a search looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fields {
    pub prose: bool,
    pub calls: bool,
    pub results: bool,
}

impl Fields {
    pub const ALL: Fields = Fields { prose: true, calls: true, results: true };

    /// `--op`: what a call does, whichever CLI's tool made it.
    pub fn op(s: &str) -> Result<Op> {
        Op::parse(s).with_context(|| format!("--op takes shell, read, edit, write, ask, agent, workflow, swarm or message, got '{s}'"))
    }

    /// Parse a comma-separated list of `prose`, `calls`, `results`.
    pub fn parse(s: &str) -> Result<Fields> {
        let mut f = Fields { prose: false, calls: false, results: false };
        for name in s.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            match name {
                "prose" => f.prose = true,
                "calls" => f.calls = true,
                "results" => f.results = true,
                other => bail!("--in takes prose, calls and results, got '{other}'"),
            }
        }
        if f == (Fields { prose: false, calls: false, results: false }) {
            bail!("--in needs at least one of prose, calls, results");
        }
        Ok(f)
    }
}

#[derive(Debug, Clone)]
pub struct Query {
    pub re: Regex,
    pub fields: Fields,
    /// `Some(true)` keeps what the user did, `Some(false)` what the assistant did.
    pub user_side: Option<bool>,
    /// Keep only calls whose tool name contains this, ignoring case. Drops prose.
    pub tool: Option<String>,
    /// Keep only calls that do this, whichever CLI's tool made them. Drops prose.
    pub op: Option<Op>,
    /// Hit lines printed at most.
    pub max: usize,
}

pub const DEFAULT_MAX: usize = 40;

pub fn pattern(text: &str, fixed: bool, case_sensitive: bool) -> Result<Regex> {
    let source = if fixed { regex::escape(text) } else { text.to_string() };
    RegexBuilder::new(&source)
        .case_insensitive(!case_sensitive)
        .build()
        .with_context(|| format!("'{text}' is not a valid pattern (pass -F to match it literally)"))
}

/// One piece of text that matched: a turn's prose, a call's input or a call's result.
#[derive(Debug, Clone)]
pub struct Hit {
    /// The turn's ordinal.
    pub turn: usize,
    /// The call's `k`, for a call's input or result.
    pub call: Option<usize>,
    /// The turn's or call's address: `<turn id>` or `<turn id>.<k>`.
    pub at: String,
    /// `prose`, `calls` or `results`.
    pub field: &'static str,
    /// The field's label and the text around the first match: `result  L3 <snippet>`.
    pub text: String,
    /// Matches in that piece of text.
    pub count: usize,
}

impl Hit {
    /// `#n <address> <field> <snippet>`, as `find` prints it.
    pub fn line(&self) -> String {
        format!("#{} {} {}", self.turn, self.at, self.what())
    }

    /// `#n` or `#n.k`: where the hit is, by ordinal.
    pub fn loc(&self) -> String {
        match self.call {
            Some(k) => format!("#{}.{k}", self.turn),
            None => format!("#{}", self.turn),
        }
    }

    /// The field and snippet, with how many times the text matched when more than once.
    pub fn what(&self) -> String {
        if self.count > 1 {
            format!("{}  ×{}", self.text, self.count)
        } else {
            self.text.clone()
        }
    }
}

/// The text around the first match, on one line.
fn snippet(text: &str, start: usize, end: usize) -> String {
    const AROUND: usize = 70;
    let lo = text[..start].char_indices().rev().nth(AROUND - 1).map_or(0, |(i, _)| i);
    let hi = text[end..].char_indices().nth(AROUND).map_or(text.len(), |(i, _)| end + i);
    let mut s = String::new();
    if lo > 0 {
        s.push('…');
    }
    s.push_str(&one_line(&text[lo..hi], usize::MAX));
    if hi < text.len() {
        s.push('…');
    }
    s
}

fn probe(re: &Regex, text: &str) -> Option<(usize, String, usize)> {
    let first = re.find(text)?;
    let line = text[..first.start()].matches('\n').count() + 1;
    Some((re.find_iter(text).count(), snippet(text, first.start(), first.end()), line))
}

/// Every piece of text in `slices` that matches, in conversation order.
pub fn hits(doc: &Doc, slices: &[Slice], q: &Query) -> Vec<Hit> {
    let tool = q.tool.as_deref().map(str::to_lowercase);
    let mut hits: Vec<Hit> = Vec::new();
    for s in slices {
        let turn = &doc.turns[s.turn];
        // A recap restates earlier turns, so a match in it is a duplicate.
        if turn.kind == Kind::Recap || q.user_side.is_some_and(|u| u != turn.kind.is_user_side()) {
            continue;
        }
        for part in &turn.parts[s.lo..s.hi] {
            match part {
                Part::Text(text) if q.fields.prose && tool.is_none() && q.op.is_none() => {
                    if let Some((count, snip, _)) = probe(&q.re, text) {
                        let text = format!("prose   {snip}");
                        hits.push(Hit { turn: turn.n, call: None, at: turn.addr(), field: "prose", text, count });
                    }
                }
                Part::Call(c) => {
                    if tool.as_deref().is_some_and(|t| !c.name.to_lowercase().contains(t)) || q.op.is_some_and(|o| op(&c.name) != Some(o)) {
                        continue;
                    }
                    let hit = |field, text, count| Hit { turn: turn.n, call: Some(c.k), at: format!("{}.{}", turn.addr(), c.k), field, text, count };
                    // A workflow agent's prompt or result can be the run record's ~400-character preview.
                    let preview = |text: &str| if c.name == WORKFLOW_AGENT && is_preview(text) { " (preview)" } else { "" };
                    if q.fields.calls {
                        let input = input_text(&c.name, &c.input);
                        let text = format!("{}: {input}", c.name);
                        if let Some((count, snip, _)) = probe(&q.re, &text) {
                            hits.push(hit("calls", format!("call{}    {snip}", preview(&input)), count));
                        }
                    }
                    if let Some(r) = c.result.as_ref().filter(|_| q.fields.results) {
                        if let Some((count, snip, line)) = probe(&q.re, &r.text) {
                            hits.push(hit("results", format!("result{}  L{line} {snip}", preview(&r.text)), count));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    hits
}

/// `prose N · calls N · results N`: matches by the kind of text they are in.
pub fn tally<'a>(hits: impl IntoIterator<Item = &'a Hit> + Clone) -> String {
    let per = |field: &str| hits.clone().into_iter().filter(|h| h.field == field).map(|h| h.count).sum::<usize>();
    format!("prose {} · calls {} · results {}", per("prose"), per("calls"), per("results"))
}

/// Matches in `slices`, one line per piece of text that matched, in conversation order.
pub fn find(doc: &Doc, slices: &[Slice], q: &Query, o: &Opts) -> String {
    let hits = hits(doc, slices, q);
    if hits.is_empty() {
        return format!("no match for /{}/ in this range\n", q.re.as_str());
    }
    let mut turns: Vec<usize> = hits.iter().map(|h| h.turn).collect();
    turns.dedup();
    let lines = hits.iter().map(Hit::line).collect();
    listing(&hits, &plural(turns.len(), "turn"), lines, q, o, "--in, --tool, --op, --role or --from/--to", "--from/--to")
}

/// `n thing` or `n things`.
pub(super) fn plural(n: usize, thing: &str) -> String {
    format!("{n} {thing}{}", if n == 1 { "" } else { "s" })
}

/// The header (`5 matches in <place> (prose 2 · calls 0 · results 3)`) over the first `--max` of `lines`, one per
/// hit (the caller may leave out the rest), up to the budget. `narrow` says how to see fewer places, `budget` fewer
/// lines.
pub(super) fn listing<'a>(
    hits: impl IntoIterator<Item = &'a Hit> + Clone,
    place: &str,
    lines: Vec<String>,
    q: &Query,
    o: &Opts,
    narrow: &str,
    budget: &str,
) -> String {
    let (total, places) = hits.clone().into_iter().fold((0, 0), |(n, p), h| (n + h.count, p + 1));
    let mut head = format!("{total} match{} in {place} ({})", if total == 1 { "" } else { "es" }, tally(hits));
    if places > q.max {
        head.push_str(&format!(" · first {} of {places} places shown: narrow with {narrow}, or raise --max", q.max));
    }
    let shown = lines.into_iter().take(q.max).map(|l| l + "\n");
    emit_lines(std::iter::once(format!("{head}\n")).chain(shown).collect(), o, "find", budget)
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::super::view::{Detail, Zone, DEFAULT_CAP};
    use super::*;

    fn opts() -> Opts {
        Opts { detail: Detail::Calls, cap: DEFAULT_CAP, budget: None, zone: Zone::Utc, cmd: "ccm session".into(), session: "S".into() }
    }

    fn query(p: &str) -> Query {
        Query { re: pattern(p, false, false).unwrap(), fields: Fields::ALL, user_side: None, tool: None, op: None, max: DEFAULT_MAX }
    }

    fn run(doc: &Doc, q: &Query) -> String {
        find(doc, &doc.slices(None, None).unwrap(), q, &opts())
    }

    #[test]
    fn a_hit_names_where_it_is_and_what_kind_of_text_matched() {
        let doc = sample();
        insta::assert_snapshot!(run(&doc, &query("add")), @r"
        5 matches in 1 turn (prose 2 · calls 0 · results 3)
        #2 b1b1b1b1.1 result  L1 fn add(a: i32, b: i32) -> i32 { a - b }
        #2 b1b1b1b1.2 result  L2 running 1 test test add ... FAILED assertion failed: add(2, 2) == 4  ×2
        #2 b1b1b1b1 prose   Fixed: `add` subtracted instead of adding.  ×2
        ");
    }

    #[test]
    fn fields_role_and_tool_narrow_the_search() {
        let doc = sample();
        let mut q = query("test");
        q.fields = Fields::parse("prose").unwrap();
        let prose = run(&doc, &q);
        assert!(prose.starts_with("2 matches in 2 turns (prose 2 · calls 0 · results 0)"), "{prose}");

        let mut q = query("test");
        q.user_side = Some(true);
        assert!(run(&doc, &q).starts_with("1 match in 1 turn "));

        let mut q = query("lib");
        q.tool = Some("edit".into());
        let edit = run(&doc, &q);
        assert!(edit.contains("#2 b1b1b1b1.3 call    Edit: /work/app/src/lib.rs"), "{edit}");
        assert_eq!(edit.lines().count(), 2);

        let mut q = query("lib");
        q.op = Some(Op::Read);
        let read = run(&doc, &q);
        assert!(read.contains("call    Read: /work/app/src/lib.rs") && !read.contains("Edit:"), "{read}");
    }

    #[test]
    fn a_recap_is_not_searched() {
        let mut l = Lines::new();
        l.user("a1", "the needle is here").compact("d1", "recap mentions the needle too").user("a2", "next");
        let found = run(&l.doc(), &query("needle"));
        assert!(found.starts_with("1 match in 1 turn "), "{found}");
    }

    #[test]
    fn patterns_are_regexes_unless_fixed() {
        let doc = sample();
        assert!(run(&doc, &query("FAILED|abc123")).starts_with("3 matches"));
        let mut q = query("x");
        q.re = pattern("add(2, 2)", true, false).unwrap();
        assert!(run(&doc, &q).starts_with("1 match "));
        assert!(pattern("add(", false, false).is_err());
        q.re = pattern("failed", false, true).unwrap();
        assert!(run(&doc, &q).contains("assertion failed") && !run(&doc, &q).contains("×"));
    }

    #[test]
    fn a_snippet_is_the_text_around_the_first_match() {
        let text = format!("{}needle{}", "a".repeat(200), "b".repeat(200));
        let s = snippet(&text, 200, 206);
        assert_eq!(s.chars().count(), 70 + 6 + 70 + 2);
        assert!(s.starts_with('…') && s.ends_with('…') && s.contains("needle"));
        assert_eq!(snippet("short needle", 6, 12), "short needle");
    }
}
