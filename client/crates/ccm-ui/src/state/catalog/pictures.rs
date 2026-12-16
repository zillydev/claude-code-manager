//! The image files replies name, read app-wide: a path is read the first time a row wants it and again whenever a view
//! asks to check it, and every window draws what came back.

use std::collections::BTreeSet;
use std::sync::Arc;

use ccm_domain::backend::chat::ImageAttachment;

use super::Data;

/// An image file's read: asked for, its bytes, or why there are none (`not_found`, `too_large`). A read's `Arc` changes
/// only when its bytes do, so a view's decoded thumbnail keys on its identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    Asked,
    Read(Arc<ImageAttachment>),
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
    pub(super) fn picture(&mut self, machine: Option<ccm_domain::MachineId>, path: String, read: Result<ImageAttachment, String>) {
        let picture = read.map_or_else(Picture::Missing, |image| Picture::Read(Arc::new(image)));
        if self.pictures.get(&machine).and_then(|m| m.get(&path)) == Some(&picture) {
            return;
        }
        Arc::make_mut(&mut self.pictures).entry(machine).or_default().insert(path, picture);
        self.versions.pictures += 1;
    }

    /// Of `paths`, the ones to read now, all but those whose ask is unanswered; one never asked for is marked asked.
    pub(in crate::state) fn ask_pictures(
        &mut self,
        machine: Option<ccm_domain::MachineId>,
        paths: BTreeSet<String>,
        again: Again,
    ) -> Vec<String> {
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
}

#[cfg(test)]
mod tests;
