//! The list rules' unit tests.

use std::collections::BTreeSet;

use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::backend::projects::Place;
use ccm_domain::backend::{MetaDoc, ProjectsDoc};
use ccm_domain::workers::WorkerTally;
use ccm_domain::{LineageRefs, Provider, SessionId, SessionRow, SessionState};

use super::filter::{Admission, Candidate, Column, Filters, Reads, Sort, range};
use super::lineage::child_counts;
use super::paths::{abbreviate, absolute, expand, recent_folders, recent_matching};
use super::projects::{Folder, Places, ProjectChoice, ProjectGroup, ProjectPick, choices, groups, matching, offered, pick_label};
use super::tier::{self, Tier};
use super::time::{DAY_MS, HOUR_MS, MINUTE_MS, TimeWindow, ago};
use super::unread::{is_unread, seed};
use crate::tokens::glyphs::Status;

const HOME: Option<&str> = Some("/Users/me");
const NOW: i64 = 1_800_000_000_000;

pub(super) fn id(n: u32) -> SessionId {
    SessionId::new(format!("s{n}")).unwrap_or_else(|e| panic!("{e}"))
}

/// Session `n` in `project` at `cwd`, its last turn `ago_ms` before `NOW`.
pub(super) fn row(n: u32, project: &str, cwd: Option<&str>, provider: Provider, ago_ms: i64) -> SessionRow {
    SessionRow {
        id: id(n),
        machine: Default::default(),
        title: format!("Session {n}"),
        has_generated_title: false,
        project: project.to_owned(),
        state: SessionState::Idle,
        provider,
        cwd: cwd.map(str::to_owned),
        git_branch: None,
        file_path: format!("/f/{n}"),
        mtime_ms: NOW - ago_ms,
        last_event_ms: Some(NOW - ago_ms),
        latest_prompt: None,
        awaiting_input: false,
        open_asks: Vec::new(),
        total_tokens: u64::from(n) * 1000,
        model: None,
        effort: None,
        spawned_by: None,
        automation: None,
        lineage: LineageRefs::default(),
    }
}

fn rows() -> Vec<SessionRow> {
    vec![
        row(1, "web", Some("/Users/me/code/web"), Provider::Claude, HOUR_MS),
        row(2, "api", Some("/Users/me/code/api"), Provider::Agy, 3 * DAY_MS),
        row(3, "web", Some("/srv/web"), Provider::Claude, 10 * DAY_MS),
        row(4, "web", Some("/Users/me/code/web"), Provider::Agy, 40 * DAY_MS),
    ]
}

/// Why `f` shows `owner` with `workers` under it, every folder in no workspace.
fn admission(f: &Filters, owner: &SessionRow, workers: &[SessionRow], meta: &MetaDoc) -> Option<Admission> {
    fn stray(row: &SessionRow) -> Candidate<'_> {
        Candidate { row, place: Place::Stray, machine: None }
    }
    let projects = ProjectsDoc::default();
    f.admission(&stray(owner), || workers.iter().map(stray), &Reads { meta, projects: &projects, now_ms: NOW })
}

fn admitted(f: &Filters, rows: &[SessionRow], meta: &MetaDoc) -> Vec<u32> {
    rows.iter().filter(|r| admission(f, r, &[], meta).is_some()).filter_map(|r| r.id.as_str()[1..].parse().ok()).collect()
}

#[test]
fn ago_names_the_largest_whole_unit_and_the_future_is_now() {
    let cases = [(0, "now"), (59_999, "now"), (MINUTE_MS, "1m"), (5 * HOUR_MS, "5h"), (2 * DAY_MS, "2d"), (15 * DAY_MS, "2w")];
    for (gone, want) in cases {
        assert_eq!(ago(NOW, NOW - gone), want, "{gone} ms");
    }
    assert_eq!(ago(NOW, NOW - 65 * DAY_MS), "2mo");
    assert_eq!(ago(NOW, NOW - 800 * DAY_MS), "2y");
    assert_eq!(ago(NOW, NOW + HOUR_MS), "now");
}

