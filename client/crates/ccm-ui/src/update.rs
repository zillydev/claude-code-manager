use ccm_domain::{MachineId, SessionId, SessionKey};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildIdentity {
    pub version: String,
    pub build: String,
    pub commit: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    Current,
    Ready {
        target: BuildIdentity,
        blocked_reason: Option<String>,
    },
    Restarting,
    Failed {
        target: BuildIdentity,
        reason: String,
    },
}

pub trait UpdateHost: Send + Sync {
    fn running(&self) -> Option<BuildIdentity>;
    fn poll(&self) -> UpdateState;
    fn force_poll(&self) -> UpdateState;
    fn dismiss_failure(&self);
    fn begin_restart(&self, relaunch_args: &[String]) -> Result<(), String>;
}

#[derive(Default)]
pub struct NoopUpdateHost;

impl UpdateHost for NoopUpdateHost {
    fn running(&self) -> Option<BuildIdentity> {
        None
    }
    fn poll(&self) -> UpdateState {
        UpdateState::Current
    }
    fn force_poll(&self) -> UpdateState {
        self.poll()
    }
    fn dismiss_failure(&self) {}
    fn begin_restart(&self, _: &[String]) -> Result<(), String> {
        Err("Restart requires an installed app bundle.".into())
    }
}

/// The flag a restarted app reads to reopen the session its window showed.
pub const RELAUNCH_SESSION: &str = "--relaunch-session";

/// The arguments that reopen `session` after a restart: a remote one as `<machine>:<id>`, since an id never holds `:`.
pub fn relaunch_args(session: &SessionKey) -> Vec<String> {
    let value = match &session.machine {
        MachineId::Local => session.id.to_string(),
        MachineId::Remote(machine) => format!("{machine}:{}", session.id),
    };
    vec![RELAUNCH_SESSION.to_owned(), value]
}

/// The session `args` ask to reopen; a malformed value reopens nothing.
pub fn relaunch_session(args: &[String]) -> Option<SessionKey> {
    let value = args.iter().position(|a| a == RELAUNCH_SESSION).and_then(|at| args.get(at + 1))?;
    let (machine, id) = match value.rsplit_once(':') {
        Some((machine, id)) if !machine.is_empty() => (MachineId::Remote(machine.to_owned()), id),
        _ => (MachineId::Local, value.as_str()),
    };
    Some(SessionKey { machine, id: SessionId::new(id).ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(machine: MachineId, id: &str) -> SessionKey {
        SessionKey { machine, id: SessionId::new(id).unwrap_or_else(|e| panic!("{e}")) }
    }

    #[test]
    fn relaunch_args_round_trip_local_and_remote_sessions() {
        for session in [key(MachineId::Local, "abc-123"), key(MachineId::Remote("host:22".into()), "r_1")] {
            let mut args = vec!["--other".to_owned()];
            args.extend(relaunch_args(&session));
            assert_eq!(relaunch_session(&args), Some(session));
        }
    }

    #[test]
    fn a_malformed_relaunch_session_reopens_nothing() {
        let args = |list: &[&str]| list.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        let bad: [&[&str]; 5] = [
            &[RELAUNCH_SESSION],
            &[RELAUNCH_SESSION, "a/b"],
            &[RELAUNCH_SESSION, "m:"],
            &[RELAUNCH_SESSION, ":x"],
            &["--relaunch-sessions", "x"],
        ];
        for bad in bad {
            assert_eq!(relaunch_session(&args(bad)), None, "{bad:?}");
        }
    }
}
