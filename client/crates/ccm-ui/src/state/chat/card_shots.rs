//! Thumbnails of the image files the waiting card's questions name, read by path on the session's machine as the card
//! is shown: no transcript turn holds the question for every CLI, or in every mode.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::request::{Question, RequestBody};

use crate::state::State;
use crate::state::catalog::{Again, Picture};
use crate::state::transcript::Thumb;
use crate::transcript::shots::{ask_paths, local};

/// The shown card's files: the card they were asked for, and each file's read with the id it decodes under.
#[derive(Default)]
pub(super) struct CardShots {
    card: Option<String>,
    read: BTreeMap<String, (Arc<ImageAttachment>, u64)>,
}

impl State {
    /// Asks for the head card's files when it is first shown, and decodes each as it is read.
    pub(in crate::state) fn follow_card_shots(&mut self) {
        let head = self.chat().and_then(|c| c.lock.head()).map(|(card, _)| card);
        let Some((id, questions)) = head.and_then(|card| match &card.body {
            RequestBody::Questions { questions } => Some((card.id.clone(), questions)),
            RequestBody::Permission(_) => None,
        }) else {
            self.chat.card_shots = CardShots::default();
            return;
        };
        let files: BTreeSet<String> = questions.iter().flat_map(|q| self.question_files(q)).collect();
        let machine = Some(self.active.as_ref().map(|s| self.data.machine_of(s)).unwrap_or_default());
        if self.chat.card_shots.card.as_ref() != Some(&id) {
            self.chat.card_shots = CardShots { card: Some(id), read: BTreeMap::new() };
            if !files.is_empty() {
                self.shared.want_pictures(machine.clone(), files.clone(), Again::Check);
            }
        }
        for file in files {
            let Some(Picture::Read(image)) = self.data.pictures.get(&machine).and_then(|m| m.get(&file)) else { continue };
            let read = &mut self.chat.card_shots.read;
            // The transcript's image cache these ids point into is cleared when its view closes.
            let held = read.get(&file).is_some_and(|(was, id)| Arc::ptr_eq(was, image) && self.transcript.images.get(*id).is_some());
            if !held {
                read.insert(file, (Arc::clone(image), self.transcript.images.request(image)));
            }
        }
    }

    /// The thumbnails of the images `q` names that could be read.
    pub fn question_thumbs(&self, q: &Question) -> Vec<Thumb> {
        let read = |file: String| Some(self.transcript.images.thumb(self.chat.card_shots.read.get(&file)?.1));
        self.question_files(q).into_iter().filter_map(read).filter(|t| !t.failed).collect()
    }

    /// The files `q` names, each once however it is spelled.
    fn question_files(&self, q: &Question) -> Vec<String> {
        let cwd = self.active.as_ref().and_then(|id| self.data.row(id)).and_then(|r| r.cwd.as_deref());
        let mut files: Vec<String> = Vec::new();
        for path in ask_paths(&q.text, q.options.iter().filter_map(|o| o.description.as_deref())) {
            files.extend(local(&path, cwd).filter(|f| !files.contains(f)));
        }
        files
    }
}
