//! `OpenCodeDriver`: the translator over the user's background service (`service_driver`).

use ccm_domain::Provider;

use super::Locator;
use super::service::{ENV_REMOVE, Service};
use super::translate::{Mint, Setup, Translator};
use crate::driver::{DriverError, DriverSpec, Sink};
use crate::hosts::Clock;
use crate::service_driver::ServiceDriver;

/// One session of OpenCode's service.
pub type OpenCodeDriver = ServiceDriver<Translator>;

impl ServiceDriver<Translator> {
    /// Reaches the service of the `opencode` that `spec` names, starting it if need be, and opens the session there;
    /// prompts sent before it is open are posted once it is.
    pub fn start_on(spec: DriverSpec, sink: Sink, clock: Clock) -> Result<OpenCodeDriver, DriverError> {
        let service = Service::of(&spec)?;
        let setup = Setup {
            environment: spec.environment(&ENV_REMOVE),
            home: service.home.clone(),
            listed: Locator::exists,
            mint: Mint::new(|| uuid::Uuid::new_v4().as_u128()),
            spec,
        };
        ServiceDriver::open(Provider::OpenCode, "opencode", service, Translator::new(setup), sink, clock)
    }
}
