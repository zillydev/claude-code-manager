//! Effort levels and Antigravity's leveled model ids: agy lists one id per model and thinking level
//! (`gemini-4-neon-high`, "Gemini 4 Neon (High)"), which the client shows as one model whose levels are its efforts.

use super::ModelChoice;

/// Effort levels, lowest first: Claude's `effort`, agy's `thought_level` and Codex's `effort` alike. Claude takes
/// `CLAUDE_EFFORTS`; agy's `minimal` sits below `low`; only Codex lists `ultra` and `persistent`.
pub const EFFORTS: [&str; 8] = ["minimal", "low", "medium", "high", "xhigh", "max", "ultra", "persistent"];

/// The levels Claude's `--effort` and `effortLevel` take.
pub const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The thinking levels agy's leveled model ids end in.
const AGY_LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// `gemini-4-neon-high` → (`gemini-4-neon`, `high`); an id with no agy level after its last `-` is itself with none.
pub fn split_level(id: &str) -> (&str, Option<&'static str>) {
    for level in AGY_LEVELS {
        if let Some(base) = id.strip_suffix(level).and_then(|m| m.strip_suffix('-'))
            && !base.is_empty()
        {
            return (base, Some(level));
        }
    }
    (id, None)
}

/// `id` as a row of `models` names it: a listed id as it is, else `split_level`'s base and level, so a leveled id
/// stored before its levels collapsed (`gemini-4-neon-high`) reads as `gemini-4-neon` at `high`.
pub fn split_unlisted<'a>(models: &[ModelChoice], id: &'a str) -> (&'a str, Option<&'static str>) {
    if models.iter().any(|m| m.id == id) { (id, None) } else { split_level(id) }
}

/// One choice per model: every `<base>-<level>` labelled `<Name> (<Level>)` joins `{base, Name}` with its levels in
/// `EFFORTS` order, where the base first appeared; any other choice is kept as it is. Idempotent.
pub fn collapse_levels(models: Vec<ModelChoice>) -> Vec<ModelChoice> {
    let mut rows: Vec<ModelChoice> = Vec::with_capacity(models.len());
    for model in models {
        let Some((base, level, name)) = leveled(&model) else {
            rows.push(model);
            continue;
        };
        match rows.iter_mut().find(|row| row.id == base) {
            Some(row) if row.efforts.iter().any(|e| e == level) => {}
            Some(row) => row.efforts.push(level.to_owned()),
            None => rows.push(ModelChoice {
                id: base.to_owned(),
                label: name.to_owned(),
                efforts: vec![level.to_owned()],
                description: model.description.clone(),
                resolved: None,
                default_effort: None,
                fast_description: None,
                default_fast: None,
            }),
        }
    }
    for row in &mut rows {
        row.efforts.sort_by_key(|e| EFFORTS.iter().position(|l| l == e));
    }
    rows
}

