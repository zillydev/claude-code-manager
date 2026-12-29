//! Saved queries: one statement each over the public views, so `--sql` prints something an agent can adapt.

pub struct Report {
    pub name: &'static str,
    pub answers: &'static str,
    pub sql: &'static str,
}

pub fn find(name: &str) -> Option<&'static Report> {
    REPORTS.iter().find(|r| r.name == name)
}

const FAILURES: &str = "with f as (
  select coalesce(program, tool) as what, signature, sid, ts, at,
         row_number() over (partition by coalesce(program, tool), signature order by ts desc) as recent
  from failures
)
select what, signature, count(*) as n, count(distinct sid) as sessions, substr(max(ts), 1, 10) as last_seen,
       group_concat(case when recent <= 3 then at end, ' | ') as examples
from f
group by what, signature
order by n desc, what, signature";

pub fn family_failures() -> String {
    format!("with parents as ({FAILURES}), agents as (with failures as (select * from child_errors) select * from ({FAILURES}))
select 'parent' as source,* from parents union all select 'child',* from agents order by n desc, source, what, signature")
}

pub const REPORTS: &[Report] = &[
    Report { name: "delegation", answers: "child calls, failures and the largest example by agent kind", sql: crate::analytics::DELEGATION },
    Report { name: "slow", answers: "longest replies with measured duration", sql: crate::analytics::SLOW },
    Report {
        name: "activity",
        answers: "sessions, prompts, calls, failures and tokens by workspace and week",
        sql: "select workspace, strftime('%Y-W%W', ts) as week, count(distinct sid) as sessions,
       sum(turn_kind in ('user', 'command', 'bash')) as prompts, sum(calls) as calls, sum(failed) as failed,
       sum(out_tok) as out_tok, sum(cache_read) as cache_read
from turns
where ts is not null
group by workspace, week
order by week desc, sessions desc, workspace",
    },
    Report {
        name: "failures",
        answers: "failed calls by tool or program and signature: count, sessions, last seen, three addresses",
        sql: FAILURES,
    },
    Report {
        name: "silent",
        answers: "commands that reported success but printed a shell error: a missing command, a bad glob, a missing file",
        sql: r"with shown as (
  select sid, ts, at, coalesce(program, tool) as program,
         lower(coalesce(
           'command not found: ' || regexp_substr(result_head, '(?m)^(?:\(eval\):\d+|zsh): command not found: (\S+)'),
           'command not found: ' || regexp_substr(result_head, '(?m)^(?:ba)?sh: (?:line \d+: )?(\S+): command not found'),
           regexp_substr(result_head, '(?m)^(?:\(eval\):\d+|zsh): ([^:\n]+)'),
           regexp_substr(result_head, '(?m)^[\w./-]+: [^\n]*: (No such file or directory|Permission denied|Not a directory)\s*$')
         )) as error
  from commands
  where is_error = 0
), ranked as (
  select *, row_number() over (partition by error order by ts desc) as recent from shown where error is not null
)
select error, count(*) as n, count(distinct sid) as sessions, count(distinct program) as programs,
       substr(max(ts), 1, 10) as last_seen, group_concat(case when recent <= 3 then at end, ' | ') as examples
from ranked
group by error
order by n desc, error",
    },
    Report {
        name: "stops",
        answers: "each interrupt and declined call: what was running, what the user typed next, their reason",
        sql: "select i.at, i.ts, i.workspace, 'interrupt' as stop,
       (select c.tool || ' ' || c.summary from calls c where c.sid = i.sid and c.n <= i.n order by c.n desc, c.k desc limit 1) as running,
       null as reason,
       (select p.text from prompts p where p.sid = i.sid and p.n > i.n order by p.n limit 1) as typed_next
from turns i
where i.interrupted = 1
  and not exists (select 1 from calls c where c.sid = i.sid and c.n in (i.n, i.n - 1) and c.rejected = 1)
union all
select c.at, c.ts, c.workspace, 'declined', c.tool || ' ' || c.summary,
       case when instr(c.result_head, 'the user said:') > 0
            then trim(substr(c.result_head, instr(c.result_head, 'the user said:') + 14)) end,
       (select p.text from prompts p where p.sid = c.sid and p.n > c.n order by p.n limit 1)
from calls c
where c.rejected = 1
order by ts desc",
    },
    Report {
        name: "repeats",
        answers: "prompts typed many times, with session counts",
        sql: "select count(*) as n, count(distinct sid) as sessions, substr(max(ts), 1, 10) as last_typed, one_line(min(text), 160) as prompt
from prompts
where turn_kind = 'user' and chars <= 400
group by lower(one_line(text, 400))
having count(*) >= 3
order by n desc, prompt",
    },
    Report {
        name: "questions",
        answers: "what the agent asked, the answer, the wait",
        sql: "select at, ts, workspace, header, question, case when rejected then '(declined)' else answer end as answer,
       round(wait_ms / 60000.0, 1) as wait_min
from questions
order by ts desc",
    },
    Report {
        name: "skills",
        answers: "each skill: invocations, the calls and failures in the replies that invoked it, output tokens",
        sql: "select skill, count(distinct sid || '/' || coalesce(reply_n, n)) as replies, count(distinct sid) as sessions,
       sum(calls) as calls, sum(failed) as failed, round(100.0 * sum(failed) / max(sum(calls), 1), 1) as fail_pct,
       sum(out_tok) as out_tok
from turns
where skill is not null
group by skill
order by replies desc, skill",
    },
    Report {
        name: "tools",
        answers: "each tool and program: calls, error rate, wall time, result tokens",
        sql: "select case when op = 'shell' then coalesce(program, tool) else tool end as what, count(*) as calls,
       sum(is_error = 1 and rejected = 0) as failed,
       round(100.0 * sum(is_error = 1 and rejected = 0) / count(*), 1) as fail_pct,
       round(sum(duration_ms) / 60000.0, 1) as wall_min, tok(sum(result_chars)) as result_tok
from calls
group by what
order by calls desc, what",
    },
    // An address holds a random turn id, so the first read is the lowest turn and call, padded to compare as text.
    Report {
        name: "rereads",
        answers: "files read more than once in a session, most first",
        sql: "select sid, workspace, count(*) as reads, tok(sum(result_chars)) as result_tok, path,
       substr(min(printf('%08d.%06d ', n, k) || at), 17) as first_read
from calls
where op = 'read' and path is not null
group by sid, path
having count(*) > 1
order by reads desc, result_tok desc, sid, path",
    },
    Report {
        name: "compactions",
        answers: "each compaction: its trigger and the size before it",
        sql: "select at, ts, workspace, json_extract(data, '$.trigger') as trigger, json_extract(data, '$.preTokens') as pre_tokens,
       json_extract(data, '$.postTokens') as post_tokens
from events
where type = 'compaction'
order by ts desc",
    },
    Report {
        name: "usage",
        answers: "tokens by day (UTC), workspace and model",
        sql: "select substr(ts, 1, 10) as day, workspace, model, sum(in_tok) as in_tok, sum(out_tok) as out_tok,
       sum(cache_write) as cache_write, sum(cache_read) as cache_read
from turns
where turn_kind = 'assistant' and ts is not null
group by day, workspace, model
order by day desc, out_tok desc, workspace, model",
    },
    Report {
        name: "hooks",
        answers: "hook blocks and errors by hook",
        sql: r"select hook, event, sum(blocked) as blocked, sum(errors) as errors, sum(runs) as runs,
       substr(max(ts), 1, 10) as last_seen, max(example) as example
from (
  select substr(result_head, instr(result_head, '[') + 1, instr(result_head, ']') - instr(result_head, '[') - 1) as hook,
         substr(result_head, 1, instr(result_head, ' hook error') - 1) as event,
         1 as blocked, 0 as errors, 0 as runs, ts, at as example
  from failures
  where result_head regexp '^\w+:\S+ hook error: \['
  union all
  select json_extract(data, '$.command'), json_extract(data, '$.hookName'), 0,
         json_extract(data, '$.outcome') <> 'success', 1, ts,
         case when json_extract(data, '$.outcome') <> 'success' then at end
  from events
  where type = 'hook'
  union all
  select json_extract(data, '$.hookInfos[0].command'), 'Stop', coalesce(json_extract(data, '$.preventedContinuation'), 0),
         coalesce(json_array_length(data, '$.hookErrors'), 0) > 0, 1, ts,
         case when coalesce(json_array_length(data, '$.hookErrors'), 0) > 0 or json_extract(data, '$.preventedContinuation') then at end
  from events
  where type = 'stop_hook'
  union all
  select null, 'PreToolUse', 1, 0, 0, ts, at
  from failures
  where result_head like '%tool call denied by pre-tool hook%'
)
group by hook, event
order by blocked desc, errors desc, runs desc, hook, event",
    },
];

