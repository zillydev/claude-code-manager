//! A running Codex host's `account/rateLimits/updated` (as its driver reports it) reaches every window as
//! `Event::Usage`, never as a session event, so the session's numbered stream has no gap where it was heard.

use ccm_domain::backend::chat::{ChatEvent, RunState};
use ccm_domain::usage::{Meter, UsageBucket, UsageSnapshot, UsageUpdate, WEEK_MS};
use ccm_domain::{Event, Provider};

use super::Harness;
use super::script::{Factory, next};
use crate::MAIN;

#[test]
fn a_hosts_limits_go_to_every_window_and_take_no_number_in_its_session() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let session = h.minted(Provider::Codex);
    h.send(&session, MAIN, "hi");
    let host = next(&started);
    host.say(ChatEvent::Run { run: RunState::Running });
    let bucket =
        UsageBucket { id: "codex/primary".into(), label: "Weekly".into(), used_percent: 81, resets_at_ms: None, window_ms: Some(WEEK_MS) };
    let usage = UsageSnapshot { plan: None, buckets: vec![bucket], meter: Meter::default() };
    host.say(ChatEvent::Usage { usage: usage.clone() });
    host.say(ChatEvent::Run { run: RunState::Idle });
    let Event::Usage { provider, update: UsageUpdate::Heard { usage: heard, .. } } =
        h.until("the limits", |e| matches!(e, Event::Usage { .. }))
    else {
        panic!("not heard")
    };
    assert_eq!((provider, heard), (Provider::Codex, usage));
    h.chat_until(&session, "the turn's end", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
    let seqs: Vec<u64> = h.seen.iter().filter_map(|e| if let Event::Chat(env) = e { Some(env.seq) } else { None }).collect();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "the session's stream has no gap: {seqs:?}");
    assert!(!h.seen.iter().any(|e| matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Usage { .. }))));
}
