//! Fetching each provider's account limits for every window: one fetch per provider at a time, each on a thread of its
//! own so agy's slow run never holds up the others, every answer sent to every connection as `Event::Usage`.

use std::sync::Arc;

use ccm_domain::usage::UsageUpdate;
use ccm_domain::{Event, Provider};

use super::client::Shared;
use super::shared::Runtime;
use crate::driver::UsageFailure;
use crate::util::lock;

impl Shared {
    /// Fetches `provider`'s limits (every provider's for `None`); one already being fetched joins that fetch.
    pub(super) fn refresh_usage(&self, provider: Option<Provider>) {
        for provider in provider.map_or_else(|| Provider::ALL.to_vec(), |p| vec![p]) {
            if !lock(&self.usage).insert(provider) {
                continue;
            }
            self.broadcast.push([Event::Usage { provider, update: UsageUpdate::Refreshing }]);
            let (runtime, work) = (Arc::clone(&self.runtime), self.work());
            self.hosts.usage(
                provider,
                Box::new(move |answer| {
                    let _work = work;
                    runtime.usage_answered(provider, answer);
                }),
            );
        }
    }
}

impl Runtime {
    fn usage_answered(&self, provider: Provider, answer: Result<ccm_domain::usage::UsageSnapshot, UsageFailure>) {
        lock(&self.usage).remove(&provider);
        let at_ms = (self.clock)();
        let update = match answer {
            Ok(snapshot) => UsageUpdate::Fetched { at_ms, usage: Ok(snapshot), no_limits: false },
            Err(UsageFailure::Missing) => UsageUpdate::Missing,
            Err(UsageFailure::NoLimits(why)) => UsageUpdate::Fetched { at_ms, usage: Err(why), no_limits: true },
            Err(UsageFailure::Failed(why)) => UsageUpdate::Fetched { at_ms, usage: Err(why), no_limits: false },
        };
        self.broadcast.push([Event::Usage { provider, update }]);
    }
}
