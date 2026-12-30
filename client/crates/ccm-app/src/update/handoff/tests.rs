use super::*;
use crate::update::tests::bundle;
use std::process::{Command, Stdio};

fn no_open(_: &Path, _: &[String]) -> io::Result<()> {
    panic!("only a spawn failure may trigger Launch Services")
}

fn no_register(_: &Path) -> i32 {
    panic!("a failed or skipped launch must not register the bundle")
}

fn timing(config: &Path) -> io::Result<Value> {
    let bytes = fs::read(config.join("update-timing.json"))?;
    let value: Value = serde_json::from_slice(&bytes)?;
    let log = fs::read_to_string(config.join("update.log"))?;
    assert_eq!(log.lines().last(), Some(value.to_string().as_str()));
    if let Some(pid) = value["pid"].as_i64() {
        assert_eq!(unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), 0) }, pid as i32);
    }
    Ok(value)
}

fn previous() -> io::Result<i32> {
    let mut child = Command::new("/usr/bin/true").spawn()?;
    child.wait()?;
    Ok(child.id() as i32)
}

#[test]
fn waits_for_exit_and_handles_a_reaped_pid() -> io::Result<()> {
    let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).spawn()?;
    let pid = child.id() as i32;
    assert!(matches!(wait_exit(pid,Duration::from_millis(5)),Err(e) if e.kind()==io::ErrorKind::TimedOut));
    drop(child.stdin.take());
    wait_exit(pid, Duration::from_secs(2))?;
    child.wait()?;
    wait_exit(pid, Duration::ZERO)
}

#[test]
fn pipe_timeout_does_not_depend_on_child_exit() -> io::Result<()> {
    let (reader, mut writer) = io::pipe()?;
    writer.write_all(b"M")?;
    let mut marks = Vec::new();
    queue::watch(std::process::id() as i32, reader, Duration::from_millis(20), |mark| marks.push(mark.to_string()))?;
    assert_eq!(marks, ["main_us"], "a covered window has no observed frame time");
    Ok(())
}

#[test]
fn timeout_before_main_is_a_launch_failure() -> io::Result<()> {
    let (reader, _writer) = io::pipe()?;
    let result = queue::watch(std::process::id() as i32, reader, Duration::from_millis(20), |mark| panic!("unexpected {mark}"));
    assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::TimedOut));
    Ok(())
}

#[test]
fn direct_launch_tracks_main_and_frame_before_registration() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dest = tmp.path().join("Update Test.app");
    let config = tmp.path().join("config");
    let pid = previous()?;
    fs::create_dir(&config)?;
    fs::write(config.join(FAILURE), r#"{"reason":"stale failure"}"#)?;
    bundle(
        &dest,
        "23",
        r#"#!/bin/sh
set -eu
[ "$CCM_UPDATE_READY_FD" = 3 ]
[ ! -e "${0%/Contents/MacOS/*}/../config/update-failure.json" ]
[ "$#" = 2 ] && [ "$1" = --relaunch-windows ] && [ "$2" = '[{"kind":"session","state":{"filters":{"text":"one two"}}}]' ] || exit 1
printf M >&3
printf R >&3
"#,
    )?;
    let flags = vec![
        "--wait".into(),
        pid.to_string(),
        "--dest".into(),
        dest.display().to_string(),
        "--config-dir".into(),
        config.display().to_string(),
        "--relaunch".into(),
        "--".into(),
        "--relaunch-windows".into(),
        r#"[{"kind":"session","state":{"filters":{"text":"one two"}}}]"#.into(),
    ];
    let apply = Apply::parse(&flags).ok_or_else(|| io::Error::other("invalid flags"))?;
    apply.run(wait_exit, no_open, |url| {
        assert_eq!(url, dest);
        42
    })?;
    let log = timing(&config)?;
    assert_eq!(log["registration_status"], 42);
    let mut last = 0;
    for key in ["warm_us", "exit_us", "spawn_us", "main_us", "frame_us", "registered_us", "total_us"] {
        let t = log[key].as_u64().ok_or_else(|| io::Error::other(format!("missing {key}")))?;
        assert!(t >= last);
        last = t;
    }
    assert!(!config.join(FAILURE).exists());
    Ok(())
}

#[test]
fn replacement_during_exit_wait_launches_and_records_the_installed_build() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dest = tmp.path().join("Test.app");
    let staged = tmp.path().join("Incoming.app");
    bundle(&dest, "23", "#!/bin/sh\nexit 1\n")?;
    let exe = bundle(&staged, "24", "#!/bin/sh\nprintf MR >&3\n")?;
    fs::rename(&exe, exe.with_file_name("Replacement"))?;
    let plist = staged.join("Contents/Info.plist");
    fs::write(&plist, fs::read_to_string(&plist)?.replace("<string>Manager</string>", "<string>Replacement</string>"))?;

    let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).spawn()?;
    let apply = Apply { dest: &dest, config: tmp.path(), pid: child.id() as i32, relaunch: Some(&[]) };
    let result = apply.run(
        |pid, timeout| {
            crate::update::swap::install(&staged, &dest, &tmp.path().join("Old.app"))?;
            drop(child.stdin.take());
            wait_exit(pid, timeout)
        },
        no_open,
        |_| 0,
    );
    child.wait()?;
    result?;
    let log = timing(tmp.path())?;
    assert_eq!(log["target"]["build"], "24");
    assert!(log["frame_us"].is_number());
    assert!(!tmp.path().join(FAILURE).exists());
    Ok(())
}

#[test]
fn early_exit_before_or_after_main_records_failure_without_a_second_launch() -> io::Result<()> {
    for signal in ["", "printf M >&3", "printf R >&3"] {
        let tmp = tempfile::tempdir()?;
        let dest = tmp.path().join("Test.app");
        bundle(&dest, "24", &format!("#!/bin/sh\n{signal}\nexit 1\n"))?;
        let apply = Apply { dest: &dest, config: tmp.path(), pid: previous()?, relaunch: Some(&[]) };
        assert!(apply.run(wait_exit, no_open, no_register).is_err());
        let log = timing(tmp.path())?;
        let failure: Value = serde_json::from_slice(&fs::read(tmp.path().join(FAILURE))?)?;
        assert_eq!(failure["target"]["build"], "24");
        assert_eq!(log["reason"], failure["reason"]);
        assert!(log["reason"].is_string());
        assert_eq!(log["main_us"].is_number(), signal == "printf M >&3");
        assert!(log["frame_us"].is_null());
    }
    Ok(())
}

#[test]
fn only_a_spawn_error_falls_back_with_the_original_arguments() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dest = tmp.path().join("Test.app");
    bundle(&dest, "24", "invalid executable")?;
    let args = ["--relaunch-windows".into(), r#"[{"kind":"session","state":{"filters":{"text":"one two"}}}]"#.into()];
    let mut apply = Apply { dest: &dest, config: tmp.path(), pid: previous()?, relaunch: None };
    apply.run(wait_exit, no_open, no_register)?;
    assert!(timing(tmp.path())?["spawn_us"].is_null());
    apply.relaunch = Some(&args);
    apply.run(
        wait_exit,
        |url, passed| {
            assert_eq!(url, dest);
            assert_eq!(passed, args);
            Ok(())
        },
        no_register,
    )?;
    let log = timing(tmp.path())?;
    assert!(log["open_us"].is_number() && log["spawn_error"].is_string());
    assert!(apply.run(wait_exit, |_, _| Err(io::Error::other("fallback failed")), no_register).is_err());
    assert!(tmp.path().join(FAILURE).is_file());
    Ok(())
}
