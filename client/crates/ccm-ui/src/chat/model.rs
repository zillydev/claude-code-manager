//! The model chip and the ⌥P panel's words: one row per model, the session's model's efforts on one strip, Claude's
//! ultracode where its CLI offers it. The chip names what answers next by the model's resolved name: the host's
//! settings, else the pick a send replays (the session's, else what its file says it last ran on, else the provider's
//! default, `ComposerDoc::pick_for`), at the picked level, else the level the model runs at unpicked (Codex's). The
//! rows are in `rows`, the panel's keys in `menu`, what a change writes and sends in `apply`, the file's pick in `ran`.

mod apply;
mod menu;
mod ran;
mod rows;

use ccm_domain::Provider;
pub use ccm_domain::backend::chat::EFFORTS;
use ccm_domain::backend::chat::{Applied, ChatInfo, ModelChoice, split_unlisted};
use ccm_domain::backend::composer::Pick;
use ccm_domain::details::{model_name, short_model};

pub use apply::{Change, Live, live, saved};
pub use menu::{Menu, MenuAction, menu_key, reduce};
pub use ran::ran;
pub use rows::{ModelRow, current_row, menu_rows, visible_count};

/// The glyph each of `EFFORTS` draws with.
const GLYPHS: [&str; EFFORTS.len()] = ["◌", "○", "◐", "●", "◉", "◈", "❖", "∞"];
/// Rows the panel shows before "More models".
pub const SHOWN_ROWS: usize = 5;
/// Claude's row for whatever model the CLI runs a session on unpicked.
pub const DEFAULT_ID: &str = "default";
/// The chip before anything names a model.
const DEFAULT_MODEL: &str = "Default model";

/// `effort`'s glyph; a level outside `EFFORTS` draws none.
pub fn effort_glyph(effort: &str) -> Option<&'static str> {
    EFFORTS.iter().position(|e| *e == effort).map(|at| GLYPHS[at])
}

/// What answers next, part by part: the host's settings, else the pick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Claude's ultracode; `None` where it is not offered.
    pub ultracode: Option<bool>,
    /// Codex's Fast (`priority`) service tier; `None` where it is not offered.
    pub fast: Option<bool>,
    /// What the CLI runs a session on unpicked (`ChatInfo::default_model`): the chip names it when `model` is none.
    pub default_model: Option<String>,
    /// The level the model runs at unpicked (`ModelChoice::default_effort`): shown chosen when `effort` is none.
    pub default_effort: Option<String>,
}

impl Shown {
    /// An Agy id stored with its level (`gemini-4-neon-high`, from before levels collapsed) as its base model at that
    /// effort, unless `models` lists it as it is.
    pub fn normalized(self, provider: Provider, models: &[ModelChoice]) -> Shown {
        let Some(model) = self.model.as_deref().filter(|_| provider == Provider::Agy) else { return self };
        let (base, level) = split_unlisted(models, model);
        let Some(level) = level else { return self };
        let base = base.to_owned();
        Shown { model: Some(base), effort: self.effort.or_else(|| Some(level.to_owned())), ..self }
    }

    /// These parts with `default_effort` and Codex Fast availability taken from the model they run on (or the CLI's
    /// default), as `models` lists it.
    pub fn with_model_defaults(self, provider: Provider, models: &[ModelChoice]) -> Shown {
        let id = self.model.as_deref().filter(|m| *m != DEFAULT_ID).or(self.default_model.as_deref());
        let listed = id.and_then(|id| models.iter().find(|m| names(m, id)));
        let fast = if provider == Provider::Codex {
            match listed {
                Some(m) if m.fast_description.is_some() => Some(self.fast.or(m.default_fast).unwrap_or(false)),
                Some(_) => None,
                None => self.fast,
            }
        } else {
            None
        };
        Shown { default_effort: listed.and_then(|m| m.default_effort.clone()), fast, ..self }
    }

    /// The level that answers next: the picked or applied one, else the model's own default.
    pub fn level(&self) -> Option<&str> {
        self.effort.as_deref().or(self.default_effort.as_deref())
    }
}

