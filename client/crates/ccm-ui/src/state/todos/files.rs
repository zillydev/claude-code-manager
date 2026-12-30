//! A todo's files: pictures read from the store as their todo is shown, and files dropped, pasted or picked on their way
//! into it, read off the UI thread. The lightbox over one belongs to this window.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use ccm_domain::backend::todos::{MAX_ATTACHMENT_BYTES, TodoCommand, TodoOutcome};
use rune::image::Image;
use rune::{ClipboardContent, FileDialogOptions, Tx, Waker};

use super::TodosState;
use super::acts::Asked;
use crate::chat::attach::{is_image_path, size_label};
use crate::state::Lightbox;
use crate::state::transcript::{Images, Thumb};

/// A stored picture as this window has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shot {
    Asked,
    /// Its id among the decoded images.
    Read(u64),
    Failed(String),
}

/// What a file read off the UI thread goes to: a todo, or none for the new one.
struct Loaded {
    to: Option<String>,
    name: String,
    bytes: Result<Vec<u8>, String>,
}

#[derive(Default)]
pub struct Files {
    pub images: Images,
    shots: BTreeMap<String, Shot>,
    loaded: Arc<Mutex<Vec<Loaded>>>,
    /// The picture up in the lightbox, by its stored name.
    open: Option<String>,
    pub zoom: Lightbox,
    /// Files are dragged over the todo.
    pub over: bool,
}

impl Files {
    pub(super) fn wake_with(&mut self, wake: Waker) {
        self.images.wake_with(wake);
    }

    pub(super) fn window_at(&mut self, w: f32, h: f32) {
        self.zoom.viewport_at(w, h);
    }

    pub fn shot(&self, name: &str) -> Option<&Shot> {
        self.shots.get(name)
    }

    /// A picture as its square draws it, once read.
    pub fn thumb(&self, name: &str) -> Option<Thumb> {
        match self.shots.get(name)? {
            Shot::Read(id) => Some(self.images.thumb(*id)),
            Shot::Asked | Shot::Failed(_) => None,
        }
    }

    pub(super) fn read(&mut self, name: String, outcome: TodoOutcome) {
        let shot = match outcome {
            TodoOutcome::Attachment { bytes, .. } => Shot::Read(self.images.hold(bytes)),
            TodoOutcome::Failed { error } => Shot::Failed(error),
            _ => return,
        };
        self.shots.insert(name, shot);
    }

    /// Opens `name` over the window once it can be drawn.
    pub fn open(&mut self, name: &str) {
        self.zoom.reset();
        self.open = Some(name.to_owned());
    }

    pub fn close(&mut self) {
        self.zoom.reset();
        self.open = None;
    }

    pub fn open_image(&self) -> Option<&Image> {
        match self.shots.get(self.open.as_ref()?)? {
            Shot::Read(id) => self.images.get(*id),
            Shot::Asked | Shot::Failed(_) => None,
        }
    }

    pub fn shown(&mut self) -> Option<(&mut Lightbox, [u32; 2])> {
        let px = self.open_image()?.size()?;
        Some((&mut self.zoom, px))
    }

    /// Another todo is shown: the last one's pictures go.
    fn keep_only(&mut self, names: &[String]) {
        if self.shots.keys().any(|name| !names.contains(name)) {
            self.shots.clear();
            self.images.clear();
            self.close();
        }
    }
}

