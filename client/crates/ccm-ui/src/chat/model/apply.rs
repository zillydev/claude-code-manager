//! What a change in the panel makes of the session at once: the pick stored under its key and what a running host is
//! told, and what ⌘↵ saves as the default for new sessions. Nothing is staged.

use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::composer::Pick;

use super::{ModelRow, Shown, fit, step_level};

/// A change to the session the panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// The model of row `n`, its effort kept as the model takes it.
    Model(usize),
    /// A level of the session's model.
    Effort(String),
    /// ← (`false`) or → through the session's model's levels.
    Step(bool),
    Ultracode,
    Fast,
}

/// A change made: the session's pick from now on, and the commands that tell a running host.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub pick: Pick,
    pub commands: Vec<ChatCommand>,
}

/// What `change` makes of the session `shown` describes, whose model is row `ticked` of `rows`; `None` when it changes
/// nothing. Claude turns ultracode off when the model or effort moves, so one that is on is sent again after them.
pub fn live(change: &Change, rows: &[ModelRow], ticked: Option<usize>, shown: &Shown, at_ms: i64) -> Option<Live> {
    let mut pick = saved(rows, ticked, shown, at_ms);
    let mut commands = Vec::new();
    let levels = || ticked.and_then(|t| rows.get(t)).map(|r| r.efforts.as_slice()).unwrap_or_default();
    match change {
        Change::Model(at) => {
            let row = rows.get(*at).filter(|_| ticked != Some(*at))?;
            pick.model = Some(row.value.clone());
            pick.effort = fit(&row.efforts, shown.effort.as_deref());
            if row.fast_description.is_none() {
                pick.fast = None;
            }
            commands.push(ChatCommand::SetModel { model: pick.model.clone() });
            commands.extend(pick.effort.clone().map(|effort| ChatCommand::SetEffort { effort: Some(effort) }));
        }
        Change::Effort(level) => {
            let level = level.clone();
            if !levels().contains(&level) || shown.level() == Some(level.as_str()) {
                return None;
            }
            pick.effort = Some(level.clone());
            commands.push(ChatCommand::SetEffort { effort: Some(level) });
        }
        Change::Step(up) => {
            let from = fit(levels(), shown.level());
            let to = step_level(levels(), from.as_deref(), *up).filter(|to| from.as_ref() != Some(to))?;
            pick.effort = Some(to.clone());
            commands.push(ChatCommand::SetEffort { effort: Some(to) });
        }
        Change::Ultracode => {
            let on = !shown.ultracode?;
            pick.ultracode = Some(on);
            return Some(Live { pick, commands: vec![ChatCommand::SetUltracode { on }] });
        }
        Change::Fast => {
            let on = !shown.fast?;
            pick.fast = Some(on);
            return Some(Live { pick, commands: vec![ChatCommand::SetFast { on }] });
        }
    }
    if shown.ultracode == Some(true) {
        commands.push(ChatCommand::SetUltracode { on: true });
    }
    Some(Live { pick, commands })
}

/// The session's choice as it shows, as a pick: its model as the ticked row names it (`opus`, not the
/// `claude-opus-5-5` the host reports), none while the CLI's default runs; ⌘↵ saves it, max and toggles included.
pub fn saved(rows: &[ModelRow], ticked: Option<usize>, shown: &Shown, at_ms: i64) -> Pick {
    let row = ticked.and_then(|t| rows.get(t));
    let model = shown.model.as_deref().map(|m| row.filter(|r| r.names(m)).map_or(m, |r| r.value.as_str()).to_owned());
    Pick { model, effort: shown.effort.clone(), ultracode: shown.ultracode, fast: shown.fast, at_ms }
}
