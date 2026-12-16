//! The image files replies name, read once app-wide: a path is asked for the first time a row wants it, and every
//! window draws what came back.

use std::collections::BTreeSet;
use std::sync::Arc;

use ccm_domain::backend::chat::ImageAttachment;

use super::Data;

/// An image file's read: asked for, its bytes, or why there are none (`not_found`, `too_large`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    Asked,
    Read(ImageAttachment),
    Missing(String),
}

impl Data {
    pub(super) fn picture(&mut self, machine: Option<ccm_domain::MachineId>, path: String, read: Result<ImageAttachment, String>) {
        Arc::make_mut(&mut self.pictures).entry(machine).or_default().insert(path, read.map_or_else(Picture::Missing, Picture::Read));
        self.versions.pictures += 1;
    }

    /// Of `paths`, the ones never asked for, now marked asked.
    pub(in crate::state) fn ask_pictures(&mut self, machine: Option<ccm_domain::MachineId>, paths: BTreeSet<String>) -> Vec<String> {
        let new: Vec<String> = paths.into_iter().filter(|p| !self.pictures.get(&machine).is_some_and(|m| m.contains_key(p))).collect();
        if !new.is_empty() {
            let known = Arc::make_mut(&mut self.pictures).entry(machine).or_default();
            known.extend(new.iter().map(|p| (p.clone(), Picture::Asked)));
            self.versions.pictures += 1;
        }
        new
    }
}
