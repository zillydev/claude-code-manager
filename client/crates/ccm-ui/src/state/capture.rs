//! Copy as image: one turn, as it draws now, rebuilt by the same row builders in a runtime of its own on a worker thread
//! (the `Draw` the app hands `Shared`), then put on the clipboard as a PNG by the first poll after it finishes. One runs
//! at a time; its row's ⋯ stays shown and inert until the clipboard answers, then reads `image copied ✓` or
//! `copy failed` for a moment.

use std::sync::Arc;
use std::thread::JoinHandle;

use ccm_domain::appearance::Mode;
use ccm_domain::backend::chat::ModelChoice;
use ccm_domain::backend::transcript::Turn;
use rune::{ClipboardContent, ClipboardImage, CopyError, Tx};

use super::State;
use super::moment::{self, Moment};
use super::transcript::{Row, RowKind};
use crate::tokens::Theme;
use crate::tokens::transcript::delay;

/// What the window hands the worker: the row and its turn as they draw (no find highlights, no `⚑`), the look and the
/// reading column's width.
pub struct Job {
    pub row: Row,
    pub turn: Turn,
    pub theme: Theme,
    pub mode: &'static Mode,
    pub text_w: f32,
    pub models: Vec<ModelChoice>,
}

/// Draws a job's turn as a picture for the clipboard, or says why it could not.
pub type Draw = fn(Job) -> Result<ClipboardImage, String>;

/// What the transcript drew under when a turn's menu opened: the copy draws the turn in the same look and width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Whether it drew dark, which with the settings gives back its theme.
    pub dark: bool,
    /// The reading column's width the row laid out in.
    pub text_w: f32,
}

#[derive(Default)]
pub struct Capture {
    running: Option<(String, JoinHandle<Result<ClipboardImage, String>>)>,
    /// The drawn copy's row while the clipboard has not yet said whether it took the picture.
    writing: Option<String>,
    /// The last copy's row and how it went (the error when it failed), shown for a moment.
    shown: Option<Moment<(String, Result<(), String>)>>,
}

impl State {
    /// Copies row `row`'s turn to the clipboard as an image, drawn as `look` drew it.
    pub fn copy_image(&mut self, row: &str, look: Look) {
        if self.capturing() {
            return;
        }
        let Some(job) = self.capture_job(row, look) else { return };
        let (shared, key, draw) = (Arc::clone(&self.shared), self.key.clone(), self.shared.draw());
        let handle = std::thread::spawn(move || {
            let out = draw(job);
            shared.wake(&key);
            out
        });
        self.capture = Capture { running: Some((row.to_owned(), handle)), ..Capture::default() };
    }

    /// A send-able copy of what row `row` draws, without what only hovering shows: no find highlights, no `⚑`.
    fn capture_job(&self, row: &str, look: Look) -> Option<Job> {
        let tv = &self.transcript;
        let mut row = tv.rows().iter().find(|r| r.key == row)?.clone();
        let turn = tv.turns().get(row.turn)?.clone();
        if let RowKind::Turn(tr) = &mut row.kind {
            tr.found.clear();
            tr.bookmarked = false;
        }
        let theme = crate::tokens::theme(self.config(), look.dark);
        Some(Job { row, turn, theme, mode: self.mode, text_w: look.text_w, models: self.shown_models().to_vec() })
    }

    /// Whether a copy is running.
    pub fn capturing(&self) -> bool {
        self.capture.running.is_some() || self.capture.writing.is_some()
    }

    /// Whether row `row`'s copy is running.
    pub fn capturing_row(&self, row: &str) -> bool {
        self.capture.running.as_ref().map(|(r, _)| r).or(self.capture.writing.as_ref()).is_some_and(|r| r == row)
    }

    /// How row `row`'s last copy went, while its moment lasts: `Ok` copied, `Err` why it failed.
    pub fn captured(&self, row: &str) -> Option<&Result<(), String>> {
        self.capture.shown.as_ref().filter(|m| m.what.0 == row).map(|m| &m.what.1)
    }

    /// A finished copy goes to the clipboard, which answers on a later frame; a failed one shows its error now. True when
    /// what draws changed.
    pub(super) fn flush_capture(&mut self, now: f64, tx: &mut Tx) -> bool {
        let finished = self.capture.running.take_if(|(_, h)| h.is_finished());
        let mut changed = false;
        if let Some((row, handle)) = finished {
            match handle.join().unwrap_or_else(|_| Err("the copy stopped".to_owned())) {
                Ok(image) => {
                    self.capture.writing = Some(row.clone());
                    let content = ClipboardContent::default().with_image(image);
                    tx.copy_rich_then(content, move |shell: &mut crate::WindowShell, went: Result<(), CopyError>, _: &mut Tx| {
                        let s = shell.session_mut();
                        s.capture.writing = None;
                        s.capture.shown = Some(Moment::new((row, went.map_err(|e| e.to_string()))));
                    });
                }
                Err(why) => self.capture.shown = Some(Moment::new((row, Err(why)))),
            }
            changed = true;
        }
        changed | moment::flush(&mut self.capture.shown, delay::IMAGE_COPIED, now, tx)
    }
}
