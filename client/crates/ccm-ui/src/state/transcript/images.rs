//! The images a transcript carries inline (a prompt's attachments, a tool's returned screenshots), decoded off the UI
//! thread by Rune's image cache: an id per image, its size once decoded (a thumbnail's box follows it), and the image
//! itself for the thumbnail and the lightbox. A decode that lands wakes the window, whose next poll rebuilds the rows
//! that wait for it.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ccm_domain::backend::chat::ImageAttachment;
use rune::Waker;
use rune::image::{Image, ImageCache};

/// An image as a row draws it: its id, its pixel size once decoded, or that it failed to, and the image itself.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Thumb {
    pub id: u64,
    pub size: Option<[u32; 2]>,
    pub failed: bool,
    pub image: Option<Pic>,
}

/// A decoded image's handle in a row model: equal and hashed by the image's content id.
#[derive(Clone, Debug)]
pub struct Pic(pub Image);

impl PartialEq for Pic {
    fn eq(&self, other: &Pic) -> bool {
        self.0.id() == other.0.id()
    }
}

impl Eq for Pic {}

impl Hash for Pic {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.id().hash(h);
    }
}

#[derive(Default)]
pub struct Images {
    cache: Option<ImageCache>,
    held: HashMap<u64, Image>,
    /// A one-pixel picture, decoded at once: what Markdown is handed for an image whose frame draws something else.
    blank: Option<Image>,
    /// Requested and not yet decoded.
    pending: Vec<u64>,
}

impl Images {
    /// Decodes wake the window through `waker` (`AppSpec::setup`'s).
    pub fn wake_with(&mut self, waker: Waker) {
        self.cache = Some(ImageCache::new(waker));
    }

    /// `a`'s id, its decode started unless it already was.
    pub fn request(&mut self, a: &ImageAttachment) -> u64 {
        let id = id_of(&a.base64);
        if self.held.contains_key(&id) { id } else { self.load(id, STANDARD.decode(a.base64.trim()).unwrap_or_default()) }
    }

    /// `request` for a picture's own bytes.
    pub fn hold(&mut self, bytes: Vec<u8>) -> u64 {
        let id = id_of(&bytes);
        if self.held.contains_key(&id) { id } else { self.load(id, bytes) }
    }

    fn load(&mut self, id: u64, bytes: Vec<u8>) -> u64 {
        let cache = self.cache.get_or_insert_with(|| ImageCache::new(Arc::new(unwatched)));
        let image = cache.load(bytes);
        if !image.is_ready() {
            self.pending.push(id);
        }
        self.held.insert(id, image);
        id
    }

    /// The blank picture (`Shots::blank`).
    pub fn blank(&mut self) -> Pic {
        let cache = self.cache.get_or_insert_with(|| ImageCache::new(Arc::new(unwatched)));
        let blank = self.blank.get_or_insert_with(|| {
            let image = cache.rgba(1, 1, BLANK.to_vec());
            // One pixel decodes in no time, and Markdown draws only a picture that is ready.
            let _ = image.wait();
            image
        });
        Pic(blank.clone())
    }

    pub fn get(&self, id: u64) -> Option<&Image> {
        self.held.get(&id)
    }

    /// Image `id` as a row draws it.
    pub fn thumb(&self, id: u64) -> Thumb {
        let image = self.held.get(&id);
        Thumb {
            id,
            size: image.and_then(Image::size),
            failed: image.is_some_and(|i| i.error().is_some()),
            image: image.map(|i| Pic(i.clone())),
        }
    }

    /// Whether a decode landed since the last call, so the rows waiting for one draw it.
    pub fn ripen(&mut self) -> bool {
        let before = self.pending.len();
        self.pending.retain(|id| self.held.get(id).is_some_and(|i| !i.is_ready()));
        self.pending.len() != before
    }

    /// Blocks until every requested image has decoded (the next poll draws them): a test's, whose window has no waker
    /// to wake.
    pub fn wait(&self) {
        for id in &self.pending {
            if let Some(i) = self.held.get(id) {
                let _ = i.wait();
            }
        }
    }

    /// The session closed: its images go, the cache (and the waker it wakes) stays.
    pub fn clear(&mut self) {
        self.held.clear();
        self.pending.clear();
    }
}

fn id_of(content: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    content.hash(&mut h);
    h.finish()
}

/// A transparent pixel.
const BLANK: [u8; 4] = [0; 4];

/// A window before `setup` has no waker: its decodes land on the next poll that asks.
fn unwatched() {}
