//! Global find: the selection narrows the listed sessions to candidate files, the message filters run in core, and
//! pages of 200 continue by skipping, with each hit's match located in its snippet.

use std::collections::{HashMap, HashSet};

use ccm_core::store::{SearchRequest, Selection};
use ccm_domain::backend::find::FindPage;
use ccm_domain::{Provider, SessionRow};
use claude_code_manager_core::store::agy::testkit::Fixture;

use super::{RICH, RICH_ID, line, rows, store, temp, u, user, write_session};
use crate::sid;

const MANY: &str = "dddddddd-4444-4444-8444-000000000004";

/// The rich session, one with 250 matching prompts, and an Agy session.
fn fixture() -> (tempfile::TempDir, Vec<SessionRow>, String) {
    let (tmp, dir) = temp();
    let (claude, agy) = (dir.join("claude"), dir.join("agy"));
    write_session(&claude, "-work-app", RICH_ID, RICH);
    let many: String = (0..250u8).map(|i| line(user(&format!("needle {i}")), MANY, i, None, u32::from(i))).collect();
    write_session(&claude, "-work-other", MANY, &many);
    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(&agy, cid, "/work/agy-app");
    session.user("are the tests green").planner("The tests pass on agy too.", &[]);
    session.write();
    let rows = rows(&store(Some(&claude), Some(&agy)));
    (tmp, rows, cid.to_string())
}

fn find(rows: &[SessionRow], request: SearchRequest) -> FindPage {
    store(None, None).search(rows, &request)
}

fn text(t: &str) -> SearchRequest {
    SearchRequest { query: t.to_owned(), text: t.to_owned(), ..Default::default() }
}

fn sessions(page: &FindPage) -> HashSet<String> {
    page.hits.iter().map(|h| h.session.to_string()).collect()
}

#[test]
fn text_matches_both_providers_with_the_match_located_in_the_snippet() {
    let (_tmp, rows, agy) = fixture();
    let page = find(&rows, text("TESTS PASS"));
    assert_eq!((page.query.as_str(), page.page, page.truncated), ("TESTS PASS", 0, false));
    assert_eq!(sessions(&page), HashSet::from([RICH_ID.to_owned(), agy.clone()]));
    for hit in &page.hits {
        assert!(!hit.ranges.is_empty(), "{hit:?}");
        for &(start, end) in &hit.ranges {
            assert_eq!(hit.snippet.get(start as usize..end as usize).map(str::to_lowercase).as_deref(), Some("tests pass"), "{hit:?}");
        }
        assert!(hit.match_count as usize >= hit.ranges.len(), "{hit:?}");
        assert!(!hit.message_uuid.is_empty() && hit.at_ms.is_some(), "{hit:?}");
    }
    let rich = page.hits.iter().find(|h| h.session.as_str() == RICH_ID && h.role == "assistant");
    assert_eq!(rich.map(|h| h.message_uuid.as_str()), Some(u(5).as_str()));

    let by_provider =
        find(&rows, SearchRequest { select: Selection { provider: Some(Provider::Agy), ..Default::default() }, ..text("tests pass") });
    assert_eq!(sessions(&by_provider), HashSet::from([agy]));
}

#[test]
fn a_session_whose_id_is_no_uuid_is_searched_under_its_own_id() {
    let (_tmp, rows, _) = fixture();
    let id = "ses_0d43eb1c2ffeAbCdEfGhIjKlMn";
    let rows: Vec<SessionRow> = rows.into_iter().filter(|r| r.id.as_str() == RICH_ID).map(|r| SessionRow { id: sid(id), ..r }).collect();
    for newest_first in [false, true] {
        let session = Some("SES_0d43EB".to_owned());
        let page = find(&rows, SearchRequest { newest_first, select: Selection { session, ..Default::default() }, ..text("tests pass") });
        assert_eq!(sessions(&page), HashSet::from([id.to_owned()]), "newest first: {newest_first}");
    }
}