/// `path`'s bytes, within what the store takes.
fn read_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a file".to_owned());
    }
    if meta.len() > MAX_ATTACHMENT_BYTES as u64 {
        return Err(too_large());
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

fn too_large() -> String {
    format!("larger than {}", size_label(MAX_ATTACHMENT_BYTES))
}

impl TodosState {
    /// Asks for the selected todo's pictures not read yet.
    pub(super) fn want_shots(&mut self) {
        let Some(item) = self.selected() else { return };
        let (id, names): (String, Vec<String>) = (item.id.clone(), item.attachments.iter().map(|a| a.name.clone()).collect());
        let pictures = item.attachments.iter().filter(|a| is_image_path(a.display_name.as_ref())).map(|a| a.name.clone());
        let wanted: Vec<String> = pictures.collect();
        self.files.keep_only(&names);
        for name in wanted.into_iter().filter(|name| !self.files.shots.contains_key(name)).collect::<Vec<_>>() {
            self.files.shots.insert(name.clone(), Shot::Asked);
            self.ask(TodoCommand::ReadAttachment { id: id.clone(), name: name.clone() }, Asked::Read { name });
        }
    }

    /// Files read since the last frame go where they were dropped; true when the window draws anything differently.
    pub(super) fn take_files(&mut self) -> bool {
        let loaded = std::mem::take(&mut *self.files.loaded.lock().unwrap_or_else(PoisonError::into_inner));
        let changed = !loaded.is_empty() | self.files.images.ripen();
        for Loaded { to, name, bytes } in loaded {
            match (to, bytes) {
                (Some(id), Ok(bytes)) => self.attach_bytes(&id, name, bytes),
                (Some(_), Err(why)) => self.say_failed(format!("{name} wasn’t attached: {why}")),
                (None, bytes) => {
                    let Some(new) = &mut self.new else { continue };
                    match bytes {
                        Ok(bytes) => new.files.push((name, bytes)),
                        Err(why) => new.error = Some(format!("{name} wasn’t attached: {why}")),
                    }
                }
            }
        }
        changed
    }

    pub(super) fn attach_bytes(&mut self, id: &str, name: String, bytes: Vec<u8>) {
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return self.say_failed(format!("{name} wasn’t attached: {}", too_large()));
        }
        let did = format!("Attached {name}");
        self.ask(
            TodoCommand::AttachBytes { id: id.to_owned(), name, bytes },
            Asked::Act { id: id.to_owned(), did, undo: false, hid: false, reopens: false, branch: false },
        );
    }

    /// Where a file handed to the window goes: the new todo while its dialog is up, nowhere once that is on its way, else
    /// the todo shown.
    fn file_target(&self) -> Option<Option<String>> {
        match &self.new {
            Some(new) => (!new.saving()).then_some(None),
            None => self.selected().map(|i| Some(i.id.clone())),
        }
    }

    /// Files dropped on the window or picked: read on a thread of their own, then attached.
    pub fn attach_files(&mut self, paths: Vec<PathBuf>) {
        let Some(to) = self.file_target() else { return };
        let (loaded, wake) = (Arc::clone(&self.files.loaded), self.wake.clone());
        let read = move || {
            for path in paths {
                let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                let file = Loaded { to: to.clone(), name, bytes: read_file(&path) };
                loaded.lock().unwrap_or_else(PoisonError::into_inner).push(file);
            }
            if let Some(wake) = wake {
                wake();
            }
        };
        if let Err(e) = std::thread::Builder::new().name("ccm-todo-files".to_owned()).spawn(read) {
            self.say_failed(format!("Nothing was attached: {e}"));
        }
    }

    /// A pasted picture, or pasted files; false when the clipboard held neither, so its text pastes as usual.
    pub fn attach_pasted(&mut self, content: &ClipboardContent) -> bool {
        let Some(to) = self.file_target() else { return false };
        if let Some(image) = content.image() {
            let (name, bytes) = ("Pasted image.png".to_owned(), image.png().to_vec());
            match (to, &mut self.new) {
                (Some(id), _) => self.attach_bytes(&id, name, bytes),
                (None, Some(new)) => new.files.push((name, bytes)),
                (None, None) => {}
            }
            return true;
        }
        let files = content.files().to_vec();
        if files.is_empty() {
            return false;
        }
        self.attach_files(files);
        true
    }

    /// The dashed tile: the open panel for any file.
    pub fn pick_files(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions { title: "Attach files".into(), ..FileDialogOptions::default() };
        tx.open_files(options, |w: &mut crate::WindowShell, picked, _tx: &mut Tx| {
            if let Ok(Some(paths)) = picked {
                w.todos_mut().attach_files(paths);
            }
        });
    }
}