/// The views, the conventions, the functions and worked queries.
pub const SCHEMA: &str = r#"Views (scope flags narrow every one; copied turns are left out unless --copies)
sessions   sid id provider workspace repos kind space label cwd branch title started ended turns copied prompts calls failed compactions abandoned subagents workflows workers child_calls child_failed child_in_tok child_out_tok swarms in_tok out_tok cache_write cache_read read_chars forked_from spawned_by spawn_root versions error
turns      sid n id at ts provider workspace repos kind space turn_kind text chars copy reply_n model effort skill version interrupted calls failed in_tok out_tok cache_write cache_read
prompts    sid n at ts provider workspace repos kind space turn_kind source after_interrupt text chars reply_to last_call
replies    sid n at ts provider workspace repos kind space trigger turns calls failed out_tok duration_ms closing
calls      sid n k at ts provider workspace repos kind space tool op summary input input_chars program programs path is_error tool_failed exit_code rejected signature result_head result_tail result_chars result_lines duration_ms meta skill model
questions  sid n k q at ts provider workspace repos kind space header question options answer rejected wait_ms
events     sid n at ts provider workspace repos kind space type data
commands   calls where op = 'shell', plus command
failures   calls where is_error = 1 and rejected = 0
children   sid addr provider workspace repos kind space child child_kind parent workflow call_at name role model state turns calls failed in_tok out_tok cache_write cache_read duration_ms
workflows  sid addr workspace repos kind space wf call_at name status summary model phases agents calls tokens duration_ms error result_head
swarms     sid addr provider workspace repos kind space swarm_id title goal members posts inherited
board      sid addr at seq ts workspace repos kind space post_kind agent mentions text

