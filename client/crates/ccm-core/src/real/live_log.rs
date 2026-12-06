//! The `ccm-live:` stderr lines a live run (`RealConfig::live_log`) writes as its events are drained, so the harness
//! knows which sessions, forks and process groups to check on disk and for orphans once the run ends.

use std::collections::HashSet;
use std::sync::Mutex;

use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ChatEvent, HostPhase};

use crate::Event;
use crate::util::lock;

pub const SESSION: &str = "ccm-live: session";
pub const REKEYED: &str = "ccm-live: rekeyed";
pub const FORKED: &str = "ccm-live: forked";
pub const GROUP: &str = "ccm-live: group";
pub const SHUT_DOWN: &str = "ccm-live: shut down";

/// The hosts whose process group is already logged, by session and generation.
#[derive(Default)]
pub(super) struct LiveLog {
    grouped: Mutex<HashSet<(SessionId, u64)>>,
}

impl LiveLog {
    /// Writes the line `event` calls for; a host going live is named with its process group, once per generation.
    pub(super) fn observe(&self, event: &Event, pgid: impl Fn(&SessionId) -> Option<i32>) {
        if let Some(line) = line(event) {
            eprintln!("{line}");
        }
        if let Event::Chat(env) = event
            && env.event == (ChatEvent::Phase { phase: HostPhase::Live })
            && let Some(pgid) = pgid(&env.session)
            && lock(&self.grouped).insert((env.session.clone(), env.host))
        {
            eprintln!("{}", group_line(pgid, &env.session));
        }
    }
}

/// The line a new, renamed or forked session calls for.
fn line(event: &Event) -> Option<String> {
    match event {
        Event::SessionCreated { session, provider, .. } => Some(format!("{SESSION} {} {session}", provider.as_str())),
        Event::SessionRekeyed { from, to } => Some(format!("{REKEYED} {from} {to}")),
        Event::Forked { made: Ok(made), .. } => Some(format!("{FORKED} {made}")),
        _ => None,
    }
}

fn group_line(pgid: i32, session: &SessionId) -> String {
    format!("{GROUP} {pgid} {session}")
}

#[cfg(test)]
mod tests {
    use ccm_domain::Provider;
    use ccm_domain::backend::chat::ChatEnvelope;

    use super::*;

    fn id(raw: &str) -> SessionId {
        SessionId::new(raw).unwrap()
    }

    #[test]
    fn each_followed_event_has_its_line() {
        let created = |provider| Event::SessionCreated { session: id("s1"), provider, cwd: "/tmp/x".into(), branch: None, ask: 1 };
        assert_eq!(line(&created(Provider::Claude)).as_deref(), Some("ccm-live: session claude s1"));
        assert_eq!(line(&created(Provider::Agy)).as_deref(), Some("ccm-live: session agy s1"));
        let rekeyed = Event::SessionRekeyed { from: id("s1"), to: id("s2") };
        assert_eq!(line(&rekeyed).as_deref(), Some("ccm-live: rekeyed s1 s2"));
        let forked = |made| Event::Forked { from: id("s1"), ask: 1, made };
        assert_eq!(line(&forked(Ok(id("s3")))).as_deref(), Some("ccm-live: forked s3"));
        assert_eq!(line(&forked(Err("no such message".into()))), None, "a failed fork made nothing");
        let live = ChatEnvelope { session: id("s1"), host: 1, seq: 1, event: ChatEvent::Phase { phase: HostPhase::Live } };
        assert_eq!(line(&Event::Chat(live)), None, "a group line needs the pgid");
        assert_eq!(line(&Event::Warnings(Vec::new())), None);
        assert_eq!(group_line(4242, &id("s1")), "ccm-live: group 4242 s1");
    }
}
