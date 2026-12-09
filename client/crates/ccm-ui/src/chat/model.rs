//! The model chip and the ⌥P menu's rows (`lib/model.ts`, `ModelChip.tsx`): Claude picks a model, its effort and
//! ultracode (when the CLI offers it), Agy a model and its mode (the modes its CLI reports). The chip names what
//! answers next: the host's settings, else the pick a send replays (the session's, else the provider's default,
//! `ComposerDoc::pick_for`). The menu's keys and what a pick sends are in `menu`.

mod menu;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, ChatInfo, ModelChoice};
use ccm_domain::backend::composer::Pick;
use ccm_domain::details::short_model;

pub use menu::{Choice, Menu, MenuAction, Part, Scope, choice, commands, default_pick, menu_key, pick_of, reduce};

/// Claude's effort levels, lowest first, and the glyph each draws with.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const GLYPHS: [&str; 5] = ["○", "◐", "●", "◉", "◈"];
/// Rows the menu shows before "More models".
pub const SHOWN_ROWS: usize = 5;
/// Never saved as a default: it can use far more tokens and time.
pub const MAX: &str = "max";

/// Claude's permission modes and what the menu calls them.
pub const CLAUDE_MODES: [(&str, &str); 4] = [
    ("default", "Ask before edits"),
    ("acceptEdits", "Accept edits"),
    ("plan", "Plan first"),
    ("bypassPermissions", "Skip permission prompts"),
];

pub fn effort_glyph(effort: &str) -> Option<&'static str> {
    EFFORTS.iter().position(|e| *e == effort).map(|at| GLYPHS[at])
}

/// What the strip under the rows sets: Claude's effort, Agy's mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strip {
    Effort,
    Mode,
}

pub fn strip(provider: Provider) -> Strip {
    match provider {
        Provider::Claude => Strip::Effort,
        Provider::Agy => Strip::Mode,
    }
}

/// A session's modes: Claude's own list, else what the CLI reported.
pub fn modes(provider: Provider, info: Option<&ChatInfo>) -> Vec<String> {
    match provider {
        Provider::Claude => CLAUDE_MODES.iter().map(|(m, _)| (*m).to_string()).collect(),
        Provider::Agy => info.map(|i| i.modes.clone()).unwrap_or_default(),
    }
}

/// `acceptEdits` → `Accept edits` (Claude's names), `accept-edits` → `Accept edits`.
pub fn mode_label(mode: &str) -> String {
    if let Some((_, label)) = CLAUDE_MODES.iter().find(|(m, _)| *m == mode) {
        return (*label).to_string();
    }
    let words = mode.replace(['-', '_'], " ");
    let mut chars = words.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// What answers next, part by part: the host's settings, else the pick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    /// Claude's ultracode; `None` where it is not offered.
    pub ultracode: Option<bool>,
    /// What the CLI runs a session on unpicked (`ChatInfo::default_model`): the chip names it when `model` is none,
    /// while the menu still ticks its default row.
    pub default_model: Option<String>,
}

impl Shown {
    pub fn level(&self, strip: Strip) -> Option<&str> {
        match strip {
            Strip::Effort => self.effort.as_deref(),
            Strip::Mode => self.mode.as_deref(),
        }
    }
}

/// `applied`: the host's last `Settings`, when a host runs. Ultracode is Claude's: once the host has said what answers,
/// its word (none: the CLI does not offer it); before that the pick's, off unless picked.
pub fn shown(provider: Provider, applied: Option<&Applied>, pick: Option<&Pick>) -> Shown {
    let Applied { model, effort, mode, ultracode } = applied.cloned().unwrap_or_default();
    let said = model.is_some() || ultracode.is_some();
    let ultracode = match provider {
        Provider::Agy => None,
        Provider::Claude if said => ultracode,
        Provider::Claude => Some(pick.and_then(|p| p.ultracode).unwrap_or(false)),
    };
    Shown {
        model: model.or_else(|| pick.and_then(|p| p.model.clone())),
        effort: effort.or_else(|| pick.and_then(|p| p.effort.clone())),
        mode: mode.or_else(|| pick.and_then(|p| p.mode.clone())),
        ultracode,
        default_model: None,
    }
}

