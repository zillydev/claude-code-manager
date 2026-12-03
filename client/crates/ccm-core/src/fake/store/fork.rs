//! Fork in memory: the turns up to and including the cut, copied into a new file under fresh line uuids (a fork is a
//! new file; only a copy shares its parent's uuids), listed newest with its lineage naming the parent and the cut.

use std::collections::HashMap;

use ccm_domain::backend::transcript::Turn;
use ccm_domain::{LineageRefs, SessionId, SessionRow};

use super::{Store, header};

impl Store {
    /// Forks `from` at message `at_message`; the new session's row.
    pub(in crate::fake) fn fork(&mut self, from: &SessionId, at_message: &str) -> Result<SessionRow, String> {
        let parent = self.rows.iter().find(|r| r.id == *from).cloned().ok_or_else(|| format!("no session {from} is listed"))?;
        let turns = self.disk.turns(from);
        let cut = turns
            .iter()
            .position(|t| t.uuid == at_message || t.uuids.iter().any(|u| u == at_message))
            .ok_or_else(|| format!("{at_message} is not a message of {from}"))?;
        let session = SessionId::new(uuid::Uuid::new_v4().to_string()).map_err(|e| e.to_string())?;
        let mut fresh = HashMap::new();
        let copied: Vec<Turn> = turns[..=cut].iter().map(|t| reid(t, &mut fresh)).collect();
        let fork_boundary = copied.last().map(|t| t.fork_uuid.clone().unwrap_or_else(|| t.uuid.clone()));
        let newest = self.rows.iter().map(|r| r.mtime_ms).max().unwrap_or(parent.mtime_ms);
        let row = SessionRow {
            id: session.clone(),
            file_path: parent.file_path.replace(from.as_str(), session.as_str()),
            mtime_ms: newest + 1,
            lineage: LineageRefs {
                forked_from: Some(from.clone()),
                forked_from_message: Some(at_message.to_owned()),
                fork_boundary,
                ..LineageRefs::default()
            },
            ..parent
        };
        let header = self
            .headers
            .get(from)
            .map_or_else(|| header(&row), |h| ccm_domain::backend::Transcript { session: session.clone(), ..h.clone() });
        self.headers.insert(session.clone(), header);
        self.disk.seed(session, copied);
        self.rows.insert(0, row.clone());
        Ok(row)
    }
}

/// `turn` with every line uuid replaced by a fresh one, the same old uuid always by the same new one.
fn reid(turn: &Turn, fresh: &mut HashMap<String, String>) -> Turn {
    let mut new = |old: &str| fresh.entry(old.to_owned()).or_insert_with(|| uuid::Uuid::new_v4().to_string()).clone();
    let mut copy = turn.clone();
    copy.uuids = turn.uuids.iter().map(|u| new(u)).collect();
    copy.uuid = new(&turn.uuid);
    copy.fork_uuid = turn.fork_uuid.as_deref().map(&mut new);
    copy
}