/// A choice whose id ends in a level its label names too: (base, level, name).
fn leveled(model: &ModelChoice) -> Option<(&str, &'static str, &str)> {
    let (base, level) = split_level(&model.id);
    let level = level?;
    let (name, said) = model.label.strip_suffix(')')?.rsplit_once(" (")?;
    let name = name.trim();
    (said.eq_ignore_ascii_case(level) && !name.is_empty()).then_some((base, level, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(id: &str, label: &str) -> ModelChoice {
        ModelChoice {
            id: id.into(),
            label: label.into(),
            efforts: Vec::new(),
            description: None,
            resolved: None,
            default_effort: None,
            fast_description: None,
            default_fast: None,
        }
    }

    fn row(id: &str, label: &str, efforts: &[&str]) -> ModelChoice {
        ModelChoice { efforts: efforts.iter().map(|e| (*e).to_owned()).collect(), ..choice(id, label) }
    }

    /// `agy models` on agy 1.5.27, as `<id>\t<label>` lines.
    const AGY_MODELS: &str = "gemini-4-neon-high\tGemini 4 Neon (High)
gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)
gemini-4-neon-medium\tGemini 4 Neon (Medium)
gemini-4-neon-low\tGemini 4 Neon (Low)
gemini-4-carbon-medium\tGemini 4 Carbon (Medium)
gemini-4-carbon-high\tGemini 4 Carbon (High)
gemini-4-carbon-low\tGemini 4 Carbon (Low)
gemini-helium-high\tGemini Helium (High)
gemini-helium-minimal\tGemini Helium (Minimal)
gemini-helium-low\tGemini Helium (Low)
gemini-pro-orchestrator-neon\tOrchestrator (Neon)
gemini-pro-orchestrator\tOrchestrator (Carbon)
claude-opus-5-5-low\tClaude Opus 5.5 (Low)
claude-opus-5-5-medium\tClaude Opus 5.5 (Medium)
claude-opus-5-5-high\tClaude Opus 5.5 (High)";

    fn agy_models() -> Vec<ModelChoice> {
        AGY_MODELS.lines().filter_map(|l| l.split_once('\t')).map(|(id, label)| choice(id, label)).collect()
    }

    #[test]
    fn levels_split_off_the_last_dash_only() {
        assert_eq!(split_level("gemini-helium-minimal"), ("gemini-helium", Some("minimal")));
        assert_eq!(split_level("gemini-4-neon-high"), ("gemini-4-neon", Some("high")));
        assert_eq!(split_level("gemini-4-neon-xhigh"), ("gemini-4-neon", Some("xhigh")));
        assert_eq!(split_level("claude-opus-5-max"), ("claude-opus-5", Some("max")));
        assert_eq!(split_level("gemini-pro-orchestrator-neon"), ("gemini-pro-orchestrator-neon", None));
        assert_eq!(split_level("high"), ("high", None));
        assert_eq!(split_level("-high"), ("-high", None));
    }

    #[test]
    fn an_agy_id_ending_in_ultra_is_a_model_of_its_own() {
        assert_eq!(split_level("gemini-x-ultra"), ("gemini-x-ultra", None));
        assert_eq!(split_unlisted(&[], "gemini-x-ultra"), ("gemini-x-ultra", None));
    }

    #[test]
    fn a_listed_id_is_never_split() {
        let models = [row("odd-high", "Odd high", &[]), row("gemini-4-neon", "Gemini 4 Neon", &["high"])];
        assert_eq!(split_unlisted(&models, "odd-high"), ("odd-high", None));
        assert_eq!(split_unlisted(&models, "gemini-4-neon-high"), ("gemini-4-neon", Some("high")));
        assert_eq!(split_unlisted(&models, "gemini-4-neon"), ("gemini-4-neon", None));
    }

    #[test]
    fn agys_leveled_ids_collapse_into_one_row_per_model() {
        let rows = collapse_levels(agy_models());
        assert_eq!(
            rows,
            [
                row("gemini-4-neon", "Gemini 4 Neon", &["low", "medium", "high", "xhigh"]),
                row("gemini-4-carbon", "Gemini 4 Carbon", &["low", "medium", "high"]),
                row("gemini-helium", "Gemini Helium", &["minimal", "low", "high"]),
                row("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", &[]),
                row("gemini-pro-orchestrator", "Orchestrator (Carbon)", &[]),
                row("claude-opus-5-5", "Claude Opus 5.5", &["low", "medium", "high"]),
            ]
        );
        assert_eq!(collapse_levels(rows.clone()), rows, "idempotent");
    }

    #[test]
    fn a_level_its_label_does_not_name_stays_a_model() {
        let kept = vec![choice("tiny-high", "Tiny High"), choice("odd-low", "Odd (High)"), choice("bare-max", "bare-max")];
        assert_eq!(collapse_levels(kept.clone()), kept);
    }

    #[test]
    fn a_row_keeps_the_first_description() {
        let described = |id: &str, label: &str, d: &str| ModelChoice { description: Some(d.into()), ..choice(id, label) };
        let rows = collapse_levels(vec![described("m-high", "M (High)", "first"), described("m-low", "M (Low)", "second")]);
        assert_eq!(rows, [ModelChoice { description: Some("first".into()), ..row("m", "M", &["low", "high"]) }]);
    }
}