#[test]
fn each_filter_narrows_and_together_they_intersect() {
    let rows = rows();
    let mut meta = MetaDoc::default();
    meta.sessions.insert("s2".into(), SessionMeta { tags: vec!["bug".into()], ..SessionMeta::default() });
    meta.sessions.insert("s3".into(), SessionMeta { tags: vec!["perf".into()], alias: Some("Cache".into()), ..SessionMeta::default() });
    let mut f = Filters::default();
    assert!(f.is_empty());
    assert_eq!(admitted(&f, &rows, &meta), [1, 2, 3, 4]);
    f.provider = Some(Provider::Agy);
    assert_eq!(admitted(&f, &rows, &meta), [2, 4]);
    f.provider = None;
    f.window = Some(TimeWindow::Week);
    assert_eq!(admitted(&f, &rows, &meta), [1, 2]);
    f.window = Some(TimeWindow::Month);
    assert_eq!(admitted(&f, &rows, &meta), [1, 2, 3]);
    f.window = None;
    f.tags = BTreeSet::from(["bug".to_owned(), "perf".to_owned()]);
    assert_eq!(admitted(&f, &rows, &meta), [2, 3], "any of the tags");
    f.project = Some(ProjectPick::Name("web".into()));
    assert_eq!(admitted(&f, &rows, &meta), [3]);
    f.tags.clear();
    f.project = Some(ProjectPick::Dir(Folder::local("/Users/me/code/web")));
    assert_eq!(admitted(&f, &rows, &meta), [1, 4]);
    f.project = None;
    f.text.replace_text("cache");
    assert_eq!(admitted(&f, &rows, &meta), [3], "the name box matches the alias");
    assert!(!f.is_empty());
    f.clear();
    assert!(f.is_empty() && f.text.text.is_empty());
}

#[test]
fn sorts_order_the_admitted_rows_and_ties_stay_newest_first() {
    let mut rows = rows();
    rows[2].total_tokens = rows[3].total_tokens;
    let mut meta = MetaDoc::default();
    meta.sessions.insert("s4".into(), SessionMeta { alias: Some("Alpha".into()), ..SessionMeta::default() });
    let order = |sort: Sort| {
        let mut at: Vec<usize> = (0..rows.len()).rev().collect();
        sort.order(&mut at, &rows.iter().collect::<Vec<_>>(), &meta, |r| r.project.clone());
        at.iter().map(|i| i + 1).collect::<Vec<_>>()
    };
    let by = |column: Column, descending: bool| order(Sort { column, descending });
    assert_eq!(Sort::default(), Sort { column: Column::Updated, descending: true }, "newest first");
    assert_eq!(by(Column::Updated, true), [1, 2, 3, 4]);
    assert_eq!(by(Column::Updated, false), [4, 3, 2, 1]);
    assert_eq!(by(Column::Title, false), [4, 1, 2, 3], "the alias names it");
    assert_eq!(by(Column::Title, true), [3, 2, 1, 4]);
    assert_eq!(by(Column::Tokens, true), [4, 3, 2, 1], "a tie keeps the order it came in");
    assert_eq!(by(Column::Tokens, false), [1, 2, 4, 3], "either way");
    assert_eq!(by(Column::Project, false), [2, 4, 3, 1]);
}

#[test]
fn each_status_falls_in_its_tier_and_tiers_run_waiting_unread_running_then_the_rest() {
    let tiers = [Status::Running, Status::Waiting, Status::Unread, Status::Idle].map(Tier::of);
    assert_eq!(tiers, [Tier::Running, Tier::Waiting, Tier::Unread, Tier::Other]);
    let mut sorted = tiers;
    sorted.sort();
    assert_eq!(sorted, [Tier::Waiting, Tier::Unread, Tier::Running, Tier::Other]);
}

