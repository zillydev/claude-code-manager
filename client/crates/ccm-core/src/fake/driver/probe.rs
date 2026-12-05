//! The fake factory's answer to a probe of what a CLI offers: at once by default (so a picture's model menu is filled
//! in the frame its session opens), failing, or held until a test answers it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatInfo;

use super::FakeDriverFactory;
use super::start::scripted_info;
use crate::driver::{DriverError, DriverSpec, ProbeDone};
use crate::fake::script::{DriverScript, FakeProbe};
use crate::util::lock;

/// The probes asked and those held. Clones share them.
#[derive(Clone, Default)]
pub struct FakeProbes(Arc<Mutex<Probes>>);

#[derive(Default)]
struct Probes {
    how: BTreeMap<Provider, FakeProbe>,
    asked: Vec<(Provider, DriverSpec)>,
    held: BTreeMap<Provider, (ProbeDone, ChatInfo)>,
}

impl FakeProbes {
    /// Every probe asked so far, oldest first.
    pub fn asked(&self) -> Vec<(Provider, DriverSpec)> {
        lock(&self.0).asked.clone()
    }

    /// Answers `provider`'s held probe as its CLI would; false when none is held.
    pub fn answer(&self, provider: Provider) -> bool {
        let held = lock(&self.0).held.remove(&provider);
        held.map(|(done, info)| done(Ok(info))).is_some()
    }

    /// Fails `provider`'s held probe with `why`; false when none is held.
    pub fn fail(&self, provider: Provider, why: &str) -> bool {
        let held = lock(&self.0).held.remove(&provider);
        held.map(|(done, _)| done(Err(DriverError::Spawn(why.to_owned())))).is_some()
    }
}

impl FakeDriverFactory {
    /// How each provider's CLI answers a probe from now on.
    pub(super) fn set_probes(&self, how: &BTreeMap<Provider, FakeProbe>) {
        lock(&self.probes.0).how.clone_from(how);
    }

    pub(super) fn ask(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        let script = lock(&self.fresh).get(&provider).cloned().unwrap_or_else(|| DriverScript::echo(provider));
        let said = scripted_info(provider, &script.version, &script.commands, &spec.session);
        // `agy models` lists the models alone.
        let info = match provider {
            Provider::Claude => ChatInfo { session: None, ..said },
            Provider::Agy => ChatInfo { provider, models: said.models, ..ChatInfo::default() },
        };
        let how = {
            let mut probes = lock(&self.probes.0);
            probes.asked.push((provider, spec));
            probes.how.get(&provider).cloned().unwrap_or_default()
        };
        match how {
            FakeProbe::Answer => done(Ok(info)),
            FakeProbe::Fail(why) => done(Err(DriverError::Spawn(why))),
            FakeProbe::Hold => drop(lock(&self.probes.0).held.insert(provider, (done, info))),
        }
    }
}
