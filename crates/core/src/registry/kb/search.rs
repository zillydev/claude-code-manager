use super::notes::Book;
use anyhow::{ensure, Result};
use regex::Regex;
use rusqlite::{params, Connection};
use serde::Serialize;

#[derive(Serialize)]
pub struct Hit {
    pub path: String,
    pub summary: String,
    pub verified: String,
    pub env: String,
    pub snippet: String,
}

#[derive(Serialize)]
pub struct Search {
    pub hits: Vec<Hit>,
    pub partial: bool,
}

impl Book {
    pub(super) fn search(
        &self,
        query: &str,
        domain: Option<&str>,
        env: Option<&str>,
        limit: u32,
    ) -> Result<Search> {
        ensure!(limit > 0, "--limit must be positive");
        if let Some(d) = domain {
            ensure!(self.schema.has_domain(d), "unknown domain {d}")
        }
        if let Some(e) = env {
            ensure!(self.schema.accepts_env(e), "unknown env {e}")
        }
        let pattern = Regex::new(r#""([^"]+)"|(\w+)"#)?;
        let terms: Vec<_> = pattern
            .find_iter(query)
            .map(|m| m.as_str().trim_matches('"'))
            .filter(|s| s.chars().any(char::is_alphanumeric))
            .map(|term| format!("\"{term}\""))
            .collect();
        ensure!(!terms.is_empty(), "search needs at least one word");
        let mut db = Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch("CREATE VIRTUAL TABLE notes USING fts5(path UNINDEXED, domain, slug, title, summary, keywords, env, body, verified UNINDEXED, tokenize='porter unicode61')")?;
        {
            let mut insert = tx.prepare("INSERT INTO notes VALUES(?,?,?,?,?,?,?,?,?)")?;
            for n in &self.notes {
                insert.execute(params![
                    n.path,
                    n.domain,
                    n.slug,
                    n.title,
                    n.summary,
                    n.keywords.join(" "),
                    n.env.as_deref().unwrap_or_default(),
                    n.body,
                    n.verified.map(|d| d.to_string()).unwrap_or_default()
                ])?;
            }
        }
        tx.commit()?;
        let mut stmt=db.prepare("SELECT path,summary,verified,env,snippet(notes,7,'[',']','…',16)
            FROM notes WHERE notes MATCH ?1 AND (?2 IS NULL OR domain=?2) AND (?3 IS NULL OR env IN (?3,''))
            ORDER BY bm25(notes,0,2,5,4,3,4,1,1,0),path LIMIT ?4")?;
        let mut run = |op: &str| -> Result<Vec<Hit>> {
            let rows = stmt.query_map(params![terms.join(op), domain, env, limit], |row| {
                Ok(Hit {
                    path: row.get(0)?,
                    summary: row.get(1)?,
                    verified: row.get(2)?,
                    env: row.get(3)?,
                    snippet: row
                        .get::<_, String>(4)?
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let mut hits = run(" AND ")?;
        let retry = hits.is_empty() && terms.len() > 1;
        if retry {
            hits = run(" OR ")?;
        }
        Ok(Search {
            partial: retry && !hits.is_empty(),
            hits,
        })
    }
}
