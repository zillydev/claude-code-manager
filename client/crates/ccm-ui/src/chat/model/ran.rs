//! What a session's own file says it last ran on: the last reply's model and effort (Codex's `turn_context`, Claude's
//! `effort`, Agy's leveled id split by core), which stand in for a pick the session never stored.

use ccm_domain::backend::chat::ModelChoice;
use ccm_domain::backend::composer::Pick;
use ccm_domain::backend::transcript::{Turn, TurnKind};

use super::{fit, menu_rows};

/// The last reply that names its model, as a pick.
pub fn ran(turns: &[Turn], models: &[ModelChoice]) -> Option<Pick> {
    let (model, effort, fast, at_ms) = turns.iter().rev().find_map(|t| match &t.kind {
        TurnKind::Assistant { model: Some(model), effort, fast, .. } if !model.is_empty() => Some((model, effort, *fast, t.at_ms)),
        _ => None,
    })?;
    Some(Pick { fast, at_ms: at_ms.unwrap_or_default(), ..ran_on(model, effort.as_deref(), models) })
}

/// `model` at `effort` as a pick: the model as its row stores it, the effort as that row takes it; a model `models` does
/// not list keeps its id and effort (the panel adds it as a custom row).
pub fn ran_on(model: &str, effort: Option<&str>, models: &[ModelChoice]) -> Pick {
    let (model, effort) = match menu_rows(models, None).into_iter().find(|r| r.names(model)) {
        Some(row) => {
            let effort = fit(&row.efforts, effort);
            (row.value, effort)
        }
        None => (model.to_owned(), effort.map(str::to_owned)),
    };
    Pick { model: Some(model), effort, ultracode: None, fast: None, at_ms: 0 }
}
