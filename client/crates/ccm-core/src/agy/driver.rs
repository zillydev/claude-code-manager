//! `AgyDriver`: `agy acp` in the shared process shell (`line_driver`), and its `DriverFactory`, which starts it
//! reconciled against its steps.

use std::process::Command;

use ccm_domain::Provider;

use super::probe::probe;
use super::reconcile::Reconciled;
use super::translate::Translator;
use super::usage::usage;
use super::{ACP_ARGS, ENV_REMOVE};
use crate::driver::{ChatDriver, DriverError, DriverFactory, DriverSpec, ProbeDone, Sink, UsageDone, UsageFailure, answer_on_thread};
use crate::hosts::{Clock, wall_clock};
use crate::line_driver::LineDriver;
use crate::timing;

/// Starts `AgyDriver`s; refuses any other provider.
#[derive(Clone, Copy, Debug, Default)]
pub struct AgyDriverFactory;

impl DriverFactory for AgyDriverFactory {
    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        match provider {
            Provider::Agy => AgyDriver::host(spec, sink, wall_clock()),
            Provider::Claude | Provider::Codex => Err(DriverError::Unsupported("AgyDriverFactory starts agy only".into())),
        }
    }

    fn probe(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        match provider {
            Provider::Agy => {
                answer_on_thread("ccm-agy-probe", move || probe(&spec, timing::INFO_PROBE), done, |why| Err(DriverError::Spawn(why)));
            }
            Provider::Claude | Provider::Codex => done(Err(DriverError::Unsupported("AgyDriverFactory asks agy only".into()))),
        }
    }

    fn usage(&self, provider: Provider, spec: DriverSpec, done: UsageDone) {
        match provider {
            Provider::Agy => {
                answer_on_thread("ccm-agy-usage", move || usage(&spec, timing::USAGE), done, |why| Err(UsageFailure::Failed(why)))
            }
            Provider::Claude | Provider::Codex => done(Err(UsageFailure::Failed("AgyDriverFactory asks agy only".into()))),
        }
    }
}

/// One `agy acp` for one session.
pub type AgyDriver = LineDriver<Translator>;

impl LineDriver<Translator> {
    /// Spawns `program program_args… acp --disable-telemetry` in `spec.cwd` with `spec.env`, and starts the handshake;
    /// prompts sent before the session opens are written once it has.
    pub fn start(spec: DriverSpec, sink: Sink) -> Result<AgyDriver, DriverError> {
        AgyDriver::start_on(spec, sink, wall_clock())
    }

    /// An Agy host: the driver on `spec`, its events stamped by `clock` and reconciled against its steps.
    pub fn host(spec: DriverSpec, sink: Sink, clock: Clock) -> Result<Box<dyn ChatDriver>, DriverError> {
        let wire_clock = clock.clone();
        let start = |spec, sink| Ok(Box::new(AgyDriver::start_on(spec, sink, wire_clock)?) as Box<dyn ChatDriver>);
        Ok(Box::new(Reconciled::wrap_on(spec, sink, start, clock, timing::AGY_RETRY)?))
    }

    /// `start`, its events stamped by `clock` (the backend's).
    pub fn start_on(spec: DriverSpec, sink: Sink, clock: Clock) -> Result<AgyDriver, DriverError> {
        let command = command(&spec, &ACP_ARGS);
        LineDriver::spawn(Provider::Agy, "agy", command, Translator::new(spec), sink, clock)
    }
}

/// `spec`'s program with `args` after its own, in its folder and environment, never with `ENV_REMOVE`.
pub(super) fn command(spec: &DriverSpec, args: &[&str]) -> Command {
    spec.command(args, &ENV_REMOVE)
}
