use ccm_domain::{
    Command, Event,
    backend::wire::{Operation, Welcome},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
enum Doc {
    Meta,
    Composer,
    Settings,
}

#[derive(Default)]
pub(super) struct Documents {
    pending: BTreeMap<u64, Doc>,
    revision: u64,
}

impl Documents {
    pub(super) fn sent(&mut self, id: u64, cmd: &Command) {
        let doc = match cmd {
            Command::Meta(_) => Doc::Meta,
            Command::Composer(_) => Doc::Composer,
            Command::SaveSettings(_) | Command::SaveDevice(_) | Command::SaveSessions(_) => Doc::Settings,
            _ => return,
        };
        self.pending.insert(id, doc);
    }

    pub(super) fn failed(&mut self, id: u64) -> &'static str {
        match self.pending.remove(&id) {
            Some(Doc::Meta) => "meta",
            Some(Doc::Composer) => "composer",
            Some(Doc::Settings) => "save settings",
            None => "daemon",
        }
    }

    // A committed document includes all earlier peer edits. Hold the optimistic value until its own reply arrives.
    pub(super) fn accept(&mut self, w: &Welcome, op: Option<&Operation>, event: &Event) -> bool {
        let doc = match event {
            Event::Meta { .. } => Doc::Meta,
            Event::Composer { .. } => Doc::Composer,
            Event::Settings(_) => Doc::Settings,
            _ => return true,
        };
        if let Some(op) = op {
            if op.daemon_epoch != w.daemon_epoch || op.rev <= self.revision {
                return false;
            }
            self.revision = op.rev;
            if op.origin_client == w.client_id && self.pending.get(&op.op_id) == Some(&doc) {
                self.pending.remove(&op.op_id);
                return true;
            }
        }
        !self.pending.values().any(|d| *d == doc)
    }
}
