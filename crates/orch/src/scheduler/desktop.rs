//! The desktop's actions, answered in its own terms.
use super::*;
use ccm_core::real::{AutomationReply, AutomationRunner};
use ccm_domain::backend::automations::{AutomationAction, AutomationOutcome};

fn requested(action: AutomationAction) -> Result<Action, String> {
    let id = |s: &str| s.parse::<Uuid>().map_err(|_| format!("invalid id {s}"));
    Ok(match action {
        AutomationAction::Enable { automation } => Action::Enable {
            id: id(&automation)?,
        },
        AutomationAction::Pause { automation } => Action::Pause {
            id: id(&automation)?,
        },
        AutomationAction::Run { automation, slot } => Action::Run {
            id: id(&automation)?,
            slot,
        },
        AutomationAction::Cancel { run } => Action::Cancel { run_id: id(&run)? },
        AutomationAction::Open { .. } => {
            return Err("opening a run needs no scheduler".into());
        }
    })
}

fn outcome(response: Response) -> Result<AutomationOutcome, String> {
    match response {
        Response::Automation { value } => Ok(match (value["phase"].is_null(), &value["run_id"]) {
            (true, serde_json::Value::String(run)) => {
                AutomationOutcome::Started { run: run.clone() }
            }
            _ => AutomationOutcome::Done,
        }),
        Response::Error { message, .. } => Err(message),
        other => Err(format!("unexpected answer {other:?}")),
    }
}

impl Scheduler {
    pub(crate) fn runner(&self) -> AutomationRunner {
        let port = self.port();
        Box::new(
            move |action, reply: AutomationReply| match requested(action) {
                Ok(action) => {
                    port.action(action, Box::new(move |response| reply(outcome(response))))
                }
                Err(why) => reply(Err(why)),
            },
        )
    }
}
