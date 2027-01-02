//! `Command::GlobalFind`'s query as the store's request: the domain's grammar, each date converted with the UTC offset
//! in effect on it, and the selection narrowed by the user's own tags, aliases and bookmarks from the stored meta. Both
//! backends build their finds here.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ccm_domain::SessionId;
use ccm_domain::backend::meta::MetaDoc;
use ccm_domain::find::query::{LocalDateTime, SearchQuery};

use super::{SearchRequest, Selection};

/// The request for `raw`'s page `page`; `None` for a query that narrows nothing (it must not walk every session on
/// disk), or the query's errors (it never runs then). `offset_at` gives the UTC offset (minutes, local minus UTC) in
/// effect at each `before:`/`after:` date. `meta` is read only when the query names a tag, `is:bookmarked`,
/// `is:archived` or `session:` (which also matches aliases).
pub fn search_request(
    raw: &str,
    page: u32,
    offset_at: impl Fn(LocalDateTime) -> i32,
    meta: impl FnOnce() -> Result<MetaDoc, String>,
) -> Result<Option<SearchRequest>, Vec<String>> {
    let q = SearchQuery::parse_with(raw, offset_at);
    if !q.errors.is_empty() {
        return Err(q.errors);
    }
    if !q.is_runnable() {
        return Ok(None);
    }
    let doc = if !q.tags.is_empty() || q.bookmarked || q.archived || q.session.is_some() {
        meta().map_err(|e| vec![e])?
    } else {
        MetaDoc::default()
    };
    let names: HashMap<SessionId, String> =
        doc.sessions.iter().filter_map(|(id, m)| Some((SessionId::new(id.as_str()).ok()?, m.alias.clone()?))).collect();
    let tagged = (!q.tags.is_empty()).then(|| {
        let wanted: Vec<String> = q.tags.iter().map(|t| t.to_lowercase()).collect();
        let holds = |tags: &[String]| wanted.iter().all(|w| tags.iter().any(|t| t.to_lowercase() == *w));
        doc.sessions.iter().filter(|(_, m)| holds(&m.tags)).filter_map(|(id, _)| SessionId::new(id.as_str()).ok()).collect::<HashSet<_>>()
    });
    let bookmarks = q.bookmarked.then(|| {
        let marked = doc.sessions.iter().filter(|(_, m)| !m.bookmarks.is_empty());
        marked.filter_map(|(id, m)| Some((SessionId::new(id.as_str()).ok()?, m.bookmarks.clone()))).collect::<HashMap<_, _>>()
    });
    Ok(Some(SearchRequest {
        newest_first: false,
        query: raw.to_owned(),
        page,
        text: q.text,
        role: q.role.map(|r| r.as_str().to_owned()),
        after: q.after,
        before: q.before,
        tool: q.tool,
        has_link: q.has_link,
        select: Selection {
            project: q.project,
            provider: q.provider,
            session: q.session,
            names,
            tagged,
            bookmarks,
            archived: q.archived.then(|| Arc::new(doc)),
            ..Selection::default()
        },
    }))
}

#[cfg(test)]
mod tests {
    use ccm_domain::backend::meta::SessionMeta;

    use super::*;

    const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const B: &str = "bbbbbbbb-0000-4000-8000-000000000002";

    fn doc() -> MetaDoc {
        let mut doc = MetaDoc::default();
        let meta = |alias: Option<&str>, tags: &[&str], marks: &[&str]| SessionMeta {
            promoted: false,
            alias: alias.map(str::to_owned),
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            note: None,
            bookmarks: marks.iter().map(|m| (*m).to_owned()).collect(),
            mode: None,
            closed_asks: Vec::new(),
            archived_at_ms: None,
        };
        doc.sessions.insert(A.to_owned(), meta(Some("Login fix"), &["Infra", "urgent"], &["m1"]));
        doc.sessions.insert(B.to_owned(), meta(None, &["infra"], &[]));
        doc
    }

    fn utc(_: LocalDateTime) -> i32 {
        0
    }

    fn request(query: &str) -> SearchRequest {
        let got = search_request(query, 2, utc, || Ok(doc())).unwrap_or_else(|e| panic!("{e:?}"));
        got.unwrap_or_else(|| panic!("{query} runs"))
    }

    fn ids<'a>(set: impl IntoIterator<Item = &'a SessionId>) -> Vec<&'a str> {
        let mut ids: Vec<&str> = set.into_iter().map(SessionId::as_str).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn operators_map_onto_the_stores_request() {
        let r = request("from:user tool:Bash has:link in:web provider:agy fix the \"login test\"");
        assert_eq!(
            (r.query.as_str(), r.page, r.text.as_str()),
            ("from:user tool:Bash has:link in:web provider:agy fix the \"login test\"", 2, "fix the login test")
        );
        assert_eq!((r.role.as_deref(), r.tool.as_deref(), r.has_link), (Some("user"), Some("Bash"), true));
        assert_eq!((r.select.project.as_deref(), r.select.provider), (Some("web"), Some(ccm_domain::Provider::Agy)));
        assert!(
            r.select.archived.is_none() && r.select.tagged.is_none() && r.select.bookmarks.is_none() && r.select.names.is_empty(),
            "no meta read"
        );
    }

    #[test]
    fn each_date_converts_with_the_offset_in_effect_on_it() {
        // Los Angeles by date: PDT (-07:00) from March 9 to November 1, PST (-08:00) otherwise.
        let la = |at: LocalDateTime| if (at.month, at.day) > (3, 8) && (at.month, at.day) <= (11, 1) { -420 } else { -480 };
        let got = search_request("after:2026-07-01 before:2026-12-01", 0, la, || Err("never read".into()));
        let r = got.unwrap_or_else(|e| panic!("{e:?}")).unwrap_or_else(|| panic!("runs"));
        assert_eq!(r.after, Some(1_782_889_200), "local midnight in PDT: 07:00 UTC, though December is PST");
        assert_eq!(r.before, Some(1_796_112_000), "local midnight in PST: 08:00 UTC");
    }

    #[test]
    fn tags_bookmarks_and_aliases_narrow_by_the_stored_meta() {
        let r = request("tag:INFRA tag:urgent x");
        assert_eq!(ids(r.select.tagged.iter().flatten()), [A], "every tag, matched without case");
        let r = request("is:bookmarked");
        let marks = r.select.bookmarks.unwrap_or_default();
        assert_eq!((ids(marks.keys()), marks.values().cloned().collect::<Vec<_>>()), (vec![A], vec![vec!["m1".to_owned()]]));
        assert_eq!(request("is:archived").select.archived.as_deref(), Some(&doc()));
        let r = request("session:login");
        assert_eq!(
            (r.select.session.as_deref(), r.select.names.values().cloned().collect::<Vec<_>>()),
            (Some("login"), vec!["Login fix".to_owned()])
        );
    }

    #[test]
    fn a_malformed_or_empty_query_never_runs() {
        assert!(search_request("from:robot x", 0, utc, || Ok(doc())).is_err_and(|e| e.len() == 1));
        assert_eq!(search_request("  ", 0, utc, || Err("never read".into())), Ok(None));
        assert_eq!(search_request("tag:x", 0, utc, || Err("unreadable".into())), Err(vec!["unreadable".to_owned()]));
    }
}
