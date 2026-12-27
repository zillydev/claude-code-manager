//! Reusable queries for comparing sessions, commands and delegated work.

use rusqlite::functions::{Aggregate, Context};
use rusqlite::{Error, Result};

pub(crate) struct Percentile;

#[derive(Default)]
pub(crate) struct Sample {
    percent: Option<f64>,
    values: Vec<f64>,
}

impl Aggregate<Sample, Option<f64>> for Percentile {
    fn init(&self, _: &mut Context<'_>) -> Result<Sample> {
        Ok(Sample::default())
    }

    fn step(&self, ctx: &mut Context<'_>, acc: &mut Sample) -> Result<()> {
        let percent: f64 = ctx.get(1)?;
        if !(0.0..=100.0).contains(&percent) || acc.percent.is_some_and(|p| p != percent) {
            return Err(Error::UserFunctionError("percentile(value, p) needs one constant p from 0 to 100".into()));
        }
        acc.percent = Some(percent);
        if let Some(value) = ctx.get::<Option<f64>>(0)? {
            acc.values.push(value);
        }
        Ok(())
    }

    fn finalize(&self, _: &mut Context<'_>, acc: Option<Sample>) -> Result<Option<f64>> {
        let Some(mut sample) = acc.filter(|s| !s.values.is_empty()) else { return Ok(None) };
        let values = &mut sample.values;
        values.sort_unstable_by(f64::total_cmp);
        let rank = sample.percent.unwrap_or_default() / 100.0 * (values.len() - 1) as f64;
        let (lo, hi) = (values[rank.floor() as usize], values[rank.ceil() as usize]);
        Ok(Some(lo + (hi - lo) * rank.fract()))
    }
}

pub const COMPARE: &str = "with t as (
  select sid, group_concat(distinct model) models, group_concat(distinct effort) efforts,
         sum(turn_kind in ('user','command','bash')) prompts, sum(calls) calls, sum(failed) failed,
         sum(interrupted) stops, sum(out_tok) out_tok, sum(in_tok) in_tok, max(ts) last
  from turns group by sid
), r as (
  select sid, count(*) replies, count(duration_ms) timed, round(sum(duration_ms)/60000.0,2) reply_min
  from replies group by sid
), e as (
  select sid, count(*) compactions from events where type='compaction' group by sid
)
select s.sid, s.provider, t.models, t.efforts, t.prompts, coalesce(r.replies,0) replies, r.timed, r.reply_min,
 t.calls, t.failed, t.stops, coalesce(e.compactions,0) compactions, t.in_tok, t.out_tok,
 s.subagents, s.workflows, s.workers, s.child_calls, s.child_failed, s.child_in_tok, s.child_out_tok,
 (select at from prompts where sid=s.sid order by n limit 1) first_at,
 (select text from prompts where sid=s.sid order by n limit 1) first_prompt,
 (select closing from replies where sid=s.sid and closing is not null order by n desc limit 1) closing
from sessions s join t using(sid) left join r using(sid) left join e using(sid)
order by t.last desc, s.sid";

pub const DELEGATION: &str = "select child_kind, count(*) agents, sum(calls) calls, sum(failed) failed,
 sum(out_tok) out_tok, max(calls) largest, min(addr) filter(where calls=peak) example
from (select *, max(calls) over (partition by child_kind) peak from children)
group by child_kind order by calls desc, child_kind";

pub const SLOW: &str = "select at, round(duration_ms/60000.0,2) minutes, calls, failed, closing
from replies where duration_ms is not null order by duration_ms desc, at";

pub fn commands(provider: bool, program: Option<&str>) -> String {
    let key = if provider { "provider" } else { "program" };
    let filter = program
        .map(|name| {
            let name = name.replace('\'', "''");
            format!("where program = '{name}' or instr(program, '{name} ') = 1")
        })
        .unwrap_or_default();
    format!(
        "with ranked as (
  select {key}, at, duration_ms, exit_code, is_error, rejected, json_array_length(programs)>1 compound,
         row_number() over (partition by {key} order by duration_ms desc, at) pos
  from commands {filter}
)
select {key}, count(*) calls, count(exit_code) exits, sum(exit_code<>0) nonzero,
       sum(is_error=1 and rejected=0) failed, sum(compound) compound, count(duration_ms) timed,
       round(percentile(duration_ms,50)) p50_ms, round(percentile(duration_ms,90)) p90_ms,
       round(percentile(duration_ms,95)) p95_ms, max(duration_ms) max_ms,
       max(at) filter(where pos=1 and duration_ms is not null) slowest
from ranked group by {key} order by calls desc, {key}"
    )
}