Conventions
- workspace is the current name or outside folder. sessions.label adds the single counted repo for types grouped by repo. repos lists linked names separated by commas. kind and space are registry keys.
- Join on (sid,n), plus k for a call. Use at with ccm session show.
- UTC ISO-8601 ts compares as text. *_tok are reported tokens, *_chars are characters. tok(chars) estimates tokens.
- provider is claude, agy, codex or opencode. op normalizes tool names across providers.
- Flags are 0/1, NULL unrecorded. is_error includes tool_failed and nonzero shell exits. See report silent for pipelines.
- JSON columns include input, programs, options, versions, meta and data. Input strings stop at 500 characters. Results retain 300 characters or the first 1,200 and last 600 on failure. Use show for the rest.
- turn_kind in turns includes user command bash assistant task recap error system summary interrupt. prompts keeps user command bash. interrupted marks a stopped turn. reply_n is its trigger.
- Workers agents spawned (ccm session spawn) are only in children unless --workers or --session names them. spawned_by is the parent, spawn_root the top owner, whose workers and child_* cover all below it.
- children.child_kind is subagent, teammate, workflow_agent, swarm_worker or spawned_worker (addr is its own sid). Open addr with ccm session. call_at uses #n.k for `ccm session show <sid> n.k`, `#n` for a forked skill, `#p.k` in its run, empty when no call names it. board.post_kind describes the post.

Functions
x REGEXP 'pattern' (case-insensitive) · regexp_substr(text, 'pattern') (first match or group) · one_line(text, n) · tok(chars) · ago('14d') · percentile(value, 0..100)

Examples
select workspace, max(ended) from sessions group by workspace
select sid, repos from sessions where instr(','||repos||',', ',app,') > 0
select kind, count(*) from sessions group by kind
select space, count(*) from calls group by space
select provider, program, count(*) n, sum(is_error) failed from commands group by 1, 2 order by failed desc limit 10
select signature, count(*) n, min(at) example from failures where tool like 'mcp__%' group by 1 order by n desc limit 10
select at, one_line(text, 100) from prompts where after_interrupt and ts >= ago('7d') order by ts
select skill, sum(calls) calls, sum(failed) failed from turns where skill is not null group by 1 order by 2 desc
select p.at, one_line(p.text, 80), r.duration_ms / 60000 min from prompts p join replies r using (sid, n) order by r.duration_ms desc limit 10
select child_kind, model, count(*) n, sum(failed) failed, sum(out_tok) out_tok from children group by 1, 2 order by out_tok desc
select sid, addr, model, calls, failed, one_line(name, 60) from children where child_kind = 'spawned_worker' order by out_tok desc

Saved queries to adapt: ccm sessions report, and ccm sessions report <name> --sql
"#;

/// A focused schema uses the same view definitions as the full guide.
pub fn schema(views: &[String]) -> anyhow::Result<String> {
    if views.is_empty() {
        return Ok(SCHEMA.to_string());
    }
    let mut out = String::new();
    for view in views {
        let base = match view.as_str() {
            "commands" | "failures" => "calls",
            _ => view,
        };
        let line = SCHEMA.lines().skip(1).take_while(|s| !s.is_empty())
            .find(|line| line.split_whitespace().next() == Some(base))
            .ok_or_else(|| anyhow::anyhow!("unknown view '{view}'. Run ccm sessions schema for the list"))?;
        out.push_str(&format!("{view} {}{}\n", line[base.len()..].trim(), if view == "commands" { " command" } else { "" }));
    }
    out.push_str("Join on sid, (sid,n) for turns or (sid,n,k) for calls. Open at with ccm session show.\n");
    Ok(out)
}
