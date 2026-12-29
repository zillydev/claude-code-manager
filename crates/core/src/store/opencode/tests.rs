mod draw;
mod family;
mod find;
mod kit;
mod list;
mod read;

use std::collections::HashMap;

use super::testkit::{Store, FIXTURES};
use super::*;
use crate::store::sqlite::sidecar;
use crate::store::{self, paths, Provider};

/// `multi`'s five sessions: two prompted, two never prompted, and one prompted and archived.
const PROMPTED: [&str; 2] = ["ses_d43dd33bcffeL1SgWUQFwQRoOU", "ses_d43dd3187ffeKq1uni2MbvIN5O"];
const EMPTY: &str = "ses_d43dd3163ffd5zTVSvh36QVIsT";
const ARCHIVED: &str = "ses_d43dd315fffeNOQkYW7zDrYUl4";

impl Store {
    /// Every session of the database, listed or not.
    fn every(&self) -> Vec<Locator> {
        let mut ids = self.writer.prepare("select id from session_v2 order by time_created, id").unwrap();
        let ids = ids.query_map([], |r| r.get::<_, String>(0)).unwrap();
        ids.map(|id| self.session(&id.unwrap())).collect()
    }
}

/// The turns the app draws of `session`, with no picture kept outside its rows.
fn opened(session: &Locator, generating: store::Generating) -> crate::session::render::RenderedSession {
    transcript::open(&session.path(), String::new(), generating, &call::Media::unloaded()).unwrap()
}

fn session(db: &Path, id: &str) -> Locator {
    Locator { db: db.to_path_buf(), id: id.to_owned() }
}

type Env<'a> = &'a [(&'a str, &'a str)];

/// The folders in an environment of `vars` with the home `/h`.
fn home(vars: Env) -> Option<Home> {
    let vars: HashMap<&str, &str> = vars.iter().copied().collect();
    Home::from_vars(|key| vars.get(key).map(Into::into), Some(Path::new("/h"))).unwrap()
}

fn folders(db: &str, data: &str, state: &str, config: &str) -> Option<Home> {
    Some(Home { db: db.into(), data: data.into(), state: state.into(), config: config.into() })
}

#[test]
fn the_folders_are_the_ones_opencode_itself_uses() {
    let default = folders("/h/.local/share/opencode/opencode.db", "/h/.local/share/opencode", "/h/.local/state/opencode", "/h/.config/opencode");
    assert_eq!(home(&[]), default);
    assert_eq!(home(&LOGIN_VARS.map(|key| (key, ""))), default, "an empty variable is an unset one");
    assert_eq!(
        home(&[("XDG_DATA_HOME", "/x/data"), ("XDG_STATE_HOME", "/x/state"), ("XDG_CONFIG_HOME", "/x/config")]),
        folders("/x/data/opencode/opencode.db", "/x/data/opencode", "/x/state/opencode", "/x/config/opencode")
    );
    let config = |vars: Env| home(vars).map(|h| h.config);
    let own = [("OPENCODE_CONFIG_DIR", "/x/my-config"), ("XDG_CONFIG_HOME", "/x/config")];
    assert_eq!(config(&own), Some("/x/my-config".into()), "its own variable names the folder itself");
    let db = |vars: Env| home(vars).map(|h| (h.db.display().to_string(), h.data.display().to_string()));
    let moved = |db: &str, data: &str| Some((db.to_owned(), data.to_owned()));
    assert_eq!(db(&[("OPENCODE_DB", "/x/my.db")]), moved("/x/my.db", "/h/.local/share/opencode"), "the database moves alone");
    assert_eq!(db(&[("OPENCODE_DB", "my.db"), ("XDG_DATA_HOME", "/x")]), moved("/x/opencode/my.db", "/x/opencode"));
    assert_eq!(db(&[("OPENCODE_DB", ":memory:")]), None, "no other process can read it");
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(home(&[("XDG_STATE_HOME", "rel")]).unwrap().state, cwd.join("rel/opencode"));
    assert_eq!(config(&[("OPENCODE_CONFIG_DIR", "rel")]), Some(cwd.join("rel")));
}