#[test]
fn role_time_and_selection_filters_narrow_the_hits() {
    let (_tmp, rows, _) = fixture();
    let users = find(&rows, SearchRequest { role: Some("user".to_owned()), ..text("tests") });
    assert!(!users.hits.is_empty() && users.hits.iter().all(|h| h.role == "user"), "{users:?}");

    // 10:00:05 exclusive: the rich session's first reply (10:00:04) is in, the later ones out.
    let before = find(&rows, SearchRequest { before: Some(1_796_032_805), ..text("lint") });
    assert!(before.hits.is_empty(), "{before:?}");
    let claude = Selection { provider: Some(Provider::Claude), ..Default::default() };
    let early = find(&rows, SearchRequest { before: Some(1_796_032_805), select: claude, ..text("tests pass") });
    assert_eq!(early.hits.iter().map(|h| h.message_uuid.clone()).collect::<Vec<_>>(), [u(5)]);

    let select = |s: Selection| find(&rows, SearchRequest { select: s, ..text("tests pass") });
    assert!(select(Selection { project: Some("OTHER".to_owned()), ..Default::default() }).hits.is_empty());
    assert_eq!(sessions(&select(Selection { project: Some("APP".to_owned()), ..Default::default() })).len(), 2, "agy-app holds app too");
    assert_eq!(
        sessions(&select(Selection { session: Some("AAAAAAAA".to_owned()), ..Default::default() })),
        HashSet::from([RICH_ID.to_owned()])
    );
    let names = HashMap::from([(sid(RICH_ID), "My nightly run".to_owned())]);
    let named = select(Selection { session: Some("nightly".to_owned()), names, ..Default::default() });
    assert_eq!(sessions(&named), HashSet::from([RICH_ID.to_owned()]));
    assert!(select(Selection { tagged: Some(HashSet::new()), ..Default::default() }).hits.is_empty(), "no session holds the tag");

    // Sessions only grow: one last written before `after` cannot hold a newer message.
    let future = find(&rows, SearchRequest { after: Some(i64::from(u32::MAX)), ..text("tests") });
    assert!(future.hits.is_empty());
    // The narrowing reads the listed mtime, not the file: a row listed as last written before `after` is not opened.
    let after = Some(1_796_032_800);
    assert!(!find(&rows, SearchRequest { after, ..text("tests pass") }).hits.is_empty());
    let stale: Vec<SessionRow> = rows.iter().cloned().map(|r| SessionRow { mtime_ms: 1_796_032_799_000, ..r }).collect();
    assert!(find(&stale, SearchRequest { after, ..text("tests pass") }).hits.is_empty());
}

#[test]
fn bookmarked_finds_only_the_marked_messages() {
    let (_tmp, rows, _) = fixture();
    let marks = HashMap::from([(sid(RICH_ID), vec![u(5)])]);
    let page = find(&rows, SearchRequest { select: Selection { bookmarks: Some(marks), ..Default::default() }, ..text("") });
    assert_eq!(page.hits.iter().map(|h| (h.session.to_string(), h.message_uuid.clone())).collect::<Vec<_>>(), [(RICH_ID.to_owned(), u(5))]);
}

#[test]
fn pages_of_two_hundred_continue_where_the_last_stopped() {
    let (_tmp, rows, _) = fixture();
    let sorted = |page| find(&rows, SearchRequest { newest_first: true, page, ..text("needle") });
    let (recent, older) = (sorted(0), sorted(1));
    assert_eq!((recent.hits.len(), older.hits.len()), (200, 50));
    assert!(recent.hits.iter().chain(&older.hits).map(|h| std::cmp::Reverse(h.at_ms)).is_sorted(), "sort candidates before slicing pages");
    assert_eq!(recent.hits[0].snippet, "needle 249");
    let first = find(&rows, text("needle"));
    assert_eq!((first.hits.len(), first.truncated), (200, true));
    let second = find(&rows, SearchRequest { page: 1, ..text("needle") });
    assert_eq!((second.page, second.hits.len(), second.truncated), (1, 50, false));
    let firsts: HashSet<&str> = first.hits.iter().map(|h| h.snippet.as_str()).collect();
    assert!(second.hits.iter().all(|h| !firsts.contains(h.snippet.as_str())), "no hit repeats across pages");
}
