//! Whether a CLI lists the model and effort a session is asked to run on, and what a refusal says.

use std::collections::BTreeSet;

use super::{ModelChoice, split_unlisted};
use crate::session::Provider;

/// How many models a refusal names: OpenCode can list hundreds.
const NAMED: usize = 12;

/// Why `model` or `effort` is not one that `provider`'s CLI takes, when it listed any `models`.
pub fn unlisted(provider: Provider, model: Option<&str>, effort: Option<&str>, models: &[ModelChoice]) -> Option<String> {
    if models.is_empty() {
        return None;
    }
    let (choice, level) = match model {
        Some(model) => {
            // Only agy's ids can be said with a level behind them; any other CLI is handed the id as it is.
            let (base, level) = match provider {
                Provider::Agy => split_unlisted(models, model),
                Provider::Claude | Provider::Codex | Provider::OpenCode => (model, None),
            };
            let Some(found) = models.iter().find(|m| m.id == base || m.resolved.as_deref() == Some(base)) else {
                return Some(format!("model {model} is not one this CLI lists: {}", likeliest(models, model)));
            };
            (Some(found), level)
        }
        None => (None, None),
    };
    let effort = effort.or(level)?;
    let mut efforts: Vec<&str> = match choice {
        Some(m) => m.efforts.iter().map(String::as_str).collect(),
        None => models.iter().flat_map(|m| m.efforts.iter().map(String::as_str)).collect(),
    };
    let mut seen = BTreeSet::new();
    efforts.retain(|e| seen.insert(*e));
    (!efforts.contains(&effort)).then(|| {
        let of = choice.map_or("any model", |m| &m.id);
        let named = if efforts.is_empty() { "none".to_owned() } else { efforts.join(", ") };
        format!("effort {effort} is not one {of} takes: {named}")
    })
}

/// The models a refusal names, those that hold the words of `asked` first.
fn likeliest(models: &[ModelChoice], asked: &str) -> String {
    let words = asked.rsplit('/').next().unwrap_or(asked).to_lowercase();
    let mut ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    ids.sort_by_key(|id| !id.to_lowercase().contains(&words));
    let more = ids.len().saturating_sub(NAMED);
    ids.truncate(NAMED);
    let named = ids.join(", ");
    if more == 0 { named } else { format!("{named} and {more} more") }
}
