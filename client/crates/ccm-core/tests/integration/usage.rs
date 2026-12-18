//! Each provider's account limits on the installed CLI, signed in from the sandbox (`claude -p`'s `get_usage`, `agy
//! usage --json` under the sandbox's HOME, `codex app-server`'s `account/rateLimits/read`): `RefreshUsage` answers at
//! least one limit as `% used`, with no host started. The sandbox signs Claude in with a `CLAUDE_CODE_OAUTH_TOKEN`, for
//! which `get_usage` reports no plan limits: that must read as such, never as signed out.

use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::usage::UsageUpdate;
use ccm_domain::{Command, Event, Provider};

use crate::rig::Rig;

pub fn limits(provider: Provider) {
    let mut rig = Rig::minted("usage", provider);
    let from = rig.mark();
    rig.send(Command::RefreshUsage { provider: Some(provider) });
    let fetched = |e: &Event| matches!(e, Event::Usage { provider: p, update: UsageUpdate::Fetched { .. } } if *p == provider);
    let at = rig.wait(from, "the provider's limits", fetched);
    let Event::Usage { update: UsageUpdate::Fetched { usage, .. }, .. } = rig.seen[at].clone() else { panic!("not a fetch") };
    let snapshot = match usage {
        Err(why) if provider == Provider::Claude && why == "This sign-in reports no plan limits" => {
            eprintln!("live: claude usage: {why} (the sandbox's token sign-in)");
            return rig.finish();
        }
        other => other.unwrap_or_else(|why| panic!("{} said no limits: {why}", provider.as_str())),
    };
    assert!(!snapshot.buckets.is_empty(), "{} listed no limit: {snapshot:#?}", provider.as_str());
    if provider == Provider::Agy {
        assert!(snapshot.plan.as_deref().is_some_and(|p| !p.is_empty()), "agy reported no plan tier: {snapshot:#?}");
    }
    for bucket in &snapshot.buckets {
        assert!(!bucket.label.is_empty() && bucket.used_percent <= 100, "{bucket:#?}");
    }
    let hosted = rig.chats(from).into_iter().filter(|env| matches!(env.event, ChatEvent::Phase { .. })).count();
    assert_eq!(hosted, 0, "fetching started no host");
    let rows: Vec<String> = snapshot.buckets.iter().map(|b| format!("{} {}%", b.label, b.used_percent)).collect();
    eprintln!("live: {} usage, plan {:?}: {}", provider.as_str(), snapshot.plan, rows.join(", "));
    rig.finish();
}