#[test]
fn rows_group_by_tier_and_every_sort_orders_them_within_each_tier() {
    let rows: Vec<SessionRow> = (1..=8).map(|n| row(n, &format!("p{}", 9 - n), None, Provider::Claude, i64::from(n) * HOUR_MS)).collect();
    // Two rows per tier, interleaved so no sort happens to group them already.
    let tier_of = |at: usize| [Tier::Other, Tier::Running, Tier::Waiting, Tier::Unread][at % 4];
    let meta = MetaDoc::default();
    for column in Column::ALL {
        for descending in [true, false] {
            let sort = Sort { column, descending };
            let mut sorted: Vec<usize> = (0..rows.len()).collect();
            sort.order(&mut sorted, &rows.iter().collect::<Vec<_>>(), &meta, |r| r.project.clone());
            let mut grouped = sorted.clone();
            tier::group(&mut grouped, tier_of);
            let tiers: Vec<Tier> = grouped.iter().map(|&at| tier_of(at)).collect();
            assert!(tiers.is_sorted(), "{sort:?}: {tiers:?}");
            for tier in [Tier::Waiting, Tier::Unread, Tier::Running, Tier::Other] {
                let within = |at: &[usize]| at.iter().copied().filter(|&i| tier_of(i) == tier).collect::<Vec<_>>();
                assert_eq!(within(&grouped), within(&sorted), "{sort:?} orders {tier:?}");
            }
        }
    }
    let updated = |descending: bool| {
        let mut at: Vec<usize> = (0..rows.len()).collect();
        Sort { column: Column::Updated, descending }.order(&mut at, &rows.iter().collect::<Vec<_>>(), &meta, |r| r.project.clone());
        tier::group(&mut at, tier_of);
        at.iter().map(|i| i + 1).collect::<Vec<_>>()
    };
    assert_eq!(updated(true), [3, 7, 4, 8, 2, 6, 1, 5], "newest first within each tier");
    assert_eq!(updated(false), [7, 3, 8, 4, 6, 2, 5, 1], "oldest first within each tier");
}

#[test]
fn a_header_press_flips_its_column_or_sorts_another_descending() {
    let sort = Sort::default();
    assert_eq!(sort.pressed(Column::Updated), Sort { column: Column::Updated, descending: false });
    assert_eq!(sort.pressed(Column::Updated).pressed(Column::Updated), sort);
    assert_eq!(sort.pressed(Column::Updated).pressed(Column::Title), Sort { column: Column::Title, descending: true });
}

#[test]
fn a_range_runs_between_anchor_and_target_either_way() {
    let ids: Vec<SessionId> = (1..=5).map(id).collect();
    let order: Vec<&SessionId> = ids.iter().collect();
    assert_eq!(range(&order, Some(&id(2)), &id(4)), [id(2), id(3), id(4)]);
    assert_eq!(range(&order, Some(&id(5)), &id(3)), [id(3), id(4), id(5)]);
    assert_eq!(range(&order, Some(&id(9)), &id(3)), [id(3)], "an anchor the filters hide");
    assert_eq!(range(&order, None, &id(1)), [id(1)]);
}

#[test]
fn tilde_paths_expand_and_home_abbreviates() {
    assert_eq!(expand("~/code/web", HOME), "/Users/me/code/web");
    assert_eq!(expand(" ~ ", HOME), "/Users/me");
    assert_eq!(expand("~bob/x", HOME), "~bob/x", "another user's home is left alone");
    assert_eq!(absolute("~/x", HOME).as_deref(), Some("/Users/me/x"));
    assert_eq!(absolute("~bob/x", HOME), None, "another user's home is no folder to start in");
    assert_eq!((absolute("code/web", HOME), absolute("~/x", None)), (None, None));
    assert_eq!(expand("~/x", None), "~/x");
    assert_eq!(expand("/srv/web", HOME), "/srv/web");
    assert_eq!(abbreviate("/Users/me/code", HOME), "~/code");
    assert_eq!(abbreviate("/Users/meg/code", HOME), "/Users/meg/code");
    assert_eq!(recent_folders(&rows(), 2), ["/Users/me/code/web", "/Users/me/code/api"]);
    assert_eq!(recent_folders(&rows(), 9).len(), 3, "each folder once");
}

