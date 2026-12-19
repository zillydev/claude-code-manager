//! The panel's rows: one per model its CLI listed, named by the model it resolves to, with Claude's aliases of one
//! model (`default`, `opus`, both Opus 5.5) as one row, and the model in use added when no row names it.

use ccm_domain::backend::chat::{CLAUDE_EFFORTS, ModelChoice};
use ccm_domain::details::{model_name, short_model};

use super::{DEFAULT_ID, SHOWN_ROWS, unlisted_name};

const CUSTOM: &str = "Custom model";

/// A row of the panel: a model the CLI listed, or the one in use that it did not (`custom`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRow {
    /// The id a pick stores and `SetModel` sends: the row's first id.
    pub value: String,
    pub label: String,
    /// What it is for, beside its name; a model the CLI did not list is `Custom model`.
    pub description: Option<String>,
    /// The model's effort levels, lowest first.
    pub efforts: Vec<String>,
    /// Every listed id the row stands for, and the model they resolve to.
    pub ids: Vec<String>,
    pub resolved: Option<String>,
    /// Codex's `priority` ("Fast") tier description when offered by this model.
    pub fast_description: Option<String>,
    pub custom: bool,
}

impl ModelRow {
    fn of(m: &ModelChoice) -> ModelRow {
        let label = m.resolved.as_deref().map(model_name).filter(|n| Some(n.as_str()) != m.resolved.as_deref()).unwrap_or(m.label.clone());
        let lead = format!("{label} · ");
        let description = m.description.as_deref().map(|d| d.strip_prefix(&lead).unwrap_or(d).to_owned());
        ModelRow {
            value: m.id.clone(),
            label,
            description,
            efforts: m.efforts.clone(),
            ids: vec![m.id.clone()],
            resolved: m.resolved.clone(),
            fast_description: m.fast_description.clone(),
            custom: false,
        }
    }

    /// Whether `value` names this row: one of its ids, the model they resolve to, its label, or the same model without
    /// the `claude-` prefix and date.
    pub fn names(&self, value: &str) -> bool {
        self.label == value || self.ids.iter().chain(&self.resolved).any(|id| id == value || short_model(id) == short_model(value))
    }
}

/// The listed models, a row per model: Claude rows that resolve to one model join the first that is not `default`,
/// which stands alone only when nothing else resolves to its model. The model in use joins at `SHOWN_ROWS` (or last)
/// when no row names it.
pub fn menu_rows(models: &[ModelChoice], current: Option<&str>) -> Vec<ModelRow> {
    let is_default = |m: &ModelChoice| m.id == DEFAULT_ID;
    let (defaults, named): (Vec<&ModelChoice>, Vec<&ModelChoice>) = models.iter().partition(|m| is_default(m));
    let mut rows: Vec<ModelRow> = Vec::with_capacity(models.len());
    for m in models {
        if is_default(m) && named.iter().any(|o| o.resolved.is_some() && o.resolved == m.resolved) {
            continue;
        }
        match model_row(&mut rows, m) {
            Some(row) => row.ids.push(m.id.clone()),
            None => rows.push(ModelRow::of(m)),
        }
    }
    for m in defaults {
        if let Some(row) = model_row(&mut rows, m).filter(|r| !r.ids.contains(&m.id)) {
            row.ids.push(m.id.clone());
        }
    }
    if let Some(value) = current.filter(|v| !rows.iter().any(|r| r.names(v))) {
        let efforts = if value.starts_with("claude-") { CLAUDE_EFFORTS.map(str::to_string).to_vec() } else { Vec::new() };
        let row = ModelRow {
            value: value.to_string(),
            label: unlisted_name(value),
            description: Some(CUSTOM.into()),
            efforts,
            ids: vec![value.to_string()],
            resolved: None,
            fast_description: None,
            custom: true,
        };
        rows.insert(SHOWN_ROWS.min(rows.len()), row);
    }
    rows
}

/// The row a non-`default` model resolving to `m`'s model already has.
fn model_row<'a>(rows: &'a mut [ModelRow], m: &ModelChoice) -> Option<&'a mut ModelRow> {
    rows.iter_mut().find(|r| r.value != DEFAULT_ID && r.resolved.is_some() && r.resolved == m.resolved)
}

/// The row ticked as the session's: the one `current` names, else the one the CLI's default model names (what the chip
/// shows, which a user's settings can make other than the `default` alias's model), else the CLI's `default` row.
pub fn current_row(rows: &[ModelRow], current: Option<&str>, default_model: Option<&str>) -> Option<usize> {
    let named = |v: &str| rows.iter().position(|r| r.names(v));
    current
        .and_then(named)
        .or_else(|| default_model.and_then(named))
        .or_else(|| rows.iter().position(|r| r.ids.iter().any(|id| id == DEFAULT_ID)))
}

/// Rows shown before "More models": `SHOWN_ROWS`, one more when the custom row sits among them, all once opened.
pub fn visible_count(rows: &[ModelRow], more: bool) -> usize {
    if more {
        return rows.len();
    }
    let custom_shown = rows.iter().position(|r| r.custom).is_some_and(|at| at <= SHOWN_ROWS);
    rows.len().min(SHOWN_ROWS + usize::from(custom_shown))
}
