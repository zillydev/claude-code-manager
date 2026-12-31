//! The text each `session` command prints.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use super::about::{self, Kin};
use super::models;
use super::paging::{emit, page, Piece};
pub use super::paging::Frame;
pub use super::paging::LineFilter;
pub use super::touch::{commands, files};
use super::{answer_text, call_summary, chunk, collapse, fmt_tok, input_text, one_line, Addr, Call, Doc, Kind, Op, Part, Slice, Turn, Unit};

/// How much of each tool call `read` shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Prose,
    Calls,
    Results,
    Full,
}

impl Detail {
    pub fn parse(s: &str) -> Result<Detail> {
        Ok(match s {
            "prose" => Detail::Prose,
            "calls" => Detail::Calls,
            "results" => Detail::Results,
            "full" => Detail::Full,
            other => bail!("--detail must be prose, calls, results or full, got '{other}'"),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Detail::Prose => "prose",
            Detail::Calls => "calls",
            Detail::Results => "results",
            Detail::Full => "full",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Zone {
    Local,
    Utc,
}

pub const DEFAULT_CAP: usize = 1500;
pub const DEFAULT_BUDGET: usize = 6000;
pub const DEFAULT_PREVIEW: usize = 140;
const PROMPT_CAP: usize = 600;

#[derive(Debug, Clone)]
pub struct Opts {
    pub detail: Detail,
    /// Characters of each tool input and result shown at `Detail::Results`.
    pub cap: usize,
    /// Output limit in estimated tokens; `None` prints everything.
    pub budget: Option<usize>,
    pub zone: Zone,
    /// The command prefix that continuation hints are written with, e.g. `ccm session`.
    pub cmd: String,
    /// How those hints name the session.
    pub session: String,
}

impl Opts {
    fn with_detail(&self, detail: Detail) -> Opts {
        Opts { detail, budget: None, ..self.clone() }
    }
}

pub(super) fn chars(s: &str) -> usize {
    s.chars().count()
}

pub(super) fn stamp(zone: Zone, t: Option<DateTime<Utc>>, fmt: &str) -> String {
    match (t, zone) {
        (None, _) => String::new(),
        (Some(t), Zone::Utc) => t.format(fmt).to_string(),
        (Some(t), Zone::Local) => t.with_timezone(&chrono::Local).format(fmt).to_string(),
    }
}

pub(super) fn commas(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(super) fn line_count(n: usize) -> String {
    format!("{} line{}", commas(n), if n == 1 { "" } else { "s" })
}

fn indent(s: &str) -> String {
    let mut out = String::new();
    for line in s.lines() {
        out.push_str("    ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// `"41 calls: Bash 20 · Edit 12 · Read 9 · +3 more"`, or empty for a turn without calls.
fn tally<'a>(calls: impl Iterator<Item = &'a Call>) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for c in calls {
        *counts.entry(c.name.as_str()).or_default() += 1;
    }
    let total: usize = counts.values().sum();
    if total == 0 {
        return String::new();
    }
    let mut by_count: Vec<(&str, usize)> = counts.into_iter().collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut names: Vec<String> = by_count.iter().take(4).map(|(n, c)| format!("{n} {c}")).collect();
    if by_count.len() > 4 {
        names.push(format!("+{} more", by_count.len() - 4));
    }
    format!("{total} call{}: {}", if total == 1 { "" } else { "s" }, names.join(" · "))
}

fn header(doc: &Doc, u: &Unit, o: &Opts) -> String {
    let turn = &doc.turns[u.turn];
    let mut h = format!("── #{} {}", turn.n, turn.kind.label());
    if !turn.id.is_empty() {
        h.push_str(&format!(" {}", turn.id));
    }
    let when = stamp(o.zone, turn.ts, "%m-%d %H:%M");
    if !when.is_empty() {
        h.push_str(&format!(" · {when}"));
    }
    let n = turn.call_count();
    if turn.kind == Kind::Assistant && n > 0 {
        if o.detail == Detail::Prose {
            h.push_str(&format!(" · {}", tally(turn.calls())));
        } else {
            h.push_str(&format!(" · {n} call{}", if n == 1 { "" } else { "s" }));
        }
    }
    if u.lo > 0 {
        if let Some(k) = u.call {
            h.push_str(&format!(" · from call {k}"));
        }
    }
    h.push('\n');
    h
}

/// What a call's result amounts to, on one line.
fn status(c: &Call) -> String {
    let Some(r) = &c.result else { return "(no result)".to_string() };
    let images = match r.images {
        0 => String::new(),
        1 => " +1 image".to_string(),
        n => format!(" +{n} images"),
    };
    let size = chars(&r.text);
    if c.failed() {
        let first = r.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        return format!("ERROR {}: {}{images}", fmt_tok(size), one_line(first, 160));
    }
    let flat = one_line(&r.text.trim().replace('\n', " ⏎ "), 101);
    if flat.is_empty() {
        format!("ok{images}")
    } else if chars(&flat) <= 100 {
        format!("{flat}{images}")
    } else {
        format!("{}{images}", fmt_tok(size))
    }
}

/// `text` whole, or its head and tail around a marker that says how much was cut and how to get it.
fn capped(text: &str, cap: Option<usize>, fetch: &str) -> String {
    let total = chars(text);
    let Some(cap) = cap.filter(|c| total > *c) else { return text.to_string() };
    let head_len = cap * 2 / 3;
    let tail_len = cap - head_len;
    let head_end = text.char_indices().nth(head_len).map_or(text.len(), |(i, _)| i);
    let tail_start = text.char_indices().nth(total - tail_len).map_or(text.len(), |(i, _)| i);
    // Cut at a line break when one is close, so neither side ends mid-line.
    let head = match text[..head_end].rfind('\n') {
        Some(i) if head_end - i < head_len / 4 => &text[..i],
        _ => &text[..head_end],
    };
    let tail = match text[tail_start..].find('\n') {
        Some(i) if i < tail_len / 4 => &text[tail_start + i + 1..],
        _ => &text[tail_start..],
    };
    let cut = total - chars(head) - chars(tail);
    format!("{head}\n…[+{} · {fetch}]\n{tail}", fmt_tok(cut).trim_start_matches('~'))
}

fn render_call(turn: &Turn, c: &Call, mark: &str, o: &Opts) -> String {
    let summary = call_summary(&c.name, &c.input);
    match o.detail {
        Detail::Prose => String::new(),
        Detail::Calls => format!("▸{} {}: {} → {}{mark}\n", c.k, c.name, summary, status(c)),
        Detail::Results | Detail::Full => {
            let cap = (o.detail == Detail::Results).then_some(o.cap);
            let fetch = format!("{} show {} {}.{}", o.cmd, o.session, turn.addr(), c.k);
            let mut out = format!("▸{} {}: {}{mark}\n", c.k, c.name, summary);
            let input = input_text(&c.name, &c.input);
            if input.contains('\n') || summary.contains('…') {
                out.push_str(&indent(&capped(&input, cap, &fetch)));
            }
            match &c.result {
                None => out.push_str("  → (no result)\n"),
                Some(r) => {
                    let err = if c.failed() { "ERROR · " } else { "" };
                    let images = if r.images > 0 { format!(" · {} image(s)", r.images) } else { String::new() };
                    out.push_str(&format!("  → {err}{}{images}\n", fmt_tok(chars(&r.text))));
                    out.push_str(&indent(&capped(&r.text, cap, &fetch)));
                }
            }
            out
        }
    }
}

fn render_unit(doc: &Doc, u: &Unit, o: &Opts) -> String {
    let turn = &doc.turns[u.turn];
    let mut out = String::new();
    for part in &turn.parts[u.lo..u.hi] {
        match part {
            Part::Text(t) if turn.kind == Kind::Recap && o.detail != Detail::Full => {
                out.push_str(&format!(
                    "[compaction recap, {} · {} show {} {}]\n",
                    fmt_tok(chars(t)),
                    o.cmd,
                    o.session,
                    turn.addr()
                ));
            }
            Part::Text(t) => {
                out.push_str(t.trim());
                out.push('\n');
            }
            Part::Note(t) => {
                if o.detail == Detail::Full {
                    out.push_str(&format!("∴ {}\n", t.trim()));
                }
            }
            Part::Image => out.push_str("[image]\n"),
            Part::Call(c) => out.push_str(&render_call(turn, c, doc.origin.marks.spawn(turn.n, c.k), o)),
        }
    }
    out
}

/// The text of each unit, with a turn header on the first unit of every turn.
pub(super) fn unit_texts(doc: &Doc, units: &[Unit], o: &Opts) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(units.len());
    for (i, u) in units.iter().enumerate() {
        let mut s = String::new();
        if i == 0 || units[i - 1].turn != u.turn {
            s.push_str(&header(doc, u, o));
        }
        s.push_str(&render_unit(doc, u, o));
        if u.hi == doc.turns[u.turn].parts.len() {
            s.push('\n');
        }
        out.push(s);
    }
    out
}

fn range_flags(doc: &Doc, to: Option<Addr>) -> String {
    to.map(|a| format!(" --to {}", doc.addr_str(a))).unwrap_or_default()
}

/// The conversation in `slices` as text.
pub fn read(doc: &Doc, slices: &[Slice], to: Option<Addr>, o: &Opts) -> String {
    read_framed(doc, slices, to, o, &Frame::default())
}

/// [`read`] inside `frame`.
pub fn read_framed(doc: &Doc, slices: &[Slice], to: Option<Addr>, o: &Opts, frame: &Frame) -> String {
    let units = doc.units(slices);
    let texts = unit_texts(doc, &units, o);
    let pieces: Vec<Piece> = units
        .iter()
        .zip(texts)
        .map(|(u, text)| {
            let turn = &doc.turns[u.turn];
            let whole = match u.call {
                Some(k) => format!("{}.{k}", turn.addr()),
                None => turn.addr(),
            };
            Piece { text, start: doc.unit_start(u), n: turn.n, last: turn.n, whole }
        })
        .collect();
    let mut flags = range_flags(doc, to);
    if o.detail != Detail::Calls {
        flags.push_str(&format!(" --detail {}", o.detail.name()));
    }
    if o.detail == Detail::Results && o.cap != DEFAULT_CAP {
        flags.push_str(&format!(" --cap {}", o.cap));
    }
    emit(collapse::fold(doc, pieces, o, true), frame, o, "read", &flags)
}

/// Every character a turn holds: its text, tool inputs and tool results.
fn turn_chars(turn: &Turn) -> usize {
    turn.parts
        .iter()
        .map(|p| match p {
            Part::Text(t) | Part::Note(t) => chars(t),
            Part::Image => 0,
            Part::Call(c) => chars(&input_text(&c.name, &c.input)) + c.result.as_ref().map_or(0, |r| chars(&r.text)),
        })
        .sum()
}

/// The entry for `run`: one turn, or the consecutive assistant turns of one reply.
fn outline_entry(run: &[&Turn], preview: usize, o: &Opts) -> String {
    let turn = run[0];
    let when = stamp(o.zone, turn.ts, "%m-%d %H:%M");
    let id = if turn.id.is_empty() { "-" } else { turn.id.as_str() };
    let span = match run.last() {
        Some(last) if last.n != turn.n => format!("#{}–#{}", turn.n, last.n),
        _ => format!("#{}", turn.n),
    };
    let head = format!("{span} {} {id} {when}", turn.kind.label());
    let size: usize = run.iter().map(|t| turn_chars(t)).sum();
    match turn.kind {
        Kind::Assistant => {
            let calls = || run.iter().flat_map(|t| t.calls());
            let failed = calls().filter(|c| c.failed()).count();
            let mut facts: Vec<String> = Vec::new();
            let t = tally(calls());
            if !t.is_empty() {
                facts.push(t);
            }
            if failed > 0 {
                facts.push(format!("{failed} failed"));
            }
            facts.push(fmt_tok(size));
            let mut out = format!("{head}  {}\n", facts.join(" · "));
            let last = run.iter().rev().flat_map(|t| t.parts.iter().rev()).find_map(|p| match p {
                Part::Text(t) => Some(t.as_str()),
                _ => None,
            });
            if let Some(last) = last {
                out.push_str(&format!("     ⟶ {}\n", one_line(last, preview)));
            }
            out
        }
        Kind::Recap => format!("{head}  {}\n", fmt_tok(size)),
        Kind::Bash | Kind::Task => {
            let c = turn.calls().next();
            let what = c.map(|c| call_summary(&c.name, &c.input)).unwrap_or_default();
            let size = c.and_then(|c| c.result.as_ref()).map_or(0, |r| chars(&r.text));
            let bang = if turn.kind == Kind::Bash { "! " } else { "" };
            format!("{head}  {bang}{} · {}\n", one_line(&what, preview), fmt_tok(size))
        }
        _ => {
            let images = turn.parts.iter().filter(|p| matches!(p, Part::Image)).count();
            let images = if images > 0 { format!(" [{images} image(s)]") } else { String::new() };
            format!("{head}  {}{images}\n", one_line(&turn.prose(), preview))
        }
    }
}

/// One entry per prompt and per reply: what the user asked, and for a reply (all its
/// consecutive assistant turns) its tools, size and closing text.
pub fn outline(doc: &Doc, slices: &[Slice], to: Option<Addr>, preview: usize, o: &Opts) -> String {
    outline_framed(doc, slices, to, preview, o, &Frame::default())
}

/// [`outline`] inside `frame`.
pub fn outline_framed(doc: &Doc, slices: &[Slice], to: Option<Addr>, preview: usize, o: &Opts, frame: &Frame) -> String {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut segment = 0usize;
    let mut i = 0usize;
    while i < slices.len() {
        let turn = &doc.turns[slices[i].turn];
        let mut j = i + 1;
        if turn.kind == Kind::Assistant {
            let same_reply = |t: &Turn| t.kind == Kind::Assistant && t.segment == turn.segment;
            while slices.get(j).is_some_and(|s| same_reply(&doc.turns[s.turn])) {
                j += 1;
            }
        }
        let run: Vec<&Turn> = slices[i..j].iter().map(|s| &doc.turns[s.turn]).collect();
        let mut text = String::new();
        if doc.segments > 1 && turn.segment != segment {
            text.push_str(&format!("── segment {}/{} ──\n", turn.segment, doc.segments));
        }
        segment = turn.segment;
        text.push_str(&outline_entry(&run, preview, o));
        pieces.push(Piece { text, start: turn.addr(), n: turn.n, last: run[run.len() - 1].n, whole: turn.addr() });
        i = j;
    }
    let mut flags = range_flags(doc, to);
    if preview != DEFAULT_PREVIEW {
        flags.push_str(&format!(" --preview {preview}"));
    }
    emit(collapse::fold(doc, pieces, o, false), frame, o, "outline", &flags)
}

/// What the user typed: prompts, slash and `!` commands, and answers to the assistant's questions.
pub fn prompts(doc: &Doc, slices: &[Slice], to: Option<Addr>, full: bool, o: &Opts) -> String {
    let cut = |text: &str, fetch: String| {
        if full {
            text.trim().to_string()
        } else {
            capped(text.trim(), Some(PROMPT_CAP), &fetch)
        }
    };
    let mut pieces: Vec<Piece> = Vec::new();
    for s in slices {
        let turn = &doc.turns[s.turn];
        let when = stamp(o.zone, turn.ts, "%m-%d %H:%M");
        let show = format!("{} show {} {}", o.cmd, o.session, turn.addr());
        let mut text = String::new();
        match turn.kind {
            Kind::User | Kind::Command => {
                let images = turn.parts.iter().filter(|p| matches!(p, Part::Image)).count();
                text.push_str(&format!("#{} {} {when}\n{}\n", turn.n, turn.addr(), cut(&turn.prose(), show)));
                if images > 0 {
                    text.push_str(&format!("[{images} image(s)]\n"));
                }
            }
            Kind::Bash => {
                let cmd = turn.calls().next().map(|c| input_text(&c.name, &c.input)).unwrap_or_default();
                text.push_str(&format!("#{} {} {when}\n! {}\n", turn.n, turn.addr(), cut(&cmd, show)));
            }
            Kind::Assistant => {
                for c in turn.calls().filter(|c| c.op() == Some(Op::Ask)) {
                    if let Some(said) = answer_text(c).filter(|said| !said.trim().is_empty()) {
                        let addr = format!("{}.{}", turn.addr(), c.k);
                        let fetch = format!("{} show {} {addr}", o.cmd, o.session);
                        text.push_str(&format!("#{} {addr} answer\n{}\n", turn.n, cut(&said, fetch)));
                    }
                }
            }
            _ => {}
        }
        if !text.is_empty() {
            text.push('\n');
            pieces.push(Piece { text, start: turn.addr(), n: turn.n, last: turn.n, whole: turn.addr() });
        }
    }
    if pieces.is_empty() {
        return "no prompts in this range\n".to_string();
    }
    let mut flags = range_flags(doc, to);
    if full {
        flags.push_str(" --full");
    }
    emit(pieces, &Frame::default(), o, "prompts", &flags)
}

/// One turn in full, or one tool call's input and result.
pub fn show(doc: &Doc, addr: Addr, filter: &LineFilter, o: &Opts) -> Result<String> {
    let turn = &doc.turns[addr.turn];
    let Some(k) = addr.call else {
        if filter.lines.is_some() || filter.grep.is_some() {
            bail!("--lines and --grep apply to one tool call's result: address it as {}.<k>", turn.addr());
        }
        let whole = Addr { turn: addr.turn, call: None };
        let slices = doc.slices(Some(whole), Some(whole))?;
        return Ok(read(doc, &slices, Some(whole), &Opts { detail: Detail::Full, ..o.clone() }));
    };
    let Some(c) = turn.calls().find(|c| c.k == k) else { bail!("{} has no call {k}", turn.addr()) };
    let me = format!("{}.{k}", turn.addr());
    let mark = doc.origin.marks.spawn(turn.n, k);
    let mut out = format!("── #{} {} {} · call {k} of {} · {}{mark}", turn.n, turn.kind.label(), turn.addr(), turn.call_count(), c.name);
    let when = stamp(o.zone, turn.ts, "%m-%d %H:%M");
    if !when.is_empty() {
        out.push_str(&format!(" · {when}"));
    }
    out.push('\n');
    let filtered = filter.lines.is_some() || filter.grep.is_some();
    if !filtered {
        let input = input_text(&c.name, &c.input);
        out.push_str(&format!("input · {} · {}:\n", fmt_tok(chars(&input)), line_count(input.lines().count())));
        out.push_str(&indent(&input));
    }
    let Some(r) = &c.result else {
        out.push_str("result: (no result)\n");
        return Ok(out);
    };
    let err = if c.failed() { " · ERROR" } else { "" };
    let images = if r.images > 0 { format!(" · {} image(s)", r.images) } else { String::new() };
    out.push_str(&format!("result{err} · {} · {}{images}:\n", fmt_tok(chars(&r.text)), line_count(r.text.lines().count())));

    page(out, &r.text, filter, o, &me)
}

/// Characters `read` prints for the whole session at `detail`.
pub fn read_chars(doc: &Doc, detail: Detail, o: &Opts) -> usize {
    let units = doc.units(&doc.slices(None, None).unwrap_or_default());
    unit_texts(doc, &units, &o.with_detail(detail)).iter().map(|t| chars(t)).sum()
}

fn sizes(doc: &Doc, o: &Opts) -> [(Detail, usize); 4] {
    let units = doc.units(&doc.slices(None, None).unwrap_or_default());
    [Detail::Prose, Detail::Calls, Detail::Results, Detail::Full].map(|d| {
        let total: usize = unit_texts(doc, &units, &o.with_detail(d)).iter().map(|t| chars(t)).sum();
        (d, total)
    })
}

struct Facts {
    span: Option<(DateTime<Utc>, DateTime<Utc>)>,
    prompts: usize,
    calls: usize,
    failed: usize,
    tools: Vec<(String, usize)>,
    sizes: [(Detail, usize); 4],
    chunks: usize,
}

fn facts(doc: &Doc, o: &Opts) -> Facts {
    let stamps: Vec<DateTime<Utc>> = doc.turns.iter().filter_map(|t| t.ts).collect();
    let mut tools: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failed = 0usize;
    for c in doc.model_calls() {
        *tools.entry(c.name.as_str()).or_default() += 1;
        failed += usize::from(c.failed());
    }
    let mut tools: Vec<(String, usize)> = tools.into_iter().map(|(n, c)| (n.to_string(), c)).collect();
    tools.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let all = doc.slices(None, None).unwrap_or_default();
    Facts {
        span: stamps.iter().min().copied().zip(stamps.iter().max().copied()),
        prompts: doc.turns.iter().filter(|t| t.kind == Kind::User).count(),
        calls: tools.iter().map(|(_, c)| c).sum(),
        failed,
        tools,
        sizes: sizes(doc, o),
        chunks: chunk::plan(doc, &all, &o.with_detail(Detail::Calls), chunk::DEFAULT_TARGET).len(),
    }
}

/// How big the session is and how to read it.
pub fn info(doc: &Doc, kin: &Kin, o: &Opts) -> String {
    let f = facts(doc, o);
    let mut out = format!(
        "session  {}\n{}provider {}\ntitle    {}\n",
        doc.session_id,
        about::origin(doc, o),
        doc.provider.as_str(),
        one_line(&doc.title, 100)
    );
    let project: Vec<&str> = [doc.cwd.as_deref(), doc.git_branch.as_deref()].into_iter().flatten().collect();
    if !project.is_empty() {
        out.push_str(&format!("project  {}\n", project.join(" · ")));
    }
    if let Some(parent) = &doc.forked_from {
        out.push_str(&format!("forked   {parent} · earlier turns: {} read {parent}\n", o.cmd));
    }
    if let Some((a, b)) = f.span {
        let fmt = "%Y-%m-%d %H:%M";
        out.push_str(&format!("span     {} → {}\n", stamp(o.zone, Some(a), fmt), stamp(o.zone, Some(b), fmt)));
    }
    let mut turns = format!("turns    {} ({} prompts) · {} tool calls", commas(doc.turns.len()), commas(f.prompts), commas(f.calls));
    if f.failed > 0 {
        turns.push_str(&format!(", {} failed", commas(f.failed)));
    }
    if doc.segments > 1 {
        turns.push_str(&format!(" · {} compaction{}", doc.segments - 1, if doc.segments == 2 { "" } else { "s" }));
    }
    out.push_str(&turns);
    out.push('\n');
    if !f.tools.is_empty() {
        let mut names: Vec<String> = f.tools.iter().take(6).map(|(n, c)| format!("{n} {c}")).collect();
        if f.tools.len() > 6 {
            names.push(format!("+{} more", f.tools.len() - 6));
        }
        out.push_str(&format!("tools    {}\n", names.join(" · ")));
    }
    out.push_str(&models::line(doc));
    out.push_str(&about::children(kin, o));
    if doc.abandoned > 0 {
        out.push_str(&format!("not read {} message{} on abandoned branches\n", commas(doc.abandoned), if doc.abandoned == 1 { "" } else { "s" }));
    }
    let size_of = |d: Detail| f.sizes.iter().find(|(x, _)| *x == d).map_or(0, |(_, n)| *n);
    out.push_str(&format!(
        "sizes    read --detail prose {} · calls {} · results {} · full {}   (file {:.1} MB)\n",
        fmt_tok(size_of(Detail::Prose)),
        fmt_tok(size_of(Detail::Calls)),
        fmt_tok(size_of(Detail::Results)),
        fmt_tok(size_of(Detail::Full)),
        doc.file_bytes as f64 / 1e6
    ));

    if doc.segments > 1 {
        out.push_str("\nsegments\n");
        let calls = o.with_detail(Detail::Calls);
        for seg in 1..=doc.segments {
            let turns: Vec<&Turn> = doc.turns.iter().filter(|t| t.segment == seg).collect();
            let (Some(first), Some(last)) = (turns.first(), turns.last()) else { continue };
            let from = Addr { turn: first.n - 1, call: None };
            let to = Addr { turn: last.n - 1, call: None };
            let units = doc.units(&doc.slices(Some(from), Some(to)).unwrap_or_default());
            let size: usize = unit_texts(doc, &units, &calls).iter().map(|t| chars(t)).sum();
            let opening = turns.iter().find(|t| t.kind == Kind::User).map(|t| one_line(&t.prose(), 70)).unwrap_or_default();
            out.push_str(&format!(
                "  {seg}  #{}–#{}  {} → {}  {}  {opening}\n",
                first.n,
                last.n,
                stamp(o.zone, first.ts, "%m-%d %H:%M"),
                stamp(o.zone, last.ts, "%m-%d %H:%M"),
                fmt_tok(size)
            ));
        }
    }

    let (cmd, s) = (&o.cmd, &o.session);
    let calls = size_of(Detail::Calls);
    out.push('\n');
    if calls <= DEFAULT_BUDGET * 4 {
        out.push_str(&format!("next     the whole session fits one call: {cmd} read {s}\n"));
    } else if calls <= 40_000 * 4 {
        out.push_str(&format!(
            "next     for one fact: {cmd} find {s} <pattern>, then {cmd} show {s} <id>\n         to read it all ({}): {cmd} read {s} -o <file>, then Read the file\n",
            fmt_tok(calls)
        ));
    } else {
        out.push_str(&format!(
            "next     too large to read whole ({} at --detail calls)\n         locate: {cmd} prompts {s} · {cmd} outline {s} · {cmd} find {s} <pattern>; fetch: {cmd} show {s} <id>\n         a question about the whole session: {cmd} chunks {s} → {} chunks of about {}K tok\n",
            fmt_tok(calls),
            f.chunks,
            chunk::DEFAULT_TARGET / 1000
        ));
    }
    out
}

pub fn info_json(doc: &Doc, kin: &Kin, o: &Opts) -> Value {
    let f = facts(doc, o);
    let sizes: serde_json::Map<String, Value> =
        f.sizes.iter().map(|(d, n)| (d.name().to_string(), json!(super::tok(*n)))).collect();
    json!({
        "session": doc.session_id,
        "kind": doc.origin.kind.as_str(),
        "origin": about::origin_json(doc),
        "provider": doc.provider.as_str(),
        "title": doc.title,
        "path": doc.path,
        "cwd": doc.cwd,
        "git_branch": doc.git_branch,
        "forked_from": doc.forked_from,
        "models": doc.models,
        "efforts": models::efforts_json(doc),
        "first": f.span.map(|s| s.0),
        "last": f.span.map(|s| s.1),
        "turns": doc.turns.len(),
        "prompts": f.prompts,
        "tool_calls": f.calls,
        "failed_calls": f.failed,
        "segments": doc.segments,
        "tools": f.tools.iter().map(|(n, c)| json!({ "name": n, "count": c })).collect::<Vec<_>>(),
        "children": about::children_json(kin),
        "not_read": { "abandoned_messages": doc.abandoned },
        "tokens": sizes,
        "chunks_at_default_target": f.chunks,
        "file_bytes": doc.file_bytes,
    })
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use super::super::testkit::*;
    use super::*;

    fn opts(detail: Detail) -> Opts {
        Opts { detail, cap: DEFAULT_CAP, budget: None, zone: Zone::Utc, cmd: "ccm session".into(), session: "S".into() }
    }

    fn all(doc: &Doc) -> Vec<Slice> {
        doc.slices(None, None).unwrap()
    }

    #[test]
    fn read_at_calls_detail_is_prose_plus_one_line_per_call() {
        let doc = sample();
        insta::assert_snapshot!(read(&doc, &all(&doc), None, &opts(Detail::Calls)), @r"
        ── #1 user a1a1a1a1 · 03-01 10:00
        fix the failing test

        ── #2 assistant b1b1b1b1 · 03-01 10:01 · 3 calls
        Looking at the test first.
        ▸1 Read: /work/app/src/lib.rs → fn add(a: i32, b: i32) -> i32 { a - b }
        ▸2 Bash: cargo test → ERROR ~17 tok: running 1 test
        The operator is wrong.
        ▸3 Edit: /work/app/src/lib.rs → The file has been updated.
        Fixed: `add` subtracted instead of adding.

        ── #3 user a2a2a2a2 · 03-01 10:08
        thanks, now commit it

        ── #4 assistant b5b5b5b5 · 03-01 10:09
        Committed as abc123.
        ");
    }

    #[test]
    fn a_short_result_is_shown_inline_with_its_line_breaks_marked() {
        let mut l = Lines::new();
        l.user("a1", "go").assistant("b1", "", &[("t1", "Bash", serde_json::json!({ "command": "check" }))]).result(
            "c1",
            "t1",
            "old: ignored\nnew: kept\n",
            false,
        );
        let doc = l.doc();
        let text = read(&doc, &all(&doc), None, &opts(Detail::Calls));
        assert!(text.contains("▸1 Bash: check → old: ignored ⏎ new: kept\n"), "{text}");
    }

    #[test]
    fn read_at_prose_detail_tallies_the_calls_in_the_header() {
        let doc = sample();
        let text = read(&doc, &all(&doc), None, &opts(Detail::Prose));
        assert!(text.contains("── #2 assistant b1b1b1b1 · 03-01 10:01 · 3 calls: Bash 1 · Edit 1 · Read 1\n"));
        assert!(!text.contains('▸'));
        assert!(text.contains("The operator is wrong.\nFixed:"));
    }

    #[test]
    fn read_at_results_detail_shows_inputs_and_results() {
        let doc = sample();
        let from = doc.resolve("2.2").unwrap();
        let to = doc.resolve("2").unwrap();
        let text = read(&doc, &doc.slices(Some(from), Some(to)).unwrap(), Some(to), &opts(Detail::Results));
        insta::assert_snapshot!(text, @r"
        ── #2 assistant b1b1b1b1 · 03-01 10:01 · 3 calls · from call 2
        ▸2 Bash: cargo test
          → ERROR · ~17 tok
            running 1 test
            test add ... FAILED
            assertion failed: add(2, 2) == 4
        The operator is wrong.
        ▸3 Edit: /work/app/src/lib.rs
            /work/app/src/lib.rs
            --- old
            a - b
            +++ new
            a + b
          → ~7 tok
            The file has been updated.
        Fixed: `add` subtracted instead of adding.
        ");
    }

    #[test]
    fn a_long_result_keeps_its_head_and_tail_and_says_how_to_get_the_rest() {
        let mut l = Lines::new();
        let body: String = (1..=400).map(|i| format!("line {i}\n")).collect();
        l.user("a1", "go").assistant("b1", "", &[("t1", "Bash", serde_json::json!({ "command": "seq" }))]).result("c1", "t1", &body, false);
        let doc = l.doc();
        let mut o = opts(Detail::Results);
        o.cap = 300;
        let text = read(&doc, &all(&doc), None, &o);
        assert!(text.contains("    line 1\n"));
        assert!(text.contains("    line 400\n"));
        assert!(!text.contains("line 200\n"));
        assert!(text.contains(" tok · ccm session show S b1b1b1b1.1]"), "{text}");
        // The calls view gives the size instead of the text.
        assert!(read(&doc, &all(&doc), None, &opts(Detail::Calls)).contains("▸1 Bash: seq → ~"));
    }

    #[test]
    fn the_budget_stops_at_a_call_and_names_the_continuation() {
        let doc = sample();
        let mut o = opts(Detail::Calls);
        o.budget = Some(70);
        let text = read(&doc, &all(&doc), None, &o);
        let footer = text.lines().last().unwrap();
        assert!(footer.starts_with("── budget reached: #1–#2 shown"), "{footer}");
        assert!(footer.contains("continue: ccm session read S --from b1b1b1b1.3 "), "{footer}");
        assert!(text.contains("▸2 Bash") && !text.contains("▸3 Edit"));

        // Following the continuation prints the rest: together they are the whole read.
        let from = doc.resolve("b1b1b1b1.3").unwrap();
        o.budget = None;
        let rest = read(&doc, &doc.slices(Some(from), None).unwrap(), None, &o);
        let whole = read(&doc, &all(&doc), None, &o);
        let body = text.rsplit_once("── budget reached").unwrap().0;
        let rest_body = rest.split_once('\n').unwrap().1;
        assert_eq!(format!("{body}{rest_body}"), whole);
    }

    #[test]
    fn a_piece_larger_than_the_budget_is_cut_with_a_way_to_fetch_it() {
        let mut l = Lines::new();
        l.user("a1", &"word ".repeat(400)).assistant("b1", "ok", &[]);
        let doc = l.doc();
        let mut o = opts(Detail::Calls);
        o.budget = Some(50);
        let text = read(&doc, &all(&doc), None, &o);
        assert!(text.contains("…[cut at the budget, +"));
        assert!(text.contains("ccm session show S a1a1a1a1 -o <file>]"));
        assert!(text.lines().last().unwrap().contains("--from b1b1b1b1"));
    }

    #[test]
    fn a_recap_is_one_line_until_asked_for() {
        let mut l = Lines::new();
        l.user("a1", "first").compact("d1", &"recap text ".repeat(50)).user("a2", "second");
        let doc = l.doc();
        let text = read(&doc, &all(&doc), None, &opts(Detail::Calls));
        assert!(text.contains("[compaction recap, ~138 tok · ccm session show S d1d1d1d1]"), "{text}");
        let shown = show(&doc, doc.resolve("d1d1d1d1").unwrap(), &LineFilter::default(), &opts(Detail::Calls)).unwrap();
        assert!(shown.contains("recap text recap text"));
    }

    #[test]
    fn outline_gives_each_reply_its_tools_size_and_closing_text() {
        let doc = sample();
        insta::assert_snapshot!(outline(&doc, &all(&doc), None, DEFAULT_PREVIEW, &opts(Detail::Calls)), @r"
        #1 user a1a1a1a1 03-01 10:00  fix the failing test
        #2 assistant b1b1b1b1 03-01 10:01  3 calls: Bash 1 · Edit 1 · Read 1 · 1 failed · ~75 tok
             ⟶ Fixed: `add` subtracted instead of adding.
        #3 user a2a2a2a2 03-01 10:08  thanks, now commit it
        #4 assistant b5b5b5b5 03-01 10:09  ~5 tok
             ⟶ Committed as abc123.
        ");
    }

    #[test]
    fn outline_gives_a_reply_across_a_line_that_draws_nothing_one_entry() {
        let mut l = Lines::new();
        l.user("a1", "do the thing")
            .assistant("b1", "Starting.", &[("t1", "Bash", serde_json::json!({ "command": "ls" }))])
            .result("c1", "t1", "file", false)
            .attachment("e1")
            .assistant("b2", "All done.", &[]);
        let doc = l.doc();
        assert_eq!(doc.turns.len(), 2, "the attachment does not end the reply");
        let text = outline(&doc, &all(&doc), None, DEFAULT_PREVIEW, &opts(Detail::Calls));
        assert!(text.contains("#2 assistant b1b1b1b1 03-01 10:01  1 call: Bash 1 · "), "{text}");
        assert!(text.contains("     ⟶ All done.\n"), "{text}");
        assert_eq!(text.lines().count(), 3);
    }

    #[test]
    fn prompts_are_what_the_user_typed_and_answered() {
        let mut l = Lines::new();
        l.user("a1", "pick a colour for me")
            .assistant("b1", "", &[("t1", "AskUserQuestion", serde_json::json!({ "questions": [{ "question": "Which?" }] }))])
            .result("c1", "t1", "User has answered: blue", false)
            .assistant("b2", "Blue it is.", &[]);
        let doc = l.doc();
        insta::assert_snapshot!(prompts(&doc, &all(&doc), None, false, &opts(Detail::Calls)), @r"
        #1 a1a1a1a1 03-01 10:00
        pick a colour for me

        #2 b1b1b1b1.1 answer
        User has answered: blue
        ");
    }

    #[test]
    fn prompts_leave_out_a_question_call_that_failed_which_read_and_show_keep() {
        const REJECTED: &str = "The user doesn't want to proceed with this tool use.";
        let ask = |id| [(id, "AskUserQuestion", json!({ "questions": [{ "question": "Which?" }] }))];
        let mut l = Lines::new();
        l.assistant("b1", "", &ask("t1")).result("c1", "t1", REJECTED, true).assistant("b2", "", &ask("t2"));
        l.result("c2", "t2", "User has answered: blue", false);
        let doc = l.doc();
        let text = prompts(&doc, &all(&doc), None, false, &opts(Detail::Calls));
        assert!(text.contains(" answer\nUser has answered: blue\n"), "{text}");
        assert!(text.matches(" answer\n").count() == 1 && !text.contains(REJECTED), "{text}");
        assert!(read(&doc, &all(&doc), None, &opts(Detail::Full)).contains(REJECTED));
        let call = doc.turns.iter().find(|t| t.call_count() > 0).unwrap().addr() + ".1";
        let shown = show(&doc, doc.resolve(&call).unwrap(), &LineFilter::default(), &opts(Detail::Calls)).unwrap();
        assert!(shown.contains(REJECTED), "{shown}");
    }

    #[test]
    fn prompts_leave_out_a_codex_question_that_failed_and_word_one_answered() {
        const FAILED: &str = "request_user_input is unavailable in Default mode";
        let printed = |outputs: &[&str]| {
            let root = crate::store::codex::testkit::Root::of(&[]);
            let path = root.dir.join("rollout-2026-12-30T00-00-00-01a2c802-b472-7223-a324-f2a611973418.jsonl");
            let args = json!({ "questions": [{ "id": "lang", "question": "Which?", "options": [{ "label": "Rust" }] }] }).to_string();
            let mut lines = vec![
                ("session_meta", json!({ "id": "01a2c802-b472-7223-a324-f2a611973418", "cwd": "/w", "cli_version": "0.180.0" })),
                ("event_msg", json!({ "type": "task_started", "turn_id": "t1" })),
            ];
            for (i, output) in outputs.iter().enumerate() {
                let id = format!("call_{i}");
                lines.push(("response_item", json!({ "type": "function_call", "name": "request_user_input", "arguments": args, "call_id": id })));
                lines.push(("response_item", json!({ "type": "function_call_output", "call_id": id, "output": output })));
            }
            lines.push(("event_msg", json!({ "type": "task_complete", "turn_id": "t1" })));
            let line = |(n, (kind, p))| crate::store::codex::testkit::codex_line(&json!("2026-12-30T00:00:00Z"), n as u64, kind, p);
            std::fs::write(&path, lines.into_iter().enumerate().map(line).collect::<Vec<_>>().join("\n") + "\n").unwrap();
            let doc = crate::store::codex::read(&path).unwrap().doc;
            assert_eq!(doc.model_calls().filter(|c| c.op() == Some(Op::Ask) && c.result.is_some()).count(), outputs.len());
            let whole = read(&doc, &all(&doc), None, &opts(Detail::Full));
            assert_eq!(whole.contains(FAILED), outputs.contains(&FAILED), "the tool view keeps why it failed: {whole}");
            prompts(&doc, &all(&doc), None, false, &opts(Detail::Calls))
        };
        assert_eq!(printed(&[FAILED]), "no prompts in this range\n");
        let text = printed(&[FAILED, r#"{"answers":{"lang":{"answers":["Rust","user_note: 2024 edition"]}}}"#]);
        assert!(text.contains(".2 answer\n\"Which?\"=\"Rust, 2024 edition\"\n"), "{text}");
        assert!(text.matches(" answer\n").count() == 1 && !text.contains(FAILED), "{text}");
    }

    #[test]
    fn show_prints_one_call_and_can_take_lines_or_matches() {
        let doc = sample();
        let addr = doc.resolve("2.2").unwrap();
        let o = opts(Detail::Calls);
        insta::assert_snapshot!(show(&doc, addr, &LineFilter::default(), &o).unwrap(), @r"
        ── #2 assistant b1b1b1b1 · call 2 of 3 · Bash · 03-01 10:01
        input · ~3 tok · 1 line:
            cargo test
        result · ERROR · ~17 tok · 3 lines:
            running 1 test
            test add ... FAILED
            assertion failed: add(2, 2) == 4
        ");
        let lines = show(&doc, addr, &LineFilter { lines: Some((2, Some(2))), ..Default::default() }, &o).unwrap();
        assert!(lines.ends_with("3 lines:\n    test add ... FAILED\n"), "{lines}");
        let grep = LineFilter { grep: Some(Regex::new("assert").unwrap()), context: 1, ..Default::default() };
        let hits = show(&doc, addr, &grep, &o).unwrap();
        assert!(hits.ends_with("    2: test add ... FAILED\n    3: assertion failed: add(2, 2) == 4\n"), "{hits}");
        assert!(show(&doc, doc.resolve("2").unwrap(), &grep, &o).is_err());
        let wide = LineFilter { context: usize::MAX, ..grep };
        assert!(show(&doc, addr, &wide, &o).unwrap().ends_with("    1: running 1 test\n    2: test add ... FAILED\n    3: assertion failed: add(2, 2) == 4\n"));
    }

    #[test]
    fn show_pages_a_long_result_by_line() {
        let mut l = Lines::new();
        let body: String = (1..=300).map(|i| format!("line {i}\n")).collect();
        l.user("a1", "go").assistant("b1", "", &[("t1", "Bash", serde_json::json!({ "command": "seq" }))]).result("c1", "t1", &body, false);
        let doc = l.doc();
        let mut o = opts(Detail::Calls);
        o.budget = Some(100);
        let text = show(&doc, doc.resolve("2.1").unwrap(), &LineFilter::default(), &o).unwrap();
        let footer = text.lines().last().unwrap();
        assert!(footer.starts_with("── budget reached: lines 1–"), "{footer}");
        let next: usize = footer.split("--lines ").nth(1).unwrap().split('-').next().unwrap().parse().unwrap();
        assert!(text.contains(&format!("line {}\n", next - 1)) && !text.contains(&format!("line {next}\n")));
    }

    #[test]
    fn show_stops_at_the_budget_when_every_line_is_longer_than_it() {
        let mut l = Lines::new();
        let body: String = (1..=10).map(|i| format!("{i}:{}\n", "x".repeat(30_000))).collect();
        l.user("a1", "go").assistant("b1", "", &[("t1", "Bash", serde_json::json!({ "command": "cat" }))]).result("c1", "t1", &body, false);
        let doc = l.doc();
        let mut o = opts(Detail::Calls);
        o.budget = Some(6_000);
        let page = |lines| show(&doc, doc.resolve("2.1").unwrap(), &LineFilter { lines, ..Default::default() }, &o).unwrap();
        let text = page(None);
        assert!(text.chars().count() < 25_000, "{} chars", text.chars().count());
        assert!(text.contains("    1:xx") && !text.contains("    2:xx"), "the first line is cut, not left out");
        let footer = text.lines().last().unwrap();
        assert!(footer.starts_with("── budget reached: lines 1–1 of 10 shown") && footer.contains("--lines 2-"), "{footer}");
        assert!(page(Some((10, None))).lines().last().unwrap().contains("chars of this line"), "the last page ends the paging");
    }

    #[test]
    fn info_says_how_big_the_session_is_and_what_to_run_next() {
        let doc = sample();
        let kin = Kin::default();
        let text = info(&doc, &kin, &opts(Detail::Calls));
        assert!(text.contains("turns    4 (2 prompts) · 3 tool calls, 1 failed\n"), "{text}");
        assert!(text.contains("tools    Bash 1 · Edit 1 · Read 1\n"), "{text}");
        assert!(text.contains("span     2026-03-01 10:00 → 2026-03-01 10:09\n"), "{text}");
        assert!(text.contains("next     the whole session fits one call: ccm session read S\n"), "{text}");
        assert!(text.starts_with(&format!("session  {}\nkind     session\nprovider claude\n", doc.session_id)), "{text}");
        assert!(!text.contains("children") && !text.contains("not read"), "{text}");
        let j = info_json(&doc, &kin, &opts(Detail::Calls));
        assert_eq!((j["kind"].clone(), j["origin"].clone()), (json!("session"), Value::Null));
        assert_eq!(j["not_read"], json!({ "abandoned_messages": 0 }));
        assert_eq!(j["children"]["workflows"], 0);
        assert_eq!(j["turns"], 4);
        assert_eq!(j["failed_calls"], 1);
    }

    #[test]
    fn info_names_the_efforts_each_model_ran_at_most_used_first() {
        let mut l = Lines::new();
        l.user("a1", "go").effort("medium").assistant("b1", "one", &[]).user("a2", "harder");
        l.effort("xhigh").assistant("b2", "two", &[]).user("a3", "again").assistant("b3", "three", &[]);
        let doc = l.doc();
        let text = info(&doc, &Kin::default(), &opts(Detail::Calls));
        assert!(text.contains("models   claude-test (xhigh, medium effort)\n"), "{text}");
        let j = info_json(&doc, &Kin::default(), &opts(Detail::Calls));
        assert_eq!((j["models"].clone(), j["efforts"].clone()), (json!(["claude-test"]), json!({ "claude-test": ["xhigh", "medium"] })));

        let text = info(&sample(), &Kin::default(), &opts(Detail::Calls));
        assert!(text.contains("models   claude-test\n"), "a model that recorded no effort: {text}");
        assert_eq!(info_json(&sample(), &Kin::default(), &opts(Detail::Calls))["efforts"], json!({}));
    }

    #[test]
    fn info_names_agy_and_codex_efforts_too() {
        use crate::session::reader::treekit::{agy_root, Tmp};
        let tmp = Tmp::new("efforts");
        let mut f = crate::store::agy::testkit::Fixture::new(&agy_root(&tmp), uuid::Uuid::new_v4(), "/work");
        f.user("go").planner("one", &[]).user("again").planner("two", &[]).user("once more").planner("three", &[]);
        f.line(|l| l["model"] = json!("gemini-4-neon-low"));
        let agy = Doc::open(&f.write().db).unwrap();
        let text = info(&agy, &Kin::default(), &opts(Detail::Calls));
        assert!(text.contains("models   gemini-4-neon (high, low effort)\n"), "{text}");

        let index = crate::store::codex::index(&crate::store::codex::testkit::fixture("mixed"));
        let codex = Doc::open(&index.rollouts.iter().find(|r| r.id.starts_with("01a24b03")).unwrap().path).unwrap();
        let text = info(&codex, &Kin::default(), &opts(Detail::Calls));
        assert!(text.contains("models   gpt-6.2-sol (xhigh effort)\n"), "the turn that recorded none adds none: {text}");
        assert_eq!(info_json(&codex, &Kin::default(), &opts(Detail::Calls))["efforts"], json!({ "gpt-6.2-sol": ["xhigh"] }));
    }

    #[test]
    fn info_counts_abandoned_messages_in_the_singular_and_the_plural() {
        let mut doc = sample();
        for (n, line) in [(1, "not read 1 message on abandoned branches\n"), (1200, "not read 1,200 messages on abandoned branches\n")] {
            doc.abandoned = n;
            let text = info(&doc, &Kin::default(), &opts(Detail::Calls));
            assert!(text.contains(line), "{text}");
        }
    }
}
