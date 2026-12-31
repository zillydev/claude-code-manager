//! Running a query over the views: the functions it may call, the authorizer that keeps it to
//! reading, its time limit, and its output as text, JSON or CSV.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use regex::Regex;
use rusqlite::functions::FunctionFlags;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Batch, Connection};

use claude_code_manager_core::session::reader::{chars_for, find, one_line, tok};

use crate::out::commas;
use crate::rows::iso;
use crate::scope::age;
use crate::width;

pub const TIME_LIMIT: Duration = Duration::from_secs(10);
pub const DEFAULT_WIDTH: usize = 120;

type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

fn text_arg(v: ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Null => None,
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(f.to_string()),
        ValueRef::Blob(_) => None,
    }
}

/// `x REGEXP 'pattern'`, `regexp_substr(text, 'pattern')`, `one_line(text, n)`, `tok(chars)` and `ago('14d')`.
pub fn register_functions(conn: &Connection) -> Result<()> {
    let pure = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    conn.create_aggregate_function("percentile", 2, pure, crate::analytics::Percentile)?;
    conn.create_scalar_function("regexp", 2, pure, |ctx| {
        // Compiled once per statement: SQLite keeps it with the pattern argument.
        let re: Arc<Regex> = ctx.get_or_create_aux(0, |v| -> Result<Regex, BoxError> {
            let pattern = text_arg(v).ok_or("REGEXP needs a pattern")?;
            find::pattern(&pattern, false, false).map_err(|e| format!("{e:#}").into())
        })?;
        Ok(text_arg(ctx.get_raw(1)).map(|text| re.is_match(&text)))
    })?;
    conn.create_scalar_function("regexp_substr", 2, pure, |ctx| {
        let re: Arc<Regex> = ctx.get_or_create_aux(1, |v| -> Result<Regex, BoxError> {
            let pattern = text_arg(v).ok_or("regexp_substr needs a pattern")?;
            find::pattern(&pattern, false, false).map_err(|e| format!("{e:#}").into())
        })?;
        // The first group when the pattern has one, so a query can pull a name out of the line around it.
        let Some(text) = text_arg(ctx.get_raw(0)) else { return Ok(None) };
        Ok(re.captures(&text).and_then(|c| c.get(1).or_else(|| c.get(0))).map(|m| m.as_str().to_string()))
    })?;
    conn.create_scalar_function("one_line", 2, pure, |ctx| {
        let max = ctx.get::<i64>(1)?.max(1) as usize;
        Ok(text_arg(ctx.get_raw(0)).map(|text| one_line(&text, max)))
    })?;
    conn.create_scalar_function("tok", 1, pure, |ctx| Ok(ctx.get::<Option<i64>>(0)?.map(|chars| tok(chars.max(0) as usize) as i64)))?;
    conn.create_scalar_function("ago", 1, FunctionFlags::SQLITE_UTF8, |ctx| {
        let text = ctx.get::<String>(0)?;
        let d = age(&text).ok_or_else(|| rusqlite::Error::UserFunctionError(format!("ago('{text}'): write an age such as 14d or 36h").into()))?;
        Ok(iso(Utc::now() - d))
    })?;
    Ok(())
}

/// What a query returned.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

fn reads_only(ctx: AuthContext<'_>) -> Authorization {
    match ctx.action {
        AuthAction::Select | AuthAction::Read { .. } | AuthAction::Recursive => Authorization::Allow,
        AuthAction::Function { function_name } if !function_name.eq_ignore_ascii_case("load_extension") => Authorization::Allow,
        _ => Authorization::Deny,
    }
}

/// Run one read-only statement, stopping it after `limit`.
pub fn query(conn: &Connection, sql: &str, limit: Duration) -> Result<Table> {
    query_rows(conn, sql, limit, usize::MAX)
}

/// Stop fetching at the output limit, even for an unbounded SELECT.
pub fn query_rows(conn: &Connection, sql: &str, limit: Duration, max_rows: usize) -> Result<Table> {
    conn.authorizer(Some(reads_only));
    let started = Instant::now();
    conn.progress_handler(1000, Some(move || started.elapsed() > limit));
    let result = run(conn, sql, max_rows);
    conn.progress_handler(0, None::<fn() -> bool>);
    conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    result.map_err(|e| {
        let interrupted = matches!(e.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(f, _)) if f.code == rusqlite::ErrorCode::OperationInterrupted);
        if interrupted {
            anyhow!("the query ran for {} s and was stopped: narrow the scope (--repo, --since, --session) or add a limit", limit.as_secs_f32())
        } else if ["not authorized", "authorization denied"].iter().any(|denied| e.to_string().contains(denied)) {
            anyhow!("only SELECT is allowed here: the query may read the views and call functions, nothing else")
        } else if let Some(column) = e.to_string().strip_prefix("no such column: ") {
            let name = column.split_whitespace().next().unwrap_or_default();
            let hint = match name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
                "command" | "cmd" => "Use commands.command for shell input. Example: SELECT at, command FROM commands LIMIT 10",
                "session_id" | "session" | "id" => "Use sid to join sessions, turns and calls. sessions.id is the full session ID",
                "started_at" | "first_ts" => "Session start is sessions.started. Individual turns and calls use ts",
                "ended_at" | "last_at" | "last_ts" => "Session end is sessions.ended",
                "input_json" => "calls.input holds JSON. Shell text is commands.command",
                "turn_idx" => "Use n for a turn and k for a call within that turn",
                _ => "Check projected columns and aliases. Run ccm sessions schema <view> for column names",
            };
            anyhow!("no such column: {name}\n{hint}")
        } else {
            e
        }
    })
}