/// The chip: `opus-5-5 · medium`, `opus-5-5 · high · ultracode`, `gemini-3-flash · Plan first`; the model alone in a
/// narrow pane; the CLI's default model when nothing picks one, and `Default model` only before the CLI ever said it.
pub fn chip_text(provider: Provider, s: &Shown, narrow: bool) -> String {
    let Some(model) = s.model.as_deref().or(s.default_model.as_deref()) else { return "Default model".into() };
    if narrow {
        return short_model(model);
    }
    let rest = match strip(provider) {
        Strip::Effort => vec![s.effort.clone(), (s.ultracode == Some(true)).then(|| ULTRACODE_CHIP.to_string())],
        Strip::Mode => vec![s.mode.as_deref().filter(|m| *m != "default").map(mode_label)],
    };
    std::iter::once(short_model(model)).chain(rest.into_iter().flatten()).collect::<Vec<_>>().join(" · ")
}

pub fn chip_tooltip(provider: Provider) -> &'static str {
    match strip(provider) {
        Strip::Effort => "Model and effort (⌥P)",
        Strip::Mode => "Model and mode (⌥P)",
    }
}

/// The chip's accessible name: what its menu sets for `provider`.
pub fn chip_name(provider: Provider) -> &'static str {
    match strip(provider) {
        Strip::Effort => "Model and effort",
        Strip::Mode => "Model and mode",
    }
}

const CUSTOM: &str = "Custom model";

/// A row of the menu: a model the CLI listed, or the one in use that it did not (`custom`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRow {
    pub value: String,
    pub label: String,
    /// What it is for, beside its name; a model the CLI did not list is `Custom model`.
    pub description: Option<String>,
    /// Claude's effort levels for the model, lowest first.
    pub efforts: Vec<String>,
    pub custom: bool,
}

/// Whether `value` names `m`: its id, its label, or the same model without the `claude-` prefix and date.
fn names(m: &ModelChoice, value: &str) -> bool {
    m.id == value || m.label == value || short_model(&m.id) == short_model(value)
}

/// The listed models, with the model in use added at `SHOWN_ROWS` (or last) when none of them names it.
pub fn menu_rows(models: &[ModelChoice], current: Option<&str>) -> Vec<ModelRow> {
    let mut rows: Vec<ModelRow> = models
        .iter()
        .map(|m| ModelRow {
            value: m.id.clone(),
            label: m.label.clone(),
            description: m.description.clone(),
            efforts: m.efforts.clone(),
            custom: false,
        })
        .collect();
    if let Some(value) = current.filter(|v| !models.iter().any(|m| names(m, v))) {
        let efforts = if value.starts_with("claude-") { EFFORTS.map(str::to_string).to_vec() } else { Vec::new() };
        let row = ModelRow { value: value.to_string(), label: short_model(value), description: Some(CUSTOM.into()), efforts, custom: true };
        rows.insert(SHOWN_ROWS.min(rows.len()), row);
    }
    rows
}

/// The row ticked as the session's: the one `current` names, else the CLI's `default` row.
pub fn current_row(rows: &[ModelRow], models: &[ModelChoice], current: Option<&str>) -> Option<usize> {
    let named = |v: &str| {
        rows.iter()
            .position(|r| r.value == v)
            .or_else(|| models.iter().find(|m| names(m, v)).and_then(|m| rows.iter().position(|r| r.value == m.id)))
    };
    current.and_then(named).or_else(|| rows.iter().position(|r| r.value == "default"))
}

/// Rows shown before "More models": `SHOWN_ROWS`, one more when the custom row sits among them, all once opened.
pub fn visible_count(rows: &[ModelRow], more: bool) -> usize {
    if more {
        return rows.len();
    }
    let custom_shown = rows.iter().position(|r| r.custom).is_some_and(|at| at <= SHOWN_ROWS);
    rows.len().min(SHOWN_ROWS + usize::from(custom_shown))
}

/// The strip's choices on a row: its efforts (Claude) or the session's modes (Agy).
pub fn levels<'a>(provider: Provider, row: &'a ModelRow, modes: &'a [String]) -> &'a [String] {
    match strip(provider) {
        Strip::Effort => &row.efforts,
        Strip::Mode => modes,
    }
}

/// `level` as a row takes it: an effort falls to the highest the row supports at or below it; a mode must be listed.
pub fn fit(strip: Strip, levels: &[String], level: Option<&str>) -> Option<String> {
    let level = level?;
    match strip {
        Strip::Mode => levels.iter().find(|l| *l == level).cloned(),
        Strip::Effort => {
            let rank = EFFORTS.iter().position(|e| *e == level)?;
            EFFORTS[..=rank].iter().rev().find(|e| levels.iter().any(|l| l == *e)).map(|e| (*e).to_string())
        }
    }
}

