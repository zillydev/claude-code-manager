//! Global find: narrow the listed sessions to candidate files, then run core's message search over them a page at a
//! time. Paging is stateless (a page skips the hits before it), so files growing between pages never stale a cursor.

mod request;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use ccm_domain::archive::hidden;
use ccm_domain::backend::MetaDoc;
use ccm_domain::backend::find::{FindHit, FindPage};
use ccm_domain::backend::projects::ProjectsDoc;
use ccm_domain::find::query::in_window;
use ccm_domain::{Provider, SessionId, SessionRow};
use claude_code_manager_core::store::paths::id_starts_with;
use claude_code_manager_core::store::{MessageFilters, MessageHit, SearchFile, search_messages};
use uuid::Uuid;

pub use request::search_request;

/// Hits per page.
pub const PAGE: usize = 200;

/// One page of a parsed global-find query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchRequest {
    pub newest_first: bool,
    /// The raw query, echoed on the page.
    pub query: String,
    /// Counts from 0.
    pub page: u32,
    /// The free text, terms and phrases joined by single spaces: matched as one case-insensitive substring of the
    /// text a transcript shows. Empty matches every message the other filters let through.
    pub text: String,
    /// `user` or `assistant`.
    pub role: Option<String>,
    /// Epoch seconds: `after` inclusive, `before` exclusive.
    pub after: Option<i64>,
    pub before: Option<i64>,
    /// Only messages calling this tool.
    pub tool: Option<String>,
    pub has_link: bool,
    pub select: Selection,
}

/// Which sessions a find looks in; every set field must hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// What the session's project goes by in `registry` (`ProjectsDoc::named`).
    pub project: Option<String>,
    pub registry: Arc<ProjectsDoc>,
    pub provider: Option<Provider>,
    /// A session id prefix, or a case-insensitive substring of its title or its name in `names`.
    pub session: Option<String>,
    /// The user's names for sessions (meta aliases), which `session` matches like titles.
    pub names: HashMap<SessionId, String>,
    /// The sessions holding every tag the query names; `None` when it names none.
    pub tagged: Option<HashSet<SessionId>>,
    /// `is:bookmarked`: each session's bookmarked message uuids, the only messages searched; others are skipped.
    pub bookmarks: Option<HashMap<SessionId, Vec<String>>>,
    /// `is:archived`: the meta whose archived sessions, and the workers hidden with them, are the only ones searched.
    pub archived: Option<Arc<MetaDoc>>,
}

impl SearchRequest {
    /// Whether a message at `epoch_secs` falls inside `after` (inclusive) .. `before` (exclusive).
    pub fn admits_time(&self, epoch_secs: i64) -> bool {
        in_window(self.after, self.before, epoch_secs)
    }
}

impl Selection {
    /// Whether the find looks in `row`'s session.
    pub fn keeps(&self, row: &SessionRow) -> bool {
        let has = |haystack: &str, needle: &str| haystack.to_lowercase().contains(&needle.to_lowercase());
        let named = |s: &str| self.names.get(&row.id).is_some_and(|n| has(n, s));
        let session = |s: &String| id_starts_with(row.id.as_str(), s) || has(&row.title, s) || named(s);
        self.project.as_ref().is_none_or(|p| self.registry.named(row, p))
            && self.provider.is_none_or(|p| p == row.provider)
            && self.session.as_ref().is_none_or(session)
            && self.tagged.as_ref().is_none_or(|t| t.contains(&row.id))
            && self.bookmarks.as_ref().is_none_or(|marks| marks.get(&row.id).is_some_and(|uuids| !uuids.is_empty()))
    }
}

pub(super) fn search(rows: &[SessionRow], request: &SearchRequest) -> FindPage {
    let away = request.select.archived.as_ref().map(|meta| hidden(rows, meta));
    let within = rows.iter().filter(|r| away.as_ref().is_none_or(|away| away.contains(&r.id)));
    let files: Vec<SearchFile> = within.filter_map(|r| candidate(r, request)).collect();
    let filters = MessageFilters {
        text: request.text.clone(),
        role: request.role.clone(),
        after: request.after,
        before: request.before,
        tool: request.tool.clone(),
        has_link: request.has_link,
        limit: PAGE,
        skip: usize::try_from(request.page).unwrap_or(usize::MAX).saturating_mul(PAGE),
    };
    let (hits, truncated) = if request.newest_first { newest(&files, &filters) } else { search_messages(&files, &filters) };
    let hits = hits.into_iter().filter_map(|h| hit(h, &request.text)).collect();
    FindPage { query: request.query.clone(), page: request.page, hits, truncated }
}

