//! `AgyDriver`: `agy acp` in the shared process shell (`line_driver`), which a host runs reconciled against its steps.

use std::process::Command;

use ccm_domain::Provider;

use super::reconcile::Reconciled;
use super::translate::Translator;
use super::{ACP_ARGS, ENV_REMOVE};
use crate::driver::{ChatDriver, DriverError, DriverSpec, Sink};
use crate::hosts::{Clock, wall_clock};
use crate::line_driver::LineDriver;
use crate::timing;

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