#[test]
fn no_home_leaves_only_folders_that_are_all_named() {
    let bare = |vars: Env| {
        let vars: HashMap<&str, &str> = vars.iter().copied().collect();
        Home::from_vars(|key| vars.get(key).map(Into::into), None).unwrap()
    };
    assert_eq!(bare(&[("XDG_DATA_HOME", "/x")]), None);
    for config in ["XDG_CONFIG_HOME", "OPENCODE_CONFIG_DIR"] {
        assert!(bare(&[("XDG_DATA_HOME", "/x"), ("XDG_STATE_HOME", "/x"), (config, "/x")]).is_some(), "{config}");
    }
}

#[test]
fn a_tests_folder_holds_everything_whatever_else_the_environment_names() {
    let sandbox = folders("/t/data/opencode/opencode.db", "/t/data/opencode", "/t/state/opencode", "/t/config/opencode");
    assert_eq!(home(&[("CCM_OPENCODE_HOME", "/t")]), sandbox);
    let users = [
        ("CCM_OPENCODE_HOME", "/t"),
        ("OPENCODE_DB", "/users/own.db"),
        ("OPENCODE_CONFIG_DIR", "/users/own"),
        ("XDG_DATA_HOME", "/users"),
        ("XDG_STATE_HOME", "/users"),
    ];
    assert_eq!(home(&users), sandbox, "the user's own exports never reach their database or settings");
}

/// `opencode` reads the environment without `CCM_OPENCODE_HOME`, which only ccm knows.
#[test]
fn an_opencode_told_what_it_lacks_uses_the_same_folders() {
    let environments: [Env; 10] = [
        &[],
        &[("OPENCODE_DB", "/x/my.db")],
        &[("OPENCODE_DB", "")],
        &[("OPENCODE_DB", ":memory:")],
        &[("XDG_DATA_HOME", "/x/data"), ("XDG_STATE_HOME", "/x/state"), ("XDG_CONFIG_HOME", "/x/config")],
        &[("XDG_DATA_HOME", "relative"), ("OPENCODE_DB", "my.db")],
        &[("CCM_OPENCODE_HOME", "/t"), ("OPENCODE_DB", "/users/own.db")],
        &[("OPENCODE_CONFIG_DIR", "/x/my-config"), ("XDG_CONFIG_HOME", "/x/config")],
        &[("OPENCODE_CONFIG_DIR", "relative")],
        &[("CCM_OPENCODE_HOME", "/t"), ("OPENCODE_CONFIG_DIR", "/users/own")],
    ];
    let mut checked = 0;
    for ours in environments.iter().filter_map(|vars| home(vars)) {
        for theirs in environments {
            let mut vars: HashMap<String, OsString> = theirs.iter().map(|(k, v)| (k.to_string(), v.into())).collect();
            let missing = ours.env(|key| vars.get(key).cloned(), Some(Path::new("/h")));
            vars.extend(missing.into_iter().map(|(k, v)| (k, v.into())));
            // Its own rule for an empty database variable differs, so one must never be left to it.
            assert_ne!(vars.get(DB_VAR), Some(&OsString::new()), "{ours:?} in {theirs:?}");
            vars.remove(HOME_VAR);
            for key in ["XDG_DATA_HOME", "OPENCODE_CONFIG_DIR"] {
                assert!(!vars.get(key).is_some_and(|v| Path::new(v).is_relative()), "{key} would follow the command's folder");
            }
            let read = Home::from_vars(|key| vars.get(key).cloned(), Some(Path::new("/h"))).unwrap();
            assert_eq!(read.as_ref(), Some(&ours), "in {theirs:?}");
            checked += 1;
        }
    }
    assert_eq!(checked, 90, "every folder set in every environment");
}

