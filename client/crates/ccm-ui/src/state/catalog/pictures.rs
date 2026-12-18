//! The image files replies and composer drafts name, read app-wide: composer attachments (`Picture`) read live by
//! path, while transcript images (`TurnPicture`) key per `(session, turn, block, path)` so each turn keeps its own
//! archived snapshot and status (`Live`, `Archived`, `Snapshot`).

use std::collections::BTreeSet;
use std::sync::Arc;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{ImageSource, TurnImage, TurnImageKey};
use ccm_domain::{MachineId, SessionId};

use super::Data;

/// How many recent sessions keep their decoded turn-picture base64 payloads in catalog memory.
const TURN_PICTURE_SESSIONS: usize = 8;

/// An image file's read: asked for, its bytes, or why there are none (`not_found`, `too_large`). A read's `Arc` changes
/// only when its bytes do, so a view's decoded thumbnail keys on its identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    Asked,
    Read(Arc<ImageAttachment>),
    Missing(String),
}

/// A turn-scoped transcript image's read: asked for, its archived/live bytes, or why there are none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnPicture {
    Asked,
    Read(Arc<TurnImage>),
    Missing(String),
}

/// How a path already read is read again: shown as it was until the answer lands, or forgotten until then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
    Check,
    Afresh,
}

impl Data {
    /// An answer the path already holds changes nothing, so a check of an unchanged file redraws nothing.
    /// When a legacy remote daemon answers `Event::ImageRead` for a downgraded `ReadTurnImage`, any matching
    /// `TurnPicture::Asked` slots on that machine settle from it too.
    pub(super) fn picture(&mut self, machine: Option<MachineId>, path: String, read: Result<ImageAttachment, String>) {
        let legacy = machine.clone();
        let picture = read.as_ref().map_or_else(|e| Picture::Missing(e.clone()), |image| Picture::Read(Arc::new(image.clone())));
        let mut changed = false;
        if self.pictures.get(&machine).and_then(|m| m.get(&path)) != Some(&picture) {
            Arc::make_mut(&mut self.pictures).entry(machine).or_default().insert(path.clone(), picture);
            changed = true;
        }
        if let Some(id) = legacy
            && self.turn_pictures.get(&id).is_some_and(|m| m.iter().any(|(k, v)| k.path == path && *v == TurnPicture::Asked))
        {
            let turn_pic =
                read.map_or_else(TurnPicture::Missing, |image| TurnPicture::Read(Arc::new(TurnImage { image, source: ImageSource::Live })));
            let map = Arc::make_mut(&mut self.turn_pictures).entry(id).or_default();
            for (k, v) in map.iter_mut() {
                if k.path == path && *v == TurnPicture::Asked {
                    *v = turn_pic.clone();
                    changed = true;
                }
            }
        }
        if changed {
            self.versions.pictures += 1;
        }
    }

    /// Of `paths`, the ones to read now, all but those whose ask is unanswered; one never asked for is marked asked.
    pub(in crate::state) fn ask_pictures(&mut self, machine: Option<MachineId>, paths: BTreeSet<String>, again: Again) -> Vec<String> {
        let known = self.pictures.get(&machine);
        let asks: Vec<String> = paths.into_iter().filter(|p| known.and_then(|m| m.get(p)) != Some(&Picture::Asked)).collect();
        let marked: Vec<&String> = asks.iter().filter(|p| again == Again::Afresh || !known.is_some_and(|m| m.contains_key(*p))).collect();
        if !marked.is_empty() {
            let known = Arc::make_mut(&mut self.pictures).entry(machine).or_default();
            known.extend(marked.into_iter().map(|p| (p.clone(), Picture::Asked)));
            self.versions.pictures += 1;
        }
        asks
    }

