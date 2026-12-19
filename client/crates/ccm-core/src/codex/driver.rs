//! `CodexDriver`: `codex app-server --stdio` in the shared process shell (`line_driver`), and Codex's
//! `DriverFactory`, which also asks the CLI its models (`probe`) and forks and archives its sessions (`native`).

use ccm_domain::Provider;

use super::native;
use super::probe::probe;
use super::translate::Translator;
use super::usage::usage_on;
use super::{APP_SERVER_ARGS, ENV_REMOVE};
use crate::driver::{
    ChatDriver, DriverError, DriverFactory, DriverSpec, NativeCall, NativeDone, ProbeDone, Sink, UsageDone, UsageFailure, answer_on_thread,
};
use crate::hosts::{Clock, wall_clock};
use crate::line_driver::LineDriver;
use crate::timing;

/// Starts `CodexDriver`s, asks `codex app-server` what it offers and runs its native calls; refuses any other provider.
#[derive(Clone, Copy, Debug, Default)]
pub struct CodexDriverFactory;

impl CodexDriverFactory {
    /// Fetches Codex's account limits on a background thread, comparing `resetsAt` against `clock`.
    pub(crate) fn usage_on(spec: DriverSpec, clock: Clock, done: UsageDone) {
        answer_on_thread("ccm-codex-usage", move || usage_on(&spec, timing::USAGE, &clock), done, |why| Err(UsageFailure::Failed(why)));
    }
}

impl DriverFactory for CodexDriverFactory {
    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        match provider {
            Provider::Codex => Ok(Box::new(CodexDriver::start_on(spec, sink, wall_clock())?)),
            Provider::Claude | Provider::Agy => Err(DriverError::Unsupported("CodexDriverFactory starts codex only".into())),
        }
    }

    fn probe(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        match provider {
            Provider::Codex => {
                answer_on_thread("ccm-codex-probe", move || probe(&spec, timing::INFO_PROBE), done, |why| Err(DriverError::Spawn(why)));
            }
            Provider::Claude | Provider::Agy => done(Err(DriverError::Unsupported("CodexDriverFactory asks codex only".into()))),
        }
    }

    fn usage(&self, provider: Provider, spec: DriverSpec, done: UsageDone) {
        match provider {
            Provider::Codex => Self::usage_on(spec, wall_clock(), done),
            Provider::Claude | Provider::Agy => done(Err(UsageFailure::Failed("CodexDriverFactory asks codex only".into()))),
        }
    }

    fn native(&self, provider: Provider, spec: DriverSpec, call: NativeCall) -> Result<NativeDone, DriverError> {
        match provider {
            Provider::Codex => native::call(&spec, &call, timing::ONE_SHOT),
            Provider::Claude | Provider::Agy => Err(DriverError::Unsupported("CodexDriverFactory runs codex only".into())),
        }
    }
}

/// One `codex app-server` for one session.
pub type CodexDriver = LineDriver<Translator>;

impl LineDriver<Translator> {
    /// Spawns `program program_args… app-server --stdio` in `spec.cwd` with `spec.env`, its events stamped by `clock`,
    /// and opens the thread; prompts sent before it opens are written once it has.
    pub fn start_on(spec: DriverSpec, sink: Sink, clock: Clock) -> Result<CodexDriver, DriverError> {
        let command = spec.command(&APP_SERVER_ARGS, &ENV_REMOVE);
        let mut translator = Translator::new(spec);
        translator.preview = |path| {
            let image = claude_code_manager_core::image_file::read_image_file(path).ok()?;
            Some(ccm_domain::backend::chat::ImageAttachment { media_type: image.media_type, base64: image.data })
        };
        LineDriver::spawn(Provider::Codex, "codex", command, translator, sink, clock)
    }
}