#[test]
fn an_opencode_already_there_is_told_nothing() {
    let told = |vars: Env| {
        let map: HashMap<&str, &str> = vars.iter().copied().collect();
        home(vars).unwrap().env(|key| map.get(key).map(Into::into), Some(Path::new("/h")))
    };
    assert_eq!(told(&[]), [], "a variable set needlessly moves other programs' folders in the commands it runs");
    assert_eq!(told(&[("XDG_DATA_HOME", "/x"), ("OPENCODE_DB", "my.db")]), []);
    assert_eq!(told(&[("XDG_CONFIG_HOME", "/x")]), []);
    assert_eq!(told(&[("OPENCODE_CONFIG_DIR", "/x/my-config")]), []);
    let var = |key: &str, value: &str| (key.to_owned(), value.to_owned());
    assert_eq!(
        told(&[("CCM_OPENCODE_HOME", "/t")]),
        [
            var("XDG_DATA_HOME", "/t/data"),
            var("XDG_STATE_HOME", "/t/state"),
            var("OPENCODE_CONFIG_DIR", "/t/config/opencode"),
            var("XDG_CACHE_HOME", "/t/cache")
        ]
    );
}

#[test]
fn a_session_is_named_by_its_database_and_id() {
    for db in ["/d/opencode.db", "/d/no-extension"] {
        for id in ["ses_d43e4c2d8ffe7y0FRdesX63X7G", "ses_aut_1_2"] {
            let session = session(Path::new(db), id);
            assert_eq!(Locator::parse(&session.path()), Some(session.clone()));
            assert_eq!(Provider::try_from_path(&session.path()), Some(Provider::OpenCode));
            assert_eq!(paths::session_id(&session.path()).as_deref(), Some(id), "in the letters it is stored in");
        }
    }
    assert!(Locator::parse(Path::new("/d/opencode.db/sesmine")).is_some(), "OpenCode takes any id opening with ses");
    let others = ["/d/opencode.db", "/home/sessions", "ses_1", "/d/opencode.db/ses_1.jsonl", "/d/opencode.db/ses_é", "/d/opencode.db/msg_1", ""];
    let children = [
        "/p/11111111-2222-4333-8444-555555555555.jsonl/session-auditor",
        "/p/11111111-2222-4333-8444-555555555555.jsonl/ses_auditor",
        "/a/conversations/11111111-2222-4333-8444-555555555555.db/session-auditor",
    ];
    for other in others.into_iter().chain(children) {
        assert_eq!(Locator::parse(Path::new(other)), None, "{other}");
    }
    assert!(Locator::parse(Path::new("/conversations/opencode.db/ses_1")).is_some(), "not every database there is Antigravity's");
}

#[test]
fn a_session_exists_while_its_row_does_and_its_stamp_moves_with_it() {
    let store = Store::of(&["multi"]);
    let (db, writer) = (&store.home.db, &store.writer);
    assert!(sidecar(db, "-wal").metadata().unwrap().len() > 0, "the rows are still in the WAL");
    let one = store.session(PROMPTED[0]);
    assert_eq!((one.exists(), one.stamp()), (true, Some(59)));
    assert!(store.session(ARCHIVED).exists(), "an archived one is still there to open");
    writer.execute("update event_sequence set seq = seq + 1 where aggregate_id = ?1", [&one.id]).unwrap();
    assert_eq!(one.stamp(), Some(60), "a commit not yet checkpointed counts");
    assert_eq!(store.session(PROMPTED[1]).stamp(), Some(16), "another session's does not");
    let none = store.home.data.join("none.db");
    for gone in [store.session("ses_none"), store.session(&one.id.to_ascii_lowercase()), session(&none, &one.id)] {
        assert_eq!((gone.exists(), gone.stamp()), (false, None), "{gone:?}");
        assert!(!store::exists(&gone.path()));
    }
    assert!(!none.exists(), "looking makes no database");
    assert!(store::exists(&one.path()) && store::exists(db) && !store::exists(&store.home.data));
}