// Provider scans can encounter the newest message last. Retain only the requested prefix and one lookahead.
fn newest(files: &[SearchFile], filters: &MessageFilters) -> (Vec<MessageHit>, bool) {
    let end = filters.skip.saturating_add(filters.limit);
    let mut best = std::collections::BTreeMap::new();
    let mut index = 0usize;
    claude_code_manager_core::store::visit_messages(files, filters, |hit| {
        index += 1;
        let key = (std::cmp::Reverse(hit.ts), hit.session_id.clone(), hit.uuid, index);
        best.insert(key, hit);
        if best.len() > end {
            best.pop_last();
        }
        true
    });
    (best.into_values().skip(filters.skip).collect(), index > end)
}

/// `row`'s file, when the selection keeps it.
fn candidate(row: &SessionRow, request: &SearchRequest) -> Option<SearchFile> {
    let select = &request.select;
    // Sessions only grow, so one last written before `after` holds nothing newer.
    if !select.keeps(row) || request.after.is_some_and(|after| row.mtime_ms.div_euclid(1000) < after) {
        return None;
    }
    let only_uuids = match &select.bookmarks {
        None => None,
        Some(marks) => {
            let uuids: Vec<Uuid> = marks.get(&row.id)?.iter().filter_map(|u| Uuid::parse_str(u).ok()).collect();
            if uuids.is_empty() {
                return None;
            }
            Some(uuids)
        }
    };
    Some(SearchFile { path: PathBuf::from(&row.file_path), session_id: row.id.to_string(), only_uuids })
}

fn hit(h: MessageHit, text: &str) -> Option<FindHit> {
    Some(FindHit {
        machine: Default::default(),
        session: SessionId::new(h.session_id).ok()?,
        message_uuid: h.uuid.map(|u| u.to_string()).unwrap_or_default(),
        role: h.role,
        at_ms: h.ts.map(|s| s.saturating_mul(1000)),
        ranges: match_ranges(&h.snippet, text),
        match_count: offset(h.match_count),
        snippet: h.snippet,
    })
}

/// The byte range of every case-insensitive, non-overlapping occurrence of `needle` in `haystack`, in order.
fn match_ranges(haystack: &str, needle: &str) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some((start, end)) = haystack.get(from..).and_then(|rest| find_ci(rest, needle)) {
        found.push((offset(from + start), offset(from + end)));
        from += end;
    }
    found
}

/// The byte range of `needle`'s first case-insensitive occurrence in `haystack`; `None` for an empty needle.
fn find_ci(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    haystack.char_indices().find_map(|(start, _)| {
        let mut rest = haystack[start..].char_indices();
        let mut end = start;
        for want in needle.chars() {
            let (at, got) = rest.next()?;
            if !got.to_lowercase().eq(want.to_lowercase()) {
                return None;
            }
            end = start + at + got.len_utf8();
        }
        Some((start, end))
    })
}

fn offset(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::match_ranges;

    #[test]
    fn every_match_is_ranged_without_case_and_without_overlap() {
        let snippet = "Cookie here … the cookie again, COOKIE";
        let ranges = match_ranges(snippet, "cookie");
        let found: Vec<&str> = ranges.iter().map(|&(a, b)| &snippet[a as usize..b as usize]).collect();
        assert_eq!(found, ["Cookie", "cookie", "COOKIE"]);
        assert_eq!(match_ranges("aaaa", "aa"), [(0, 2), (2, 4)]);
        assert!(match_ranges("anything", "").is_empty());
        assert_eq!(match_ranges("é … É", "é"), [(0, 2), (7, 9)], "byte ranges on character boundaries");
    }
}