/// `+ New` under a project of many folders: typing finds a folder older than the newest few the menu shows.
#[test]
fn a_query_finds_a_folder_past_the_recent_cap() {
    assert_eq!(recent_matching(&rows(), "", HOME, 1), ["/Users/me/code/web"]);
    assert_eq!(recent_matching(&rows(), "srv", HOME, 1), ["/srv/web"], "third newest, beyond a cap of one");
    assert_eq!(recent_matching(&rows(), "~/code", HOME, 9), ["/Users/me/code/web", "/Users/me/code/api"], "as shown, with ~");
}

#[test]
fn every_listed_session_starts_read_and_only_a_newer_turn_is_unread() {
    let mut rows = rows();
    rows[1].awaiting_input = true;
    let viewed = seed(&rows);
    for r in &rows {
        assert!(!is_unread(r, viewed.get(&r.id).copied()), "{} was read at launch, a finished reply included", r.id);
    }
    let mut newer = rows[1].clone();
    newer.last_event_ms = newer.last_event_ms.map(|t| t + 1);
    assert!(is_unread(&newer, viewed.get(&newer.id).copied()));
    let mut later = row(9, "web", None, Provider::Claude, 0);
    later.awaiting_input = true;
    assert!(!is_unread(&later, None), "a session no window showed is never unread, as the status file says");
}

#[test]
fn children_count_forks_and_copies_under_their_parent() {
    let mut rows = rows();
    rows[1].lineage.forked_from = Some(id(1));
    rows[2].lineage.copied_from = Some(id(1));
    rows[3].lineage.forked_from = Some(id(2));
    let counts = child_counts(&rows);
    assert_eq!((counts.get(&id(1)), counts.get(&id(2)), counts.get(&id(3))), (Some(&2), Some(&1), None));
}

#[test]
fn the_default_project_setting_names_a_project_or_a_folder() {
    assert_eq!(ProjectPick::parse("name:web", &Places::local(HOME)), Some(ProjectPick::Name("web".into())));
    assert_eq!(ProjectPick::parse("dir:~/code/web", &Places::local(HOME)), Some(ProjectPick::Dir(Folder::local("/Users/me/code/web"))));
    for none in ["", "name:", "web", "path:/x"] {
        assert_eq!(ProjectPick::parse(none, &Places::local(HOME)), None, "{none:?}");
    }
    for pick in [ProjectPick::Name("web".into()), ProjectPick::Dir(Folder::local("/srv/web"))] {
        assert_eq!(
            ProjectPick::parse(&pick.setting(&Places::local(HOME)), &Places::local(HOME)),
            Some(pick),
            "Settings stores what it reads back"
        );
    }
}

fn group(name: &str, cwds: &[&str]) -> ProjectGroup {
    ProjectGroup { name: name.into(), cwds: cwds.iter().map(|c| Folder::local(*c)).collect() }
}

/// Each row's label, section and whether a rule sits above it.
fn rows_of(choices: &[ProjectChoice]) -> Vec<(&str, Option<&str>, bool)> {
    choices.iter().map(|c| (c.label.as_str(), c.section.as_deref(), c.divider)).collect()
}

#[test]
fn projects_group_by_name_in_name_order_with_their_folders_sorted_once() {
    let rows = rows();
    assert_eq!(groups(&rows), [group("api", &["/Users/me/code/api"]), group("web", &["/Users/me/code/web", "/srv/web"])]);
    let named: Vec<SessionRow> =
        ["Zed", "api", "beta"].iter().enumerate().map(|(n, p)| row(n as u32, p, None, Provider::Claude, 0)).collect();
    let order: Vec<String> = groups(&named).into_iter().map(|g| g.name).collect();
    assert_eq!(order, ["api", "beta", "Zed"], "case-insensitively, as localeCompare orders them");
    assert_eq!(
        ProjectPick::Name("api".into()).folder(&rows, &ProjectsDoc::default()).map(|f| f.path).as_deref(),
        Some("/Users/me/code/api")
    );
    assert_eq!(ProjectPick::Name("web".into()).folder(&rows, &ProjectsDoc::default()), None, "two folders");
    assert_eq!(
        ProjectPick::Dir(Folder::local("/srv/web")).folder(&rows, &ProjectsDoc::default()).map(|f| f.path).as_deref(),
        Some("/srv/web")
    );
}

