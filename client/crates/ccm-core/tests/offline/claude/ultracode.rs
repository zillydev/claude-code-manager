//! Ultracode over the stand-in, as 2.1.336 keeps it: on from the command line, off when an effort moves the level,
//! back on by its own flag setting, and a typed `/effort ultracode off` read back without a word on the wire.

use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{Applied, ChatEvent};

use super::driver::Host;
use crate::ended;

fn ultracode(on: bool) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::Settings(Applied { ultracode: Some(u), .. }) if *u == on)
}

#[test]
fn ultracode_starts_on_from_the_command_line_and_follows_every_way_to_change_it() {
    let mut host = Host::fake_with(|spec| spec.ultracode = true);
    host.send("hello", false);
    host.until("ultracode on from --settings", ultracode(true));
    host.until("the turn's end", ended);

    host.input(DriverInput::SetEffort { effort: Some("low".into()) });
    let moved = host.until("the effort's settings", |e| matches!(e, ChatEvent::Settings(Applied { effort: Some(e), .. }) if e == "low"));
    assert!(moved.last().is_some_and(ultracode(false)), "an effort that moves the level turns it off: {moved:?}");
    host.input(DriverInput::SetUltracode { on: true });
    host.until("ultracode back on", ultracode(true));

    host.send("/effort ultracode off", false);
    host.until("the typed command's re-read", ultracode(false));
}
