//! Every provider's CLI behind one `DriverFactory`: each method matches the provider once and calls that CLI's module.

use std::sync::Arc;

use ccm_domain::Provider;
use ccm_domain::backend::TitleFailure;

use super::Clock;
use crate::driver::{
    ChatDriver, DriverError, DriverFactory, DriverSpec, NativeCall, NativeDone, ProbeDone, Sink, TitleDone, UsageDone, UsageFailure,
    answer_on_thread,
};
use crate::{agy, claude, codex, opencode, timing};

/// Starts and asks the CLIs, each the program its spec names.
#[derive(Clone)]
pub struct Clis {
    /// What every driver stamps its events with.
    pub clock: Clock,
}

impl DriverFactory for Clis {
    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        let clock = Arc::clone(&self.clock);
        match provider {
            Provider::Claude => Ok(Box::new(claude::ClaudeDriver::start_on(spec, sink, clock)?)),
            Provider::Agy => agy::AgyDriver::host(spec, sink, clock),
            Provider::Codex => Ok(Box::new(codex::CodexDriver::start_on(spec, sink, clock)?)),
            Provider::OpenCode => Ok(Box::new(opencode::OpenCodeDriver::start_on(spec, sink, clock)?)),
        }
    }

    fn probe(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        let ask = move || match provider {
            Provider::Claude => claude::probe(&spec, timing::INFO_PROBE),
            Provider::Agy => agy::probe(&spec, timing::INFO_PROBE),
            Provider::Codex => codex::probe(&spec, timing::INFO_PROBE),
            Provider::OpenCode => opencode::probe(&spec),
        };
        answer_on_thread(&format!("ccm-{}-probe", provider.as_str()), ask, done, |why| Err(DriverError::Spawn(why)));
    }

    fn usage(&self, provider: Provider, spec: DriverSpec, done: UsageDone) {
        let clock = Arc::clone(&self.clock);
        let ask = move || match provider {
            Provider::Claude => claude::usage(&spec, timing::USAGE),
            Provider::Agy => agy::usage(&spec, timing::USAGE),
            Provider::Codex => codex::usage::usage_on(&spec, timing::USAGE, &clock),
            Provider::OpenCode => opencode::usage(&spec),
        };
        answer_on_thread(&format!("ccm-{}-usage", provider.as_str()), ask, done, |why| Err(UsageFailure::Failed(why)));
    }

    fn regenerate_title(&self, spec: DriverSpec, description: String, done: TitleDone) {
        let ask = move || claude::regenerate_title(&spec, &description, timing::TITLE_REGENERATE);
        answer_on_thread("ccm-claude-title", ask, done, |why| Err(TitleFailure::Failed(why)));
    }

    fn native(&self, provider: Provider, spec: DriverSpec, call: NativeCall) -> Result<NativeDone, DriverError> {
        match provider {
            Provider::Codex => codex::native::call(&spec, &call, timing::ONE_SHOT),
            Provider::OpenCode => opencode::native(&spec, &call),
            Provider::Claude | Provider::Agy => {
                Err(DriverError::Unsupported(format!("{} changes no sessions of its own", provider.as_str())))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ccm_domain::SessionId;

    use super::super::{Cli, Launch, wall_clock};
    use super::*;

    #[test]
    fn a_native_call_runs_on_exactly_the_providers_that_fork_natively() {
        let session = SessionId::new("s").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let home = |key: &str| (key == opencode::HOME_VAR).then(|| dir.path().into());
        // It names no program, so a call that is not refused fails to start one.
        let launch = Launch {
            home: Some(dir.path().to_owned()),
            opencode_home: opencode::Home::from_vars(home, None).unwrap(),
            opencode: Cli { env: vec![(opencode::HOME_VAR.to_owned(), dir.path().display().to_string())], ..Cli::default() },
            ..Launch::default()
        };
        for provider in Provider::ALL {
            let spec = launch.one_shot_spec(provider, &session).unwrap();
            let got = Clis { clock: wall_clock() }.native(provider, spec, NativeCall::Archive { session: session.clone() });
            assert_eq!(matches!(got, Err(DriverError::Unsupported(_))), !provider.forks_natively(), "{provider:?}: {got:?}");
        }
    }
}