#[test]
fn a_session_without_a_folder_neither_splits_its_project_nor_drops_it() {
    let rows =
        [row(1, "web", Some("/x"), Provider::Claude, 0), row(2, "web", None, Provider::Claude, 0), row(3, "api", None, Provider::Agy, 0)];
    assert_eq!(groups(&rows), [group("api", &[]), group("web", &["/x"])]);
    let listed = choices(&groups(&rows), None, "", "All folders", &Places::local(HOME));
    let api = &listed[1];
    assert_eq!((api.pick.clone(), api.folder.as_deref(), api.section.as_deref()), (Some(ProjectPick::Name("api".into())), None, None));
    assert_eq!(listed[2].pick, Some(ProjectPick::Name("web".into())), "one folder and none is no collision");
}

#[test]
fn a_plain_word_matches_names_only_and_a_slash_searches_folders() {
    let all = groups(&rows());
    let web = group("web", &["/Users/me/code/web", "/srv/web"]);
    assert_eq!(matching(&all, "web"), std::slice::from_ref(&web), "every folder of a matching name");
    assert_eq!(matching(&all, " WEB "), [web]);
    assert_eq!(matching(&all, "srv"), [], "a plain word never searches folders");
    assert_eq!(matching(&all, "/SRV"), [group("web", &["/srv/web"])], "a path narrows its group to the folders holding it");
    assert_eq!(matching(&all, ""), all);
    let typed = choices(&all, None, "/srv", "All folders", &Places::local(HOME));
    assert_eq!(rows_of(&typed), [("/srv/web", Some("web"), false)], "the one folder a path keeps, still under its name");
    assert_eq!(typed[0].pick, Some(ProjectPick::Dir(Folder::local("/srv/web"))), "so the pick names that folder alone");
}

#[test]
fn a_unique_project_lists_its_name_and_a_shared_one_its_folders_under_its_name() {
    let listed = choices(&groups(&rows()), None, "", "All folders", &Places::local(HOME));
    assert_eq!(
        rows_of(&listed),
        [("All folders", None, false), ("api", None, false), ("~/code/web", Some("web"), false), ("/srv/web", Some("web"), false)]
    );
    let folders: Vec<Option<&str>> = listed.iter().map(|c| c.folder.as_deref()).collect();
    assert_eq!(folders, [None, Some("/Users/me/code/api"), Some("/Users/me/code/web"), Some("/srv/web")], "each tooltip whole");
    assert_eq!(listed[2].pick, Some(ProjectPick::Dir(Folder::local("/Users/me/code/web"))));
    let all = groups(&rows());
    assert_eq!(
        pick_label(&ProjectPick::Dir(Folder::local("/srv/web")), &all, &Places::local(HOME), &ProjectsDoc::default()),
        "web · /srv/web"
    );
    assert_eq!(
        pick_label(&ProjectPick::Dir(Folder::local("/Users/me/code/api")), &all, &Places::local(HOME), &ProjectsDoc::default()),
        "~/code/api"
    );
    assert_eq!(pick_label(&ProjectPick::Name("api".into()), &all, &Places::local(HOME), &ProjectsDoc::default()), "api");
}

