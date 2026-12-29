//! The panel's rows: one per model its CLI listed, named by the model it resolves to, with Claude's aliases of one
//! model (`default`, `opus`, both Opus 5.5) as one row, those of a list with vendors by vendor, and the model in use
//! added when no row names it.

use ccm_domain::backend::chat::{CLAUDE_EFFORTS, ModelChoice};
use ccm_domain::details::model_name;

use super::{DEFAULT_ID, SHOWN_ROWS, named, unlisted_name};

const CUSTOM: &str = "Custom model";

/// A row of the panel: a model the CLI listed, or the one in use that it did not (`custom`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRow {
    /// The id a pick stores and `SetModel` sends: the row's first id.
    pub value: String,
    pub label: String,
    /// Who makes or serves it (`ModelChoice::vendor`).
    pub vendor: Option<String>,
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
            vendor: m.vendor.clone(),
            description,
            efforts: m.efforts.clone(),
            ids: vec![m.id.clone()],
            resolved: m.resolved.clone(),
            fast_description: m.fast_description.clone(),
            custom: false,
        }
    }

    /// Whether `value` names one of the row's models.
    pub fn names(&self, value: &str) -> bool {
        named(self.vendor.as_deref(), &self.label, self.ids.iter().chain(&self.resolved), value)
    }
}

/// The listed models, a row per model: Claude rows that resolve to one model join the first that is not `default`,
/// which stands alone only when nothing else resolves to its model. The model in use joins when no row names it: over
/// the vendors, else at `SHOWN_ROWS` (or last).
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
    let by_vendor = searched(&rows);
    if by_vendor {
        one_run_per_vendor(&mut rows);
    }
    if let Some(value) = current.filter(|v| !rows.iter().any(|r| r.names(v))) {
        let efforts = if value.starts_with("claude-") { CLAUDE_EFFORTS.map(str::to_string).to_vec() } else { Vec::new() };
        let row = ModelRow {
            value: value.to_string(),
            label: unlisted_name(value),
            vendor: None,
            description: Some(CUSTOM.into()),
            efforts,
            ids: vec![value.to_string()],
            resolved: None,
            fast_description: None,
            custom: true,
        };
        rows.insert(if by_vendor { 0 } else { SHOWN_ROWS.min(rows.len()) }, row);
    }
    rows
}

/// Brings each vendor's rows together, the vendors in the order they first come.
fn one_run_per_vendor(rows: &mut [ModelRow]) {
    let mut vendors: Vec<Option<String>> = Vec::new();
    for row in rows.iter() {
        if !vendors.contains(&row.vendor) {
            vendors.push(row.vendor.clone());
        }
    }
    rows.sort_by_key(|r| vendors.iter().position(|v| *v == r.vendor));
}

/// Whether the panel draws `rows` by vendor under a search line: a CLI that serves many vendors lists too many to number.
pub fn searched(rows: &[ModelRow]) -> bool {
    rows.iter().any(|r| r.vendor.is_some())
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

/// Rows shown before "More models": `SHOWN_ROWS`, one more when the custom row sits among them, all once opened or under a
/// search line.
pub fn visible_count(rows: &[ModelRow], more: bool) -> usize {
    if more || searched(rows) {
        return rows.len();
    }
    let custom_shown = rows.iter().position(|r| r.custom).is_some_and(|at| at <= SHOWN_ROWS);
    rows.len().min(SHOWN_ROWS + usize::from(custom_shown))
}
