//! Finding and starting OpenCode's service: which one is taken for it, who may start it, with what, and why not.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use ccm_core::driver::DriverSpec;
use ccm_core::http::Abort;
use ccm_core::opencode::service::Service;
use ccm_core::service_driver::{NoService, Reach, Reached};
use ccm_core::timing::{SERVICE_STARTING, poll_interval, poll_until};

use super::place::{Place, info};
use crate::NEVER;
use crate::http::{Asked, Server};

const FUTURE: i64 = 9_000_000_000_000;

fn reach(place: &Place, start: bool) -> Result<(String, String), NoService> {
    reached(&Service::of(&place.spec()).unwrap(), start)
}

fn reached(service: &Service, start: bool) -> Result<(String, String), NoService> {
    service.reach(start, &Abort::default()).map(|Reached { instance, version, .. }| (instance, version))
}

/// Why a start was refused; `opencode` was not run for it.
fn refused(place: &Place) -> String {
    let came = reach(place, true);
    assert_eq!(place.runs(), Vec::<Vec<String>>::new());
    match came {
        Err(NoService::Refused(why)) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_service_is_the_one_its_state_file_names_and_none_is_started_unasked() {
    let place = Place::new();
    assert_eq!(reach(&place, false), Err(NoService::NotRunning), "there is no file");
    let own = std::process::id();
    let says = |pid: u32, version: &str| {
        let answer = info(pid, version);
        let (url, asked) = Server::answering(move |_| answer.clone());
        (url, asked)
    };
    for version in ["2.6.0", "2.6.7", "3.0.1"] {
        let (url, asked) = says(own, version);
        place.register(&url, own, version);
        assert_eq!(reach(&place, false), Ok(("one".into(), version.into())));
        let first = asked.recv_timeout(NEVER).unwrap();
        assert_eq!(first.line(), "GET /api/info");
        assert!(first.head.contains("Authorization: Basic b3BlbmNvZGU6czNjcmV0"), "{}", first.head);
    }
    let (url, _asked) = says(own, "2.5.9");
    place.register(&url, own, "2.5.9");
    let older = NoService::Refused("OpenCode 2.6 or later is needed; its service runs 2.5.9.".into());
    assert_eq!(reach(&place, false), Err(older));
    for (pid, version) in [(own + 1, "2.6.7"), (own, "2.6.8")] {
        let (url, _asked) = says(pid, version);
        place.register(&url, own, "2.6.7");
        assert_eq!(reach(&place, false), Err(NoService::NotRunning), "another program answers at its address");
    }
    place.register("http://example.org:1", own, "2.6.7");
    let elsewhere = reach(&place, false).unwrap_err().to_string();
    assert!(elsewhere.starts_with("ccm can't reach OpenCode's background service: http://example.org:1"), "{elsewhere}");
    assert_eq!(place.runs().len(), 0);
}

/// It says so with a 503, and its state file goes last of all.
#[test]
fn a_service_on_its_way_up_or_down_is_waited_for() {
    let place = Place::new();
    let own = std::process::id();
    let busy = |looks: usize, then: Box<dyn Fn() -> (u16, String) + Send>| {
        let asked = AtomicUsize::new(0);
        let answer = move |_: &Asked| if asked.fetch_add(1, Ordering::SeqCst) < looks { (503, info(own, "2.6.7").1) } else { then() };
        let (url, asked) = Server::answering(answer);
        place.register(&url, own, "2.6.7");
        asked
    };
    for start in [false, true] {
        let asked = busy(3, Box::new(move || info(own, "2.6.7")));
        assert_eq!(reach(&place, start), Ok(("one".into(), "2.6.7".into())), "on its way up");
        assert_eq!(asked.try_iter().count(), 4);
    }
    assert_eq!(place.runs().len(), 0);
    let stopping = |place: &Place| {
        let file = place.state_file();
        busy(
            3,
            Box::new(move || {
                std::fs::remove_file(&file).unwrap();
                (503, info(own, "2.6.7").1)
            }),
        )
    };
    let asked = stopping(&place);
    assert_eq!(reach(&place, false), Err(NoService::NotRunning), "stopped");
    assert_eq!((asked.try_iter().count(), place.runs().len()), (4, 0));
    let (url, _asked) = Server::answering(move |_| info(own, "2.6.7"));
    place.starts(&url);
    let _asked = stopping(&place);
    assert_eq!(reach(&place, true), Ok(("started".into(), "2.6.7".into())), "one stopped as the user sends something");
    assert_eq!(place.runs().len(), 1);
}

/// The password goes to whatever listens at the address of a file left behind.
#[test]
fn a_file_left_behind_is_not_followed() {
    let place = Place::new();
    let (url, asked) = Server::answering(|_| info(std::process::id(), "2.6.7"));
    let mut gone = Command::new("/usr/bin/true").spawn().unwrap();
    gone.wait().unwrap();
    place.register(&url, gone.id(), "2.6.7");
    assert_eq!(reach(&place, false), Err(NoService::NotRunning), "its process is gone");
    place.register(&url, std::process::id(), "2.6.7");
    let file = std::fs::File::open(place.state_file()).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(1_000_000)).unwrap();
    assert_eq!(reach(&place, false), Err(NoService::NotRunning), "its pid is another process's now");
    assert!(asked.try_recv().is_err());
}

#[test]
fn a_start_gives_the_service_what_the_users_terminal_would() {
    let place = Place::new();
    let (url, _asked) = Server::answering(|_| info(std::process::id(), "2.6.7"));
    place.starts(&url);
    let leaked =
        ["CCM_SESSION_ID", "CCM_PARENT_SESSION_ID", "CLAUDECODE", "OPENCODE_SESSION_ID", "OPENCODE_CONFIG_CONTENT", "AGENT", "AI_AGENT"];
    let mut spec = place.spec();
    spec.env.extend(leaked.into_iter().chain(["OPENCODE_CONFIG"]).map(|key| (key.to_owned(), "leaked".to_owned())));
    let own = "export ANTHROPIC_API_KEY=a GEMINI_API_KEY=g PATH=/terminal:$PATH; unset XDG_DATA_HOME XDG_STATE_HOME XDG_CONFIG_HOME";
    let theirs = "export GIVEN=\"$OPENCODE_CONFIG\" OPENCODE_CONFIG=/my/own.json";
    place.profile(&format!("[ $1 = -ilc ] && {theirs}; {own}"));
    assert_eq!(reached(&Service::of(&spec).unwrap(), true), Ok(("started".into(), "2.6.7".into())));
    let runs = place.runs();
    let [run] = &runs[..] else { panic!("{runs:#?}") };
    let folder = std::env::temp_dir().canonicalize().unwrap();
    let (at, args) = run[0].split_once(' ').unwrap();
    assert_eq!((Path::new(at).canonicalize().unwrap(), args), (folder, "service start"));
    let has = |line: &str| run.iter().any(|l| l == line);
    assert!(has("ANTHROPIC_API_KEY=a") && has("GEMINI_API_KEY=g"), "every vendor's key");
    assert!(has("GIVEN=") && has("OPENCODE_CONFIG=/my/own.json"), "the settings their files name, not those of the session ccm runs in");
    assert!(run.iter().any(|l| l.starts_with("PATH=/terminal:")));
    let folders = [("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state"), ("OPENCODE_CONFIG_DIR", "config/opencode")];
    for (key, folder) in folders {
        assert!(has(&format!("{key}={}", place.root.join(folder).display())), "the folders ccm reads: {key}");
    }
    for key in leaked.into_iter().chain(["CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS"]) {
        assert!(!run.iter().any(|l| l.starts_with(&format!("{key}="))), "{key}");
    }
    assert_eq!(reach(&place, true).map(|(id, _)| id), Ok("started".into()));
    assert_eq!(place.runs().len(), 1, "one that runs is not started again");
}

#[test]
fn a_service_switched_off_stays_off() {
    let place = Place::new();
    std::fs::write(place.db.home.config.join("service.json"), r#"{"disabled": true, "port": 5}"#).unwrap();
    let why = "OpenCode's background service is switched off, and ccm chats only through it. \
               Switch it on with: opencode service set disabled false";
    assert_eq!(refused(&place), why);
    let of_app = |path: &str| {
        let service = Service::of(&DriverSpec { program: path.into(), ..place.spec() }).unwrap();
        reached(&service, true).unwrap_err().to_string()
    };
    let app = "/Applications/OpenCode.app/Contents/Resources/opencode-cli";
    assert_eq!(of_app(app), why.replace(": opencode", &format!(": {app}")), "the desktop app's own is on nobody's PATH");
    let spaced = of_app("/Users/a b/Applications/OpenCode.app/Contents/Resources/opencode-cli");
    assert!(
        spaced.ends_with(": '/Users/a b/Applications/OpenCode.app/Contents/Resources/opencode-cli' service set disabled false"),
        "{spaced}"
    );
    let (url, _asked) = Server::answering(|_| info(std::process::id(), "2.6.7"));
    place.register(&url, std::process::id(), "2.6.7");
    assert!(reach(&place, true).is_ok(), "one that runs all the same is used");
}

#[test]
fn a_terminal_that_uses_other_folders_is_named_its_variable() {
    let sentence = |name: &str| {
        format!(
            "Your terminal sets {name} in a file only interactive shells read, so ccm looks in another folder. \
             Move it to ~/.zprofile, then run: ccm daemon reload"
        )
    };
    let place = Place::new();
    for name in ["XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CONFIG_HOME", "OPENCODE_DB", "OPENCODE_CONFIG_DIR"] {
        place.profile(&format!("export {name}=/elsewhere"));
        assert_eq!(refused(&place), sentence(name));
    }
    let (url, _asked) = Server::answering(|_| info(std::process::id(), "2.6.7"));
    place.starts(&url);
    place.profile(&format!("export OPENCODE_DB=opencode.db XDG_DATA_HOME={}", place.root.join("data").display()));
    assert!(reach(&place, true).is_ok(), "the same folders in other words");
}

#[test]
fn a_start_waits_for_another_program_to_finish_its_turn() {
    let place = Place::new();
    place.unfinished("ses_d43dd33bcffeL1SgWUQFwQRoOU", FUTURE);
    let name = |program: &str, pid: u32| {
        format!(
            "OpenCode is working in another program ({program}, pid {pid}), and starting its service now would run that turn twice. \
             Send again when it has finished."
        )
    };
    let run = place.program("run", false);
    assert_eq!(refused(&place), name("opencode run", run.pid()));
    drop(run);
    let editor = place.program("acp", true);
    assert_eq!(refused(&place), name("opencode acp", editor.pid()), "the program that runs the private server");
    let (url, _asked) = Server::answering(|_| info(std::process::id(), "2.6.7"));
    place.starts(&url);
    place.db.writer.execute("update session_v2 set time_busy = 1", []).unwrap();
    assert!(reach(&place, true).is_ok(), "the editor was opened after that turn began, whose own program is gone");
}

#[test]
fn a_start_that_fails_says_what_opencode_said_last() {
    let place = Place::new();
    place.opencode("echo starting; echo 'Managed service port 5 is in use' >&2; echo >&2; exit 1");
    let refusal = |why: &str| Err(NoService::Refused(why.to_owned()));
    assert_eq!(reach(&place, true), refusal("Managed service port 5 is in use"));
    place.opencode("echo 'no room left'; echo; exit 1");
    assert_eq!(reach(&place, true), refusal("no room left"));
    place.opencode("exit 1");
    assert_eq!(reach(&place, true), refusal("OpenCode's background service did not start"));
    std::fs::remove_file(place.root.join("bin/opencode")).unwrap();
    let missing = reach(&place, true).unwrap_err().to_string();
    assert!(missing.starts_with(&format!("could not run {}", place.root.join("bin/opencode").display())), "{missing}");
}

#[test]
fn a_service_that_was_started_is_asked_until_it_answers() {
    let (place, server) = (Place::new(), Server::new());
    place.starts(server.url());
    let script = std::fs::read_to_string(place.root.join("bin/opencode")).unwrap();
    std::fs::write(place.root.join("bin/opencode"), format!("{script}\necho a warning >&2; echo {}", server.url())).unwrap();
    let service = std::thread::spawn(move || {
        for _ in 0..5 {
            drop(server.next());
        }
        server.next().answer(200, &info(std::process::id(), "2.6.7").1);
    });
    assert_eq!(reach(&place, true), Ok(("started".into(), "2.6.7".into())), "too busy at first");
    assert_eq!(place.runs().len(), 1);
    service.join().unwrap();
}

#[test]
fn twenty_chats_whose_service_crashed_start_it_once() {
    let place = Place::new();
    let (url, _asked) = Server::answering(|_| info(std::process::id(), "2.6.7"));
    place.starts(&url);
    let started = std::fs::read_to_string(place.root.join("bin/opencode")).unwrap();
    std::fs::write(place.root.join("bin/opencode"), started.replace("mkdir", "/bin/sleep 0.3; mkdir")).unwrap();
    std::thread::scope(|scope| {
        let start = |service: Service| scope.spawn(move || reached(&service, true));
        let chats: Vec<_> = (0..20).map(|_| start(Service::of(&place.spec()).unwrap())).collect();
        for chat in chats {
            assert_eq!(chat.join().unwrap(), Ok(("started".into(), "2.6.7".into())));
        }
    });
    assert_eq!(place.runs().len(), 1);
}

/// A chat finds no service just before another's start is over, and may start one itself by the time it knows.
#[test]
fn a_chat_that_looked_too_early_starts_no_second_service() {
    let (place, server) = (Place::new(), Server::new());
    place.register(server.url(), std::process::id(), "2.6.7");
    let go = place.root.join("go");
    place.opencode(&format!("while [ ! -f '{}' ]; do sleep 0.02; done", go.display()));
    let service = Service::of(&place.spec()).unwrap();
    let chat = || {
        let service = service.clone();
        std::thread::spawn(move || reached(&service, true))
    };
    let first = chat();
    while place.runs().is_empty() {
        server.next().answer(404, "");
    }
    let second = chat();
    // Each has one look out at a time. The second's first is not yet part of a start.
    for _ in 0..2 {
        for asked in [server.next(), server.next()] {
            asked.answer(404, "");
        }
    }
    let early = [server.next(), server.next()];
    std::fs::write(&go, "").unwrap();
    poll_interval(SERVICE_STARTING * 3);
    for asked in early {
        asked.answer(404, "");
    }
    let up = poll_until(NEVER, || {
        while let Some(asked) = server.came() {
            asked.answer(200, &info(std::process::id(), "2.6.7").1);
        }
        first.is_finished() && second.is_finished()
    });
    assert!(up);
    for chat in [first, second] {
        assert_eq!(chat.join().unwrap(), Ok(("one".into(), "2.6.7".into())));
    }
    assert_eq!(place.runs().len(), 1);
}

#[test]
fn a_chat_that_closes_waits_for_no_start() {
    let place = Place::new();
    place.opencode("echo > \"$HOME/up\"; exec /bin/sleep 3");
    let (service, abort) = (Service::of(&place.spec()).unwrap(), Abort::default());
    let (tx, came) = mpsc::channel();
    let waiting = abort.clone();
    std::thread::spawn(move || tx.send(service.reach(true, &waiting).err()).ok());
    assert!(poll_until(NEVER, || place.root.join("home/up").exists()));
    let since = Instant::now();
    abort.abort();
    assert_eq!(came.recv_timeout(NEVER), Ok(Some(NoService::NotRunning)));
    assert!(since.elapsed() < Duration::from_secs(1), "{:?}", since.elapsed());
}

/// The service would keep the sandbox for the user's own sessions.
#[cfg(target_os = "macos")]
#[test]
fn a_sandboxed_ccm_starts_nothing() {
    const INSIDE: &str = "CCM_TEST_SANDBOXED_START";
    if std::env::var_os(INSIDE).is_none() {
        let test = std::thread::current().name().unwrap().to_owned();
        let mut inside = Command::new("/usr/bin/sandbox-exec");
        inside.args(["-p", "(version 1)(allow default)"]).arg(std::env::current_exe().unwrap()).args(["--exact", &test]);
        let ran = inside.env(INSIDE, "1").stdin(Stdio::null()).output().unwrap();
        assert!(ran.status.success() && String::from_utf8_lossy(&ran.stdout).contains("1 passed"), "{ran:?}");
        return;
    }
    let why = "ccm's daemon runs inside a sandbox, and the service would keep that sandbox for your own sessions. \
               Restart it outside: ccm daemon reload";
    assert_eq!(refused(&Place::new()), why);
}

#[test]
fn the_service_itself_holds_no_turn_of_another_program() {
    let place = Place::new();
    let editor = place.program("acp", false);
    let service = Service::of(&place.spec()).unwrap();
    assert_eq!(holders(&service), [(editor.pid(), "opencode acp".to_owned())]);
    place.register("http://127.0.0.1:1", editor.pid(), "2.6.7");
    assert_eq!(holders(&service), [], "it is the service");
    assert!(service.left_behind());
}

fn holders(service: &Service) -> Vec<(u32, String)> {
    service.holders().into_iter().map(|h| (u32::try_from(h.pid).unwrap(), h.name)).collect()
}

#[test]
fn the_desktop_apps_program_runs_turns_and_its_window_does_not() {
    const WINDOW: &str = "/Applications/OpenCode.app/Contents/MacOS/OpenCode";
    const PROGRAM: &str = "/Applications/OpenCode.app/Contents/Resources/opencode-cli";
    let place = Place::new();
    let service = Service::of(&place.spec()).unwrap();
    for window in [WINDOW, "/Applications/OpenCode (Rune) Beta.app/Contents/MacOS/opencode-desktop"] {
        let _window = place.program_at(window, "x", None);
        assert_eq!(holders(&service), [], "{window}");
    }
    for (path, name) in [(PROGRAM, "opencode-cli run"), ("/n/@opencode/cli/bin/opencode.exe", "opencode.exe run")] {
        let run = place.program_at(path, "run", None);
        assert_eq!(holders(&service), [(run.pid(), name.to_owned())]);
    }
    let window = place.program_at(WINDOW, "x", Some("opencode-cli"));
    assert_eq!(holders(&service), [(window.pid(), "OpenCode x".to_owned())], "a private server of its own does");
}

/// Nix starts OpenCode through a wrapper, and what OpenCode then runs of itself is called after the program inside.
#[test]
fn the_private_server_of_an_opencode_from_nix_is_seen() {
    let place = Place::new();
    let run = place.program_at("/nix/store/x/bin/opencode", "run", Some(".opencode-wrapped"));
    assert_eq!(holders(&Service::of(&place.spec()).unwrap()), [(run.pid(), "opencode run".to_owned())]);
}
