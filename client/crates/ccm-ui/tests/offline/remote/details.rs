//! What Details says of a remote session's machine: connected, reconnecting, or when it last synced and why it failed.

use ccm_domain::{MachineErrorKind, MachineStatus};
use ccm_ui::state::catalog::{GRACE_MS, QUIET_MS};

use super::{fleet, named};
use crate::support::{TestApp, click, elements};

/// `label`'s first session with its Details open.
fn details(label: &str) -> TestApp {
    let mut app = fleet().start();
    named(&mut app);
    let id = app.fleet.clone().map(|f| f.session(label, 0)).unwrap_or_else(|| panic!("no fleet"));
    app.rt.update(|s, _| s.session_mut().select(&id));
    app.settle();
    click(&mut app.rt, "header-details");
    app.settle();
    app
}

fn report(app: &mut TestApp, label: &str, status: MachineStatus) {
    app.fleet.clone().unwrap_or_else(|| panic!("no fleet")).report(label, status);
    app.settle();
}

fn says(app: &TestApp) -> (Option<String>, Option<String>) {
    let tree = elements(&app.rt);
    let text = |key| tree.text(key).map(str::to_owned);
    (text("details-machine"), text("details-machine-why"))
}

fn said(machine: &str, why: Option<&str>) -> (Option<String>, Option<String>) {
    (Some(machine.to_owned()), why.map(str::to_owned))
}

#[test]
fn a_dropped_link_reads_reconnecting_until_its_grace_is_over() {
    let mut app = details("omarchy");
    assert_eq!(says(&app), said("omarchy · connected (24 ms)", None));
    report(&mut app, "omarchy", MachineStatus::Offline { last_seen_ms: None, reason: "Broken pipe".into() });
    assert_eq!(says(&app), said("omarchy · connected", None), "a blip never shows");
    app.advance_clock(QUIET_MS + 1);
    app.settle();
    assert_eq!(says(&app), said("omarchy · reconnecting…", Some("Broken pipe")));
    app.advance_clock(GRACE_MS);
    app.settle();
    assert_eq!(says(&app), said("omarchy · never synced", Some("Broken pipe")));
    app.fleet.clone().unwrap_or_else(|| panic!("no fleet")).set_online("omarchy", true);
    app.settle();
    assert_eq!(says(&app), said("omarchy · connected (24 ms)", None), "a connection clears the reason");
}

#[test]
fn a_refused_machine_says_why_and_keeps_saying_it_while_it_retries() {
    let mut app = details("build-box");
    let message = "Warning: Permanently added 'build-box' to the list of known hosts.\nz@build-box: Permission denied (publickey).\n";
    report(&mut app, "build-box", MachineStatus::Error { kind: MachineErrorKind::Auth, message: message.into() });
    let refused = said("build-box · never synced", Some("z@build-box: Permission denied (publickey)."));
    assert_eq!(says(&app), refused, "ssh's last line is the refusal");
    app.advance_clock(GRACE_MS + 1);
    report(&mut app, "build-box", MachineStatus::Reconnecting { since_ms: 0, attempt: 2 });
    assert_eq!(says(&app), refused);
    let missing = "ccm was not found on the remote machine";
    report(&mut app, "build-box", MachineStatus::Error { kind: MachineErrorKind::NoCcm, message: missing.into() });
    assert_eq!(says(&app), said("build-box · never synced", Some(missing)));
}