/// `applied`: the host's last `Settings`, when a host runs. Ultracode is Claude's and Fast is Codex's: once the host
/// has said what answers, its word; before that the pick's.
pub fn shown(provider: Provider, applied: Option<&Applied>, pick: Option<&Pick>) -> Shown {
    let Applied { model, effort, ultracode, fast, .. } = applied.cloned().unwrap_or_default();
    let said = model.is_some() || ultracode.is_some();
    let ultracode = match provider {
        Provider::Agy | Provider::Codex => None,
        Provider::Claude if said => ultracode,
        Provider::Claude => Some(pick.and_then(|p| p.ultracode).unwrap_or(false)),
    };
    let fast = match provider {
        Provider::Codex => fast.or_else(|| pick.and_then(|p| p.fast)),
        Provider::Claude | Provider::Agy => None,
    };
    Shown {
        model: model.or_else(|| pick.and_then(|p| p.model.clone())),
        effort: effort.or_else(|| pick.and_then(|p| p.effort.clone())),
        ultracode,
        fast,
        ..Shown::default()
    }
}

/// A change the host has not answered yet (`SessionChat::chosen`), part by part as `live` made it.
pub fn chosen(pick: &Pick) -> Shown {
    Shown { model: pick.model.clone(), effort: pick.effort.clone(), ultracode: pick.ultracode, fast: pick.fast, ..Shown::default() }
}

/// Whether the host's `applied` settings carry `pick`, a change it was told: a reply to an earlier change (a quick
/// second step, ultracode flipped back) differs in a part both name, and leaves the change showing.
pub fn answers(pick: &Pick, applied: &Applied, models: &[ModelChoice]) -> bool {
    // An alias only the list ties to the id the host reports (`opus`, `claude-opus-5-5`): unlisted, it agrees.
    let model = match (pick.model.as_deref(), applied.model.as_deref()) {
        (Some(want), Some(said)) => models.iter().find(|m| m.id != DEFAULT_ID && names(m, want)).is_none_or(|m| names(m, said)),
        _ => true,
    };
    model
        && agree(pick.effort.as_deref(), applied.effort.as_deref())
        && agree(pick.ultracode, applied.ultracode)
        && agree(pick.fast, applied.fast)
}

/// A part only one side names agrees.
fn agree<T: PartialEq>(want: Option<T>, said: Option<T>) -> bool {
    want.zip(said).is_none_or(|(want, said)| want == said)
}

/// Whether `value` names `m`: its id, its label, the model it resolves to, or the same model without the `claude-`
/// prefix and date.
fn names(m: &ModelChoice, value: &str) -> bool {
    m.id == value || m.label == value || m.resolved.as_deref() == Some(value) || short_model(&m.id) == short_model(value)
}

/// `id` as people name it: a listed model's resolved name (`opus` → `Opus 5.5`), else its label (Agy's), else the id
/// read as a name; a bare alias no list resolves is never guessed at (`opus` → `Opus`).
pub fn model_title(models: &[ModelChoice], id: &str) -> String {
    match models.iter().find(|m| names(m, id)) {
        Some(ModelChoice { resolved: Some(resolved), .. }) => model_name(resolved),
        Some(m) if m.id != DEFAULT_ID => m.label.clone(),
        _ => unlisted_name(id),
    }
}

/// An id no list names: `model_name`'s reading, a bare alias capitalised, `default` as the CLI's default.
fn unlisted_name(id: &str) -> String {
    if id == DEFAULT_ID {
        return DEFAULT_MODEL.into();
    }
    let name = model_name(id);
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if name == id && id.bytes().all(|b| b.is_ascii_lowercase()) => first.to_uppercase().chain(chars).collect(),
        _ => name,
    }
}

/// The model `s` runs on, named: the picked or applied one, else the CLI's default; `Default model` only when nothing
/// names one.
pub fn shown_name(models: &[ModelChoice], s: &Shown) -> String {
    let named = s.model.as_deref().filter(|m| *m != DEFAULT_ID).or(s.default_model.as_deref());
    match named {
        Some(id) => model_title(models, id),
        None => models.iter().find(|m| m.id == DEFAULT_ID).and_then(|m| m.resolved.as_deref()).map_or(DEFAULT_MODEL.into(), model_name),
    }
}