    /// Stores a turn-scoped image answer on `machine`, bumping `versions.pictures` only when the entry changed.
    pub(super) fn turn_picture(&mut self, machine: MachineId, key: TurnImageKey, read: Result<TurnImage, String>) {
        let next = read.map_or_else(TurnPicture::Missing, |img| TurnPicture::Read(Arc::new(img)));
        if self.turn_pictures.get(&machine).and_then(|m| m.get(&key)) == Some(&next) {
            return;
        }
        let session = key.session.clone();
        Arc::make_mut(&mut self.turn_pictures).entry(machine.clone()).or_default().insert(key, next);
        self.touch_turn_picture_session(machine, session);
        self.versions.pictures += 1;
    }

    /// Of `keys`, the ones to request from `machine`, skipping any already in flight; unseen keys are marked `Asked`.
    pub(in crate::state) fn ask_turn_pictures(&mut self, machine: MachineId, keys: BTreeSet<TurnImageKey>) -> Vec<TurnImageKey> {
        let known = self.turn_pictures.get(&machine);
        let asks: Vec<TurnImageKey> = keys.into_iter().filter(|k| known.and_then(|m| m.get(k)) != Some(&TurnPicture::Asked)).collect();
        let unseen: Vec<TurnImageKey> = asks.iter().filter(|k| !known.is_some_and(|m| m.contains_key(*k))).cloned().collect();
        if !unseen.is_empty() {
            let mut sessions = BTreeSet::new();
            let map = Arc::make_mut(&mut self.turn_pictures).entry(machine.clone()).or_default();
            for key in unseen {
                sessions.insert(key.session.clone());
                map.insert(key, TurnPicture::Asked);
            }
            for session in sessions {
                self.touch_turn_picture_session(machine.clone(), session);
            }
            self.versions.pictures += 1;
        }
        asks
    }

    /// Moves cached turn pictures across a `SessionRekeyed`.
    pub(super) fn rekey_turn_pictures(&mut self, machine: &MachineId, from: &SessionId, to: &SessionId) {
        let has = self.turn_pictures.get(machine).is_some_and(|m| m.keys().any(|k| k.session == *from));
        if !has {
            return;
        }
        if let Some(map) = Arc::make_mut(&mut self.turn_pictures).get_mut(machine) {
            let moved: Vec<(TurnImageKey, TurnPicture)> =
                map.iter().filter(|(k, _)| k.session == *from).map(|(k, v)| (k.clone(), v.clone())).collect();
            for (old, val) in moved {
                map.remove(&old);
                let next = TurnImageKey { session: to.clone(), ..old };
                map.entry(next).or_insert(val);
            }
        }
        for (m, s) in &mut self.turn_picture_sessions {
            if m == machine && s == from {
                *s = to.clone();
            }
        }
        self.versions.pictures += 1;
    }

    /// Drops cached turn pictures for deleted sessions.
    pub(super) fn forget_turn_pictures(&mut self, machine: &MachineId, sessions: &[SessionId]) {
        if sessions.is_empty() {
            return;
        }
        let has = self.turn_pictures.get(machine).is_some_and(|m| m.keys().any(|k| sessions.contains(&k.session)));
        if !has {
            return;
        }
        if let Some(map) = Arc::make_mut(&mut self.turn_pictures).get_mut(machine) {
            map.retain(|k, _| !sessions.contains(&k.session));
        }
        self.turn_picture_sessions.retain(|(m, s)| m != machine || !sessions.contains(s));
        self.versions.pictures += 1;
    }

    fn touch_turn_picture_session(&mut self, machine: MachineId, session: SessionId) {
        let entry = (machine, session);
        if let Some(at) = self.turn_picture_sessions.iter().position(|e| e == &entry) {
            self.turn_picture_sessions.remove(at);
        }
        self.turn_picture_sessions.push_back(entry);
        while self.turn_picture_sessions.len() > TURN_PICTURE_SESSIONS {
            if let Some((evict_machine, evict_session)) = self.turn_picture_sessions.pop_front()
                && let Some(map) = Arc::make_mut(&mut self.turn_pictures).get_mut(&evict_machine)
            {
                map.retain(|k, _| k.session != evict_session);
            }
        }
    }
}

#[cfg(test)]
mod tests;
