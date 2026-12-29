//! Who runs a session's open turn. The service is not alone on its database: editors, `opencode run` and `--standalone`
//! each run a private server on it, and a prompt sent beside one of their turns runs at once and breaks it.

use crate::service_driver::Holder;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Whose {
    Nobody,
    Service,
    Other(Holder),
}

/// Who runs the turn that began at `open` (`time.busy` of a session that is not idle). `active`: the service lists the
/// session as running. `holders`: the programs but the service that have the database open.
pub fn whose(open: Option<i64>, active: bool, holders: &[Holder]) -> Whose {
    let Some(began) = open else { return Whose::Nobody };
    if active {
        return Whose::Service;
    }
    // One started later cannot run it. Of several the newest is likeliest, as an editor's server stays open all day.
    let runner = holders.iter().filter(|h| h.started_ms <= began).max_by_key(|h| h.started_ms);
    runner.map_or(Whose::Nobody, |h| Whose::Other(h.clone()))
}

/// Why nothing is sent while `holder` runs the session's turn.
pub fn refusal(holder: &Holder) -> String {
    let Holder { pid, name, .. } = holder;
    format!("OpenCode is working on this session in another program ({name}, pid {pid}). Send again when it has finished.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holder(pid: i32, started_ms: i64) -> Holder {
        Holder { pid, started_ms, name: "opencode acp".into() }
    }

    #[test]
    fn an_open_turn_is_the_services_when_it_lists_it_and_else_the_program_that_was_there_first() {
        let holders = [holder(1, 50), holder(2, 90), holder(3, 101)];
        assert_eq!(whose(None, true, &holders), Whose::Nobody, "no turn is open");
        assert_eq!(whose(Some(100), true, &holders), Whose::Service);
        assert_eq!(whose(Some(100), false, &holders), Whose::Other(holder(2, 90)), "3 started after the turn");
        assert_eq!(whose(Some(90), false, &holders), Whose::Other(holder(2, 90)), "in the same millisecond");
        assert_eq!(whose(Some(49), false, &holders), Whose::Nobody, "its program was killed");
        assert_eq!(whose(Some(100), false, &[]), Whose::Nobody);
    }

    #[test]
    fn a_refusal_names_the_program() {
        assert_eq!(
            refusal(&holder(4242, 1)),
            "OpenCode is working on this session in another program (opencode acp, pid 4242). Send again when it has finished."
        );
    }
}
