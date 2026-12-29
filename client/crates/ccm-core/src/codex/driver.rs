//! `CodexDriver`: `codex app-server --stdio` in the shared process shell (`line_driver`).

use ccm_domain::Provider;

use super::translate::Translator;
use super::{APP_SERVER_ARGS, ENV_REMOVE};
use crate::driver::{DriverError, DriverSpec, Sink};
use crate::hosts::Clock;
use crate::line_driver::LineDriver;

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