/// The chip's words beside its provider glyph: `Opus 5.5 · high`, `Opus 5.5 · high · ultracode`, `Gemini 4 Neon ·
/// low`, `GPT-6.3-Astra · medium · fast`; the model alone in a narrow pane.
pub fn chip_text(models: &[ModelChoice], s: &Shown, narrow: bool) -> String {
    let name = shown_name(models, s);
    if narrow {
        return name;
    }
    let ultracode = (s.ultracode == Some(true)).then(|| ULTRACODE_CHIP.to_owned());
    let fast = (s.fast == Some(true)).then(|| FAST_CHIP.to_owned());
    std::iter::once(name).chain(s.level().map(str::to_owned)).chain(ultracode).chain(fast).collect::<Vec<_>>().join(" · ")
}

/// What a session of `provider` would start on, from its saved default `pick` and the CLI's `info`: the footer's words.
pub fn default_text(provider: Provider, pick: Option<&Pick>, info: Option<&ChatInfo>) -> String {
    let models = info.map(|i| i.models.as_slice()).unwrap_or_default();
    let default_model = info.and_then(|i| i.default_model.clone());
    let s = Shown { default_model, ..shown(provider, None, pick) }.normalized(provider, models).with_model_defaults(provider, models);
    chip_text(models, &s, false)
}

pub const CHIP_TOOLTIP: &str = "Model and effort (⌥P)";
/// The chip's accessible name.
pub const CHIP_NAME: &str = "Model and effort";

/// `level` as a model with `levels` takes it: itself when listed (one outside `EFFORTS` included), else the highest it
/// supports at or below it.
pub fn fit(levels: &[String], level: Option<&str>) -> Option<String> {
    if let Some(listed) = levels.iter().find(|l| Some(l.as_str()) == level) {
        return Some(listed.clone());
    }
    let rank = EFFORTS.iter().position(|e| Some(*e) == level)?;
    EFFORTS[..=rank].iter().rev().find(|e| levels.iter().any(|l| l == *e)).map(|e| (*e).to_string())
}

/// ← (`up` false) or → through `levels` from `current`: none starts at medium (or the first), the ends hold, and an
/// effort the model lacks steps to its nearest one that way.
pub fn step_level(levels: &[String], current: Option<&str>, up: bool) -> Option<String> {
    let Some(cur) = current else {
        return levels.iter().find(|l| *l == "medium").or(levels.first()).cloned();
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

/// `/model` and `/effort` typed whole open the panel instead of going to the CLI.
pub fn model_command(text: &str) -> bool {
    matches!(text.trim(), "/model" | "/effort")
}

/// The strip's words for a model with no levels.
pub fn no_effort_line(label: &str) -> String {
    format!("{label} has no effort setting")
}

/// One level's words on the strip: `◐ medium`.
pub const EFFORT: &str = "Effort";
pub const ULTRACODE: &str = "Ultracode";
pub const ULTRACODE_ABOUT: &str = "Dynamic workflows on every task";
const ULTRACODE_CHIP: &str = "ultracode";
pub const FAST: &str = "Fast";
pub const FAST_ABOUT: &str = "2x speed, increased usage";
const FAST_CHIP: &str = "fast";
pub const NEW_SESSIONS: &str = "New sessions:";
pub const SAVE_DEFAULT: &str = "Save as default";
pub const SAVE_DEFAULT_TOOLTIP: &str = "Start new sessions on this provider, model, effort and ultracode";
/// The start screen's tab key.
pub const TAB_HINT: &str = "Tab";

pub fn more_label(hidden: usize) -> String {
    format!("More models ({hidden})")
}

pub fn no_models_line(provider: Provider) -> String {
    format!("{} hasn't reported its models yet. Send a message, then try again.", provider.who())
}

#[cfg(test)]
mod tests;
