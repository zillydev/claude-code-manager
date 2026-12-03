//! Global find over the fake's files: the real store's request and selection (`store::search_request`,
//! `Selection::keeps`), its message filters (`from:`, `after:`/`before:`, `tool:`, `has:link`) applied to each turn, a
//! case-insensitive substring over the text a turn shows, and `store::FIND_PAGE` hits a page. A snippet is one window
//! round the first match; every match in it is ranged and every match in the turn counted. Dates read as UTC, so a
//! scenario finds the same on every machine.

use ccm_domain::backend::find::{FindHit, FindPage};
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_domain::{Event, SessionRow};

use super::Store;
use crate::store::{FIND_PAGE, SearchRequest, find_ci, match_ranges, search_request};

/// Context kept around a match in a snippet, in characters.
const BEFORE: usize = 40;
const AFTER: usize = 70;
/// A snippet's length when the query has no text.
const HEAD: usize = 180;

impl Store {
    /// `Command::GlobalFind`.
    pub(in crate::fake) fn find(&self, query: &str, page: u32) -> Event {
        let mut found = FindPage { query: query.to_owned(), page, hits: Vec::new(), truncated: false };
        let request = match search_request(query, page, |_| 0, || Ok(self.meta.clone())) {
            Ok(Some(request)) => request,
            Ok(None) => return Event::FindResults(found),
            Err(errors) => return Event::FindRefused { errors },
        };
        let skip = usize::try_from(page).unwrap_or(usize::MAX).saturating_mul(FIND_PAGE);
        let mut matched = 0usize;
        'rows: for row in self.rows.iter().filter(|r| request.select.keeps(r)) {
            let marks = request.select.bookmarks.as_ref().and_then(|m| m.get(&row.id));
            for turn in self.disk.turns(&row.id) {
                if marks.is_some_and(|m| !m.contains(&turn.uuid)) {
                    continue;
                }
                let Some(hit) = hit(&request, row, &turn) else { continue };
                matched += 1;
                if matched <= skip {
                    continue;
                }
                if found.hits.len() == FIND_PAGE {
                    found.truncated = true;
                    break 'rows;
                }
                found.hits.push(hit);
            }
        }
        Event::FindResults(found)
    }
}

/// `turn` as a hit of `q`, when it is a user or assistant message every filter keeps.
fn hit(q: &SearchRequest, row: &SessionRow, turn: &Turn) -> Option<FindHit> {
    let (role, texts, tools) = match &turn.kind {
        TurnKind::User { text, .. } => ("user", vec![text.as_str()], Vec::new()),
        TurnKind::Assistant { blocks, .. } => {
            let texts = blocks.iter().filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None }).collect();
            let tools =
                blocks.iter().filter_map(|b| if let Block::ToolCall { name, .. } = b { Some(name.as_str()) } else { None }).collect();
            ("assistant", texts, tools)
        }
        _ => return None,
    };
    if q.role.as_deref().is_some_and(|r| r != role) {
        return None;
    }
    if (q.after.is_some() || q.before.is_some()) && !turn.at_ms.is_some_and(|at| q.admits_time(at.div_euclid(1000))) {
        return None;
    }
    if q.tool.as_ref().is_some_and(|want| !tools.iter().any(|t| t.eq_ignore_ascii_case(want))) {
        return None;
    }
    let text = texts.join("\n");
    if q.has_link && !(text.contains("http://") || text.contains("https://")) {
        return None;
    }
    let snippet = snippet(&text, &q.text)?;
    let match_count = u32::try_from(match_ranges(&text, &q.text).len()).unwrap_or(u32::MAX);
    Some(FindHit {
        session: row.id.clone(),
        message_uuid: turn.uuid.clone(),
        role: role.to_owned(),
        at_ms: turn.at_ms,
        ranges: match_ranges(&snippet, &q.text),
        match_count,
        snippet,
    })
}

/// The text around `needle`'s first match on one line, or its head for an empty needle; `None` when it does not match.
fn snippet(text: &str, needle: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let (from, to) = if needle.is_empty() {
        (0, HEAD.min(chars.len()))
    } else {
        let (start, end) = find_ci(text, needle)?;
        let (start, end) = (text[..start].chars().count(), text[..end].chars().count());
        (start.saturating_sub(BEFORE), (end + AFTER).min(chars.len()))
    };
    let body: String = chars[from..to].iter().collect();
    let mut out = ccm_domain::naming::one_line(&body);
    if from > 0 {
        out.insert(0, '…');
    }
    if to < chars.len() {
        out.push('…');
    }
    Some(out)
}