/// ← (`up` false) or → through a row's levels from `current`: none starts at medium (or the first), the ends hold, and
/// an effort the row lacks steps to its nearest one that way.
pub fn step_level(strip: Strip, levels: &[String], current: Option<&str>, up: bool) -> Option<String> {
    let Some(cur) = current else {
        let medium = levels.iter().find(|l| *l == "medium" && strip == Strip::Effort);
        return medium.or(levels.first()).cloned();
    };
    if levels.is_empty() {
        return Some(cur.to_string());
    }
    if let Some(at) = levels.iter().position(|l| l == cur) {
        let next = if up { (at + 1).min(levels.len() - 1) } else { at.saturating_sub(1) };
        return Some(levels[next].clone());
    }
    let rank = |l: &str| EFFORTS.iter().position(|e| *e == l);
    let Some(have) = rank(cur) else { return Some(cur.to_string()) };
    let toward = |l: &&String| rank(l).is_some_and(|r| if up { r > have } else { r < have });
    let found = if up { levels.iter().find(toward) } else { levels.iter().rev().find(toward) };
    Some(found.map_or(cur, String::as_str).to_string())
}

/// `/model` and `/effort` typed whole open the menu on that part instead of going to the CLI.
pub fn model_command(text: &str, provider: Provider) -> Option<Part> {
    match (text.trim(), provider) {
        ("/model", _) => Some(Part::Model),
        ("/effort", Provider::Claude) => Some(Part::Effort),
        _ => None,
    }
}

/// The strip under the rows for the highlighted row (`None`: nothing highlighted, or More).
pub fn strip_line(provider: Provider, row: Option<&ModelRow>, levels: &[String]) -> Option<String> {
    let (noun, none) = match strip(provider) {
        Strip::Effort => ("Effort", "has no effort setting"),
        Strip::Mode => ("Mode", "has no modes"),
    };
    match row {
        None => Some(format!("{noun}: highlight a model to see its levels")),
        Some(r) if levels.is_empty() => Some(format!("{} {none}", r.label)),
        Some(_) => None,
    }
}

/// One level's words on the strip: `◐ medium`, or a mode's name.
pub fn level_label(strip: Strip, level: &str) -> String {
    match (strip, effort_glyph(level)) {
        (Strip::Effort, Some(glyph)) => format!("{glyph} {level}"),
        (Strip::Effort, None) => level.to_string(),
        (Strip::Mode, _) => mode_label(level),
    }
}

/// On the strip when no level shows: the model's own default applies.
pub const ITS_DEFAULT: &str = "Its default";
pub const MAX_NOTE: &str = "Max can use far more tokens and time. It is never saved as a default, so it applies to this session only.";
pub const SESSION_BUTTON: &str = "This session only";
pub const ULTRACODE: &str = "Ultracode";
pub const ULTRACODE_ABOUT: &str = "Dynamic workflows on every task · this session only";
const ULTRACODE_CHIP: &str = "ultracode";
pub const SESSION_TOOLTIP: &str = "Use for this session only, without changing your default";

pub fn more_label(hidden: usize) -> String {
    format!("More models ({hidden})")
}

pub fn no_models_line(provider: Provider) -> String {
    format!("{} hasn't reported its models yet. Send a message, then try again.", provider.who())
}

pub fn running_line(provider: Provider) -> String {
    format!("{} is working: a change applies from its next step.", provider.who())
}

/// The menu's keys line, with the session-only button focused or not; `ultracode` while its toggle shows.
pub fn keys_line(provider: Provider, session_focused: bool, ultracode: bool) -> String {
    let noun = match strip(provider) {
        Strip::Effort => "effort",
        Strip::Mode => "mode",
    };
    let toggle = if ultracode { " · U ultracode" } else { "" };
    if session_focused {
        format!("A number or Enter switches this session only · Tab to go back{toggle} · Esc to cancel")
    } else {
        format!(
            "A number or Enter saves as your default for new sessions · Tab for this session only · ← / → {noun}{toggle} · Esc to cancel"
        )
    }
}

#[cfg(test)]
mod tests;
