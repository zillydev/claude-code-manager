//! Asking agy its models before any of its sessions runs: `agy models` lists them (`<id>\t<label>` a line on stdout,
//! "Fetching available models..." on stderr) without a model turn or a conversation, as `session/new` would make.

use std::time::Duration;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};

use super::driver;
use crate::driver::{DriverError, DriverSpec};
use crate::process::{Heard, ask_once};

/// What `agy models` lists, run as `spec` says in `spec.cwd`; `within` bounds the whole run.
pub fn probe(spec: &DriverSpec, within: Duration) -> Result<ChatInfo, DriverError> {
    let mut out = String::new();
    let asked = ask_once(driver::command(spec, &["models"]), &[], within, |heard| match heard {
        Heard::Line(line) => {
            out.push_str(line);
            out.push('\n');
            None
        }
        Heard::End { stderr } => Some(parse_models(&out).map_err(|why| say_signed_out(why, stderr))),
    });
    let models = asked.map_err(|why| DriverError::Spawn(format!("{}: {why}", spec.program.display())))?;
    Ok(ChatInfo { provider: Provider::Agy, models, ..ChatInfo::default() })
}

/// The models `agy models` printed. An id carries its thinking level (`gemini-4-neon-high`), as ACP's
/// `availableModels[].modelId` does, so a choice has no efforts and a pick replays as `session/set_model`.
pub fn parse_models(out: &str) -> Result<Vec<ModelChoice>, String> {
    let models: Vec<ModelChoice> = out
        .lines()
        .filter_map(|line| {
            let (id, label) = line.split_once('\t')?;
            let id = id.trim();
            let ok = !id.is_empty() && !id.starts_with('-') && !id.contains(char::is_whitespace);
            ok.then(|| ModelChoice {
                id: id.to_owned(),
                label: Some(label.trim()).filter(|l| !l.is_empty()).unwrap_or(id).to_owned(),
                efforts: Vec::new(),
                description: None,
            })
        })
        .collect();
    if !models.is_empty() {
        return Ok(models);
    }
    Err(signed_out(out).unwrap_or_else(|| match out.lines().rev().find(|l| !l.trim().is_empty()) {
        Some(last) => format!("`agy models` listed no models: {last}"),
        None => "`agy models` listed no models".to_owned(),
    }))
}

/// agy signed out says so instead of listing ("Please sign in to view available models").
fn signed_out(text: &str) -> Option<String> {
    text.to_lowercase().contains("sign in").then(|| "Antigravity is signed out".to_owned())
}

fn say_signed_out(why: String, stderr: &[String]) -> String {
    signed_out(&stderr.join("\n")).unwrap_or(why)
}