fn run(conn: &Connection, sql: &str, max_rows: usize) -> Result<Table> {
    let mut batch = Batch::new(conn, sql);
    let Some(mut statement) = batch.next()? else { bail!("the query is empty") };
    let columns: Vec<String> = statement.column_names().iter().map(|c| c.to_string()).collect();
    let mut rows: Vec<Vec<Value>> = Vec::new();
    {
        let mut cursor = statement.query([])?;
        while rows.len() < max_rows {
            let Some(row) = cursor.next()? else { break };
            rows.push((0..columns.len()).map(|i| row.get::<_, Value>(i)).collect::<rusqlite::Result<_>>()?);
        }
    }
    drop(statement);
    if batch.next()?.is_some() {
        bail!("one statement at a time: the query holds more than one");
    }
    Ok(Table { columns, rows })
}

fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Integer(i) => i.to_string(),
        Value::Real(f) => f.to_string(),
        Value::Text(t) => t.clone(),
        Value::Blob(b) => format!("<{} bytes>", b.len()),
    }
}

impl Table {
    /// Aligned columns, each cell on one line of at most `width` characters, cut at `budget` tokens.
    pub fn text(&self, width: usize, budget: Option<usize>) -> String {
        let cells: Vec<Vec<String>> = self.rows.iter().map(|r| r.iter().map(|v| one_line(&cell(v), width.max(2))).collect()).collect();
        let mut widths: Vec<usize> = self.columns.iter().map(|c| width::width(c)).collect();
        for row in &cells {
            for (w, c) in widths.iter_mut().zip(row) {
                *w = (*w).max(width::width(c));
            }
        }
        let line = |row: &[String]| {
            let mut out = String::new();
            for (i, (c, w)) in row.iter().zip(&widths).enumerate() {
                if i > 0 {
                    out.push_str("  ");
                }
                if i + 1 < row.len() {
                    out.push_str(&width::pad(c, *w));
                } else {
                    out.push_str(c);
                }
            }
            out.trim_end().to_string() + "\n"
        };
        let limit = budget.map(chars_for);
        let mut out = line(&self.columns);
        let mut used = out.chars().count();
        for (i, row) in cells.iter().enumerate() {
            let text = line(row);
            used += text.chars().count();
            if i > 0 && limit.is_some_and(|l| used > l) {
                out.push_str(&format!(
                    "── budget reached: {} of {} rows shown · narrow the query or add a limit, or -o <file> writes every row\n",
                    commas(i),
                    commas(cells.len())
                ));
                return out;
            }
            out.push_str(&text);
        }
        if cells.is_empty() {
            out.push_str("(no rows)\n");
        }
        out
    }

    /// One object per row.
    pub fn json(&self) -> Result<serde_json::Value> {
        let mut seen = std::collections::HashSet::new();
        for name in &self.columns {
            if !seen.insert(name) {
                bail!("duplicate JSON column '{name}'. Use AS to give each column a unique name");
            }
        }
        let value = |v: &Value| match v {
            Value::Null => serde_json::Value::Null,
            Value::Integer(i) => serde_json::json!(i),
            Value::Real(f) => serde_json::json!(f),
            Value::Text(t) => serde_json::json!(t),
            Value::Blob(b) => serde_json::json!(format!("<{} bytes>", b.len())),
        };
        Ok(self.rows
            .iter()
            .map(|r| serde_json::Value::Object(self.columns.iter().cloned().zip(r.iter().map(value)).collect()))
            .collect())
    }

    pub fn csv(&self) -> String {
        let field = |s: String| if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s };
        let mut out = self.columns.iter().cloned().map(field).collect::<Vec<_>>().join(",") + "\n";
        for row in &self.rows {
            out.push_str(&row.iter().map(|v| field(cell(v))).collect::<Vec<_>>().join(","));
            out.push('\n');
        }
        out
    }
}