#[test]
fn a_database_whose_wal_cannot_be_read_is_never_read_without_it() {
    use std::os::unix::fs::PermissionsExt;
    let store = Store::of(&["multi"]);
    let one = store.session(PROMPTED[0]);
    store.writer.execute_batch("pragma wal_checkpoint(truncate)").unwrap();
    assert_eq!(one.stamp(), Some(59), "an empty WAL holds nothing to miss");
    store.writer.execute("update event_sequence set seq = 60 where aggregate_id = ?1", [&one.id]).unwrap();
    std::fs::set_permissions(sidecar(&store.home.db, "-wal"), std::fs::Permissions::from_mode(0o0)).unwrap();
    assert_eq!(one.stamp(), None, "59 would be a stale answer");
    assert!(format!("{:#}", read(&one).err().unwrap()).starts_with(&format!("could not read {}", store.home.db.display())));
}

/// Killed, OpenCode leaves everything it wrote since its last checkpoint in the WAL, and no `-shm` a reader can count on.
#[test]
fn a_killed_services_rows_are_read_from_the_wal_it_left() {
    let store = Store::of(&["multi"]);
    let left = tempfile::TempDir::new().unwrap();
    let db = left.path().join("opencode.db");
    std::fs::copy(&store.home.db, &db).unwrap();
    std::fs::copy(sidecar(&store.home.db, "-wal"), sidecar(&db, "-wal")).unwrap();
    let bare = crate::store::sqlite::open_ro(&db, true).unwrap();
    assert!(bare.prepare("select 1 from session_v2").is_err(), "the database file alone holds no table yet");
    drop(bare);
    assert_eq!(sessions(&db).len(), 2);
    assert_eq!(read(&session(&db, PROMPTED[0])).unwrap().rendered.turns.len(), 8);
    let home = Home { db, ..store.home.clone() };
    assert_eq!(super::discover::discover(&home).unwrap().sessions.len(), 2);
}

#[test]
fn a_database_of_another_age_says_so() {
    let refused = |change: &str| {
        let store = Store::of(&["multi"]);
        store.writer.execute_batch(change).unwrap();
        let one = store.session(PROMPTED[0]);
        let read = read(&one).err().unwrap().to_string();
        assert_eq!(super::discover::discover(&store.home).err().unwrap().to_string(), read, "the list says the same");
        read.replace(&store.home.db.display().to_string(), "<db>")
    };
    let newer = "alter table session_v2 drop column time_busy";
    assert_eq!(refused(newer), "<db> is from an OpenCode this ccm can't read (no such column: s.time_busy)");
    let older = format!("{newer}; delete from migration where id >= '20261029'");
    assert_eq!(refused(&older), "<db> is from an older OpenCode: open OpenCode once to update it");
    let first = "drop table session_v2; drop table migration";
    assert_eq!(refused(first), "<db> is from an older OpenCode: open OpenCode once to update it");
}

/// Closing any descriptor of a file drops every POSIX lock the process holds on it, SQLite's own included, and OpenCode
/// could then overwrite the WAL under a reader.
#[test]
fn no_read_drops_the_locks_of_another_reader_in_this_process() {
    let store = Store::of(&["subagents"]);
    let shm = sidecar(&store.home.db, "-shm");
    let mut reader = db::open(&store.home.db).unwrap();
    let held = reader.transaction().unwrap();
    held.query_row("select count(*) from session_v2", [], |_| Ok(())).unwrap();
    let marks = locked_for_others(&shm);
    assert!(marks > 0, "a reader marks how much of the WAL it reads");
    let one = store.titled("Parent");
    let roots = paths::Roots { opencode: Some(store.home.clone()), ..Default::default() };
    store::discover(&roots, &store::DiscoverCache::in_memory()).unwrap();
    store::dir_signature(&roots);
    store::scan_activity(&roots, u64::MAX);
    assert!(store::exists(&one.path()) && one.stamp().is_some());
    crate::session::reader::address::open(&roots, &one.id).unwrap();
    opened(&one, store::Generating::Draw);
    listing(&store.home.db).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    drop(store::watcher::watch_opencode_session(&one.path(), tx).unwrap());
    assert!(rx.recv().is_err(), "the watcher's thread ended");
    assert_eq!(locked_for_others(&shm), marks);
}