#[test]
fn the_pick_moves_to_the_top_without_its_section_and_rules_off_the_rest() {
    let all = groups(&rows());
    let srv = ProjectPick::Dir(Folder::local("/srv/web"));
    let listed = choices(&all, Some(&srv), "", "All folders", &Places::local(HOME));
    assert_eq!(
        rows_of(&listed),
        [("/srv/web", None, false), ("All folders", None, true), ("api", None, false), ("~/code/web", Some("web"), false)]
    );
    assert!(!choices(&all, None, "", "All folders", &Places::local(HOME))[0].divider, "none picked: the list as it is");
    let typed = choices(&all, Some(&srv), "/", "All folders", &Places::local(HOME));
    assert_eq!(rows_of(&typed), [("/srv/web", None, false), ("api", None, true), ("~/code/web", Some("web"), false)]);
}

#[test]
fn narrowing_keeps_the_pick_merged_into_its_project() {
    let all = groups(&rows());
    let web = group("web", &["/Users/me/code/web"]);
    let api = ProjectPick::Name("api".into());
    assert_eq!(offered(&all, vec![web.clone()], Some(&api)), [group("api", &["/Users/me/code/api"]), web.clone()]);
    let srv = ProjectPick::Dir(Folder::local("/srv/web"));
    assert_eq!(offered(&all, vec![web.clone()], Some(&srv)), [group("web", &["/Users/me/code/web", "/srv/web"])], "sorted in");
    assert_eq!(offered(&all, vec![web.clone()], None), std::slice::from_ref(&web));
    assert_eq!(offered(&all, vec![web.clone()], Some(&ProjectPick::Name("gone".into()))), [web]);
}

#[test]
fn time_windows_count_back_from_now() {
    assert!(TimeWindow::Day.admits(NOW - DAY_MS, NOW));
    assert!(!TimeWindow::Day.admits(NOW - DAY_MS - 1, NOW));
    assert_eq!(TimeWindow::ALL.map(TimeWindow::label), ["Last 24 hours", "Last 7 days", "Last 30 days"]);
}

#[test]
fn a_tag_filter_admits_a_session_tagged_in_another_case() {
    let mut meta = MetaDoc::default();
    meta.sessions.insert(id(1).to_string(), SessionMeta { tags: vec!["Bug".into()], ..SessionMeta::default() });
    let f = Filters { tags: ["bug".to_owned()].into(), ..Filters::default() };
    assert_eq!(admission(&f, &row(1, "web", None, Provider::Claude, 0), &[], &meta), Some(Admission::Own));
}

#[test]
fn workers_admit_their_owner_by_name_or_work_and_never_by_the_other_filters() {
    let meta = MetaDoc::default();
    let owner = row(1, "web", Some("/w/web"), Provider::Claude, HOUR_MS);
    let workers = [row(2, "api", Some("/w/api"), Provider::Agy, 0), row(3, "api", Some("/w/api"), Provider::Agy, 0)];
    let why = |f: &Filters| admission(f, &owner, &workers, &meta);
    let named = |text: &str| Filters { text: rune::TextEdit::new(text), ..Filters::default() };
    assert_eq!(why(&named("session 1")), Some(Admission::Own));
    assert_eq!(why(&named("session")), Some(Admission::Own), "the owner's own match needs no worker");
    assert_eq!(why(&named("session 2")).and_then(Admission::says).as_deref(), Some("1 worker matches"));
    assert_eq!(why(&named("api")).and_then(Admission::says).as_deref(), Some("2 workers match"));
    assert_eq!(why(&named("nothing")), None);
    let at = |name: &str| Filters { project: Some(ProjectPick::Name(name.into())), ..Filters::default() };
    assert_eq!(why(&at("web")), Some(Admission::Own));
    assert_eq!(why(&at("api")).and_then(Admission::says).as_deref(), Some("2 workers here"));
    assert_eq!(why(&at("docs")), None);
    assert_eq!(why(&Filters { provider: Some(Provider::Agy), ..Filters::default() }), None, "the owner runs on Claude");
    assert_eq!(why(&Filters { provider: Some(Provider::Agy), ..named("api") }), None);
}

