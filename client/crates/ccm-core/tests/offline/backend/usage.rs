//! Usage through `RealBackend`, each CLI playing what it said: every provider fetched at once on a thread of its own,
//! a second ask joining the fetch already running, agy's slow run holding up neither other, and a provider whose CLI
//! is not there, or whose service does not run, left out.

use std::cell::RefCell;
use std::path::PathBuf;

use ccm_domain::usage::UsageUpdate;
use ccm_domain::{Command, Event, Provider};

use super::{Rig, claude};
use crate::cli::{codex_kept, codex_replay, codex_trace, fifo, logged, path, script};
use crate::usage::agy_usage;

fn fetched(e: &Event, of: Provider) -> bool {
    matches!(e, Event::Usage { provider, update: UsageUpdate::Fetched { .. } } if *provider == of)
}

fn count(rig: &Rig, of: Provider, kind: fn(&UsageUpdate) -> bool) -> usize {
    rig.seen.iter().filter(|e| matches!(e, Event::Usage { provider, update } if *provider == of && kind(update))).count()
}

#[test]
fn each_provider_is_fetched_once_however_often_it_is_asked_and_agy_holds_up_neither_other() {
    let (codex, hold, claude_log) = (RefCell::new(PathBuf::new()), RefCell::new(PathBuf::new()), RefCell::new(PathBuf::new()));
    let mut rig = Rig::with(|dirs, config| {
        *claude_log.borrow_mut() = dirs.bin.join("claude.log");
        config.claude_binary = Some(claude(dirs, "get-usage", &["--log".into(), path(&dirs.bin.join("claude.log"))]));
        let release = fifo(&dirs.bin, "agy-hold");
        let runs = dirs.bin.join("agy.runs");
        let agy = format!(
            "if [ \"$1\" = usage ]; then echo \"$1\" >> '{}'\nread _ < '{}'\n{}\nelse exit 1\nfi",
            path(&runs),
            path(&release),
            agy_usage()
        );
        script(&dirs.bin.join("agy"), &agy);
        *hold.borrow_mut() = release;
        *codex.borrow_mut() = codex_replay(&dirs.bin.join("codex"), &codex_trace("rate-limits-0.177.4"), &[Vec::new()]);
    });
    rig.send(Command::RefreshUsage { provider: None });
    rig.send(Command::RefreshUsage { provider: None });
    rig.send(Command::RefreshUsage { provider: Some(Provider::Agy) });
    let mark = rig.mark();
    rig.until("Claude's limits", |e| fetched(e, Provider::Claude));
    rig.rewind(mark);
    rig.until("Codex's limits", |e| fetched(e, Provider::Codex));
    assert_eq!(count(&rig, Provider::Agy, |u| matches!(u, UsageUpdate::Fetched { .. })), 0, "agy is still running");

    std::fs::write(hold.borrow().as_path(), "go\n").unwrap_or_else(|e| panic!("release agy: {e}"));
    let Event::Usage { update: UsageUpdate::Fetched { usage: Ok(agy), .. }, .. } = rig.until("agy's limits", |e| fetched(e, Provider::Agy))
    else {
        panic!("agy answered no limits")
    };
    assert_eq!(agy.buckets.len(), 1);
    for provider in [Provider::Claude, Provider::Agy, Provider::Codex] {
        assert_eq!(count(&rig, provider, |u| matches!(u, UsageUpdate::Refreshing)), 1, "{provider:?} said refreshing once");
        assert_eq!(count(&rig, provider, |u| matches!(u, UsageUpdate::Fetched { .. })), 1, "{provider:?} answered once");
    }
    codex_kept(&codex.borrow(), 1);
    let runs = std::fs::read_to_string(rig.dirs().bin.join("agy.runs")).unwrap_or_default();
    assert_eq!(runs, "usage\n", "one `agy usage` run");
    let asked = logged(&claude_log.borrow()).iter().filter(|l| l["request"]["subtype"] == "get_usage").count();
    assert_eq!(asked, 1, "one hostless Claude asked");

    rig.send(Command::RefreshUsage { provider: Some(Provider::Claude) });
    rig.until("Claude fetched again once the first fetch ended", |e| fetched(e, Provider::Claude));
}

#[test]
fn a_provider_whose_cli_is_not_there_is_missing() {
    let mut rig = Rig::with(|dirs, config| {
        config.claude_binary = Some(claude(dirs, "get-usage-signed-out", &[]));
        config.agy_home = Err("this copy may not run agy".into());
        std::fs::remove_file(dirs.bin.join("codex")).unwrap_or_else(|e| panic!("{e}"));
    });
    rig.send(Command::RefreshUsage { provider: None });
    let mark = rig.mark();
    for provider in [Provider::Agy, Provider::Codex, Provider::OpenCode] {
        rig.rewind(mark);
        rig.until("a missing CLI", |e| matches!(e, Event::Usage { provider: p, update: UsageUpdate::Missing } if *p == provider));
    }
    rig.rewind(mark);
    let answer = rig.until("Claude's answer", |e| fetched(e, Provider::Claude));
    let Event::Usage { update: UsageUpdate::Fetched { usage, no_limits, .. }, .. } = answer else { panic!() };
    assert!(no_limits, "signed out: the limits known before go");
    assert_eq!(usage, Err("Not signed in — run claude, then /login".to_owned()), "a signed-out Claude is an error, not missing");
}