/// How many of `shm`'s lock bytes (sqlite.org/walformat.html) another process finds taken. A process never sees its own
/// locks, so a child asks.
fn locked_for_others(shm: &Path) -> i32 {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(shm.as_os_str().as_bytes()).unwrap();
    // SAFETY: between fork and _exit the child calls only async-signal-safe functions, on memory made before.
    unsafe {
        let child = libc::fork();
        if child == 0 {
            let fd = libc::open(path.as_ptr(), libc::O_RDWR);
            let mut taken = 0;
            for byte in 120..=128 {
                let mut lock: libc::flock = std::mem::zeroed();
                lock.l_type = libc::F_WRLCK as libc::c_short;
                lock.l_whence = libc::SEEK_SET as libc::c_short;
                (lock.l_start, lock.l_len) = (byte, 1);
                if fd >= 0 && libc::fcntl(fd, libc::F_GETLK, &mut lock) == 0 && lock.l_type != libc::F_UNLCK as libc::c_short {
                    taken += 1;
                }
            }
            libc::_exit(taken);
        }
        let mut status = 0;
        assert_eq!(libc::waitpid(child, &mut status, 0), child);
        assert!(libc::WIFEXITED(status));
        libc::WEXITSTATUS(status)
    }
}

#[test]
fn a_user_names_sessions_with_no_parent_that_were_used_and_not_archived() {
    let ids = |fixture: &str, change: &str| {
        let store = Store::of(&[fixture]);
        store.writer.execute_batch(change).unwrap();
        let mut ids: Vec<String> = sessions(&store.home.db).into_iter().map(|s| s.id).collect();
        ids.sort();
        ids
    };
    let mut prompted = PROMPTED.to_vec();
    prompted.sort();
    assert_eq!(ids("multi", ""), prompted);
    let first = |kind: &str| format!("insert into session_message values ('msg_1', '{EMPTY}', '{kind}', 1, 0, 0, '{{}}');");
    assert_eq!(ids("multi", &first("agent-switched")), prompted, "choosing an agent uses nothing");
    let mut used = [&prompted[..], &[EMPTY]].concat();
    used.sort();
    for kind in ["user", "skill", "shell"] {
        assert_eq!(ids("multi", &first(kind)), used, "{kind}");
    }
    assert_eq!(ids("subagents", ""), ["ses_d43dce4bbffedzAu3d91CrMvpX"]);
    assert_eq!(ids("multi", &format!("{} pragma foreign_keys = off; update session_v2 set id = 'ses/x' where id = '{EMPTY}';
        update session_message set session_id = 'ses/x' where session_id = '{EMPTY}';", first("user"))), prompted);
    assert_eq!(sessions(Path::new("/nowhere/opencode.db")), []);
}

#[test]
fn opencodes_command_line_is_told_from_its_desktop_apps_window_by_name() {
    for name in ["opencode", "opencode.exe", "opencode2", "opencode2-node", "opencode-cli", ".opencode-wrapped"] {
        assert!(is_cli(name), "{name}");
    }
    let window = ["OpenCode", "OpenCode Dev", "opencode-desktop", ".opencode-desktop-wrapped", "opencode-dev", "opencode-rune"];
    for name in window.into_iter().chain(["opencode-pty", "opencode-browser-engine", ".exe", "-wrapped", ""]) {
        assert!(!is_cli(name), "{name}");
    }
}