#[test]
fn the_name_and_the_work_together_need_one_worker_that_is_both() {
    let meta = MetaDoc::default();
    let owner = row(1, "web", Some("/w/web"), Provider::Claude, HOUR_MS);
    let (named, there) = (row(2, "docs", None, Provider::Claude, 0), row(3, "api", None, Provider::Claude, 0));
    let both = SessionRow { title: "Session 2 again".into(), ..row(4, "api", None, Provider::Claude, 0) };
    let filters = |text: &str, project: &str| Filters {
        text: rune::TextEdit::new(text),
        project: Some(ProjectPick::Name(project.into())),
        ..Filters::default()
    };
    let apart = [named, there];
    assert_eq!(admission(&filters("session 2", "api"), &owner, &apart, &meta), None, "one has the name, the other the work");
    let with = [apart[0].clone(), apart[1].clone(), both];
    assert_eq!(admission(&filters("session 2", "api"), &owner, &with, &meta), Some(Admission::Matching(1)), "only the one that is both");
    assert_eq!(admission(&filters("session 1", "api"), &owner, &with, &meta), Some(Admission::Here(2)), "the owner has the name");
    assert_eq!(admission(&filters("session 2", "web"), &owner, &with, &meta), Some(Admission::Matching(2)), "the owner is there");
}

#[test]
fn an_owner_rolls_up_its_workers_under_its_own_news() {
    let tally =
        |running, background, waiting, escalated| WorkerTally { total: 5, running, background, waiting, escalated, escalated_id: None };
    let (none, some, asks, held) = (tally(0, 0, 0, 0), tally(1, 0, 0, 0), tally(0, 0, 1, 1), tally(0, 0, 1, 0));
    let cases = [
        (Status::Idle, &none, Status::Idle),
        (Status::Idle, &some, Status::Background),
        (Status::Idle, &tally(0, 1, 0, 0), Status::Background),
        (Status::Idle, &held, Status::Background),
        (Status::Unread, &some, Status::Unread),
        (Status::Running, &held, Status::Running),
        (Status::Background, &none, Status::Background),
        (Status::Waiting, &none, Status::Waiting),
        (Status::Offline, &none, Status::Offline),
        (Status::Unread, &asks, Status::Waiting),
        (Status::Running, &asks, Status::Waiting),
    ];
    for (own, workers, want) in cases {
        assert_eq!(tier::roll_up(own, workers), want, "{own:?} over {workers:?}");
    }
}

#[test]
fn a_remote_default_project_names_its_machine_even_when_the_label_holds_a_colon() {
    let places = Places {
        homes: [(remote("lab"), "/home/z".to_owned())].into(),
        labels: [(remote("lab"), "lab".to_owned()), (remote("lab:2"), "lab:2".to_owned())].into(),
    };
    let dir = |machine: &str, path: &str| Some(ProjectPick::Dir(Folder { machine: remote(machine), path: path.into() }));
    assert_eq!(ProjectPick::parse("dir@lab:2:/srv/web", &places), dir("lab:2", "/srv/web"), "the longest known label");
    assert_eq!(ProjectPick::parse("dir@lab:~/web", &places), dir("lab", "/home/z/web"), "~ is that machine's home");
    assert_eq!(ProjectPick::parse("dir@gone:/x", &places), None, "a machine not known yet names nothing");
    let pick = ProjectPick::Dir(Folder { machine: remote("lab:2"), path: "/a:b".into() });
    assert_eq!(ProjectPick::parse(&pick.setting(&places), &places), Some(pick), "Settings stores what it reads back");
}

fn remote(label: &str) -> ccm_domain::MachineId {
    ccm_domain::MachineId::Remote(format!("id-{label}"))
}

#[test]
fn a_zed_ssh_target_encodes_what_would_end_its_path_and_never_doubles_the_scheme() {
    assert_eq!(super::paths::ssh_url("omarchy", "/home/z/my dir/a#b?.rs", Some(3)), "ssh://omarchy/home/z/my%20dir/a%23b%3F.rs:3");
    assert_eq!(super::paths::ssh_url("ssh://dev@box/", "/srv/100%", None), "ssh://dev@box/srv/100%25");
}
