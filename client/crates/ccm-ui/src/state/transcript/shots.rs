//! The image files a reply names, as its row draws them (`PathImage.tsx`): each Markdown image's picture, or that it
//! is still being read, or why it cannot be; and thumbnails of the image paths its prose names (inline code, links,
//! plain text), a relative one in the session's folder, that could be read (nothing for one that cannot, so an example
//! path draws as text alone). A file is read once app-wide (`catalog::Picture`) unless a tool already returned it as a
//! saved screenshot.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::Turn;

use super::images::{Images, Pic, Thumb};
use crate::state::catalog::Picture;
use crate::transcript::shots::{Named, local, resolve, saved};

/// A Markdown image as its document draws it, by the local file its source names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Shot {
    Loading {
        path: String,
    },
    Shown {
        path: String,
        thumb: Thumb,
    },
    /// `not_found`, `not_image`, `too_large`, or a picture that would not decode.
    Missing {
        path: String,
        why: String,
    },
}

/// One document's images: each Markdown image's shot by its source as written, its prose's paths' thumbnails by path, and
/// the blank picture handed to Markdown for each image, whose frame then draws the shot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Shots {
    pub images: Vec<(String, Shot)>,
    pub inline: Vec<(String, Thumb)>,
    pub blank: Option<Pic>,
}

impl Shots {
    pub fn shot(&self, src: &str) -> Option<&Shot> {
        self.images.iter().find(|(s, _)| s == src).map(|(_, shot)| shot)
    }
}

/// What a view knows of the files its session names: the screenshots its tools returned, and the image id each read
/// file decoded under.
#[derive(Default)]
pub struct Pictures {
    saved: HashMap<String, ImageAttachment>,
    ids: HashMap<String, u64>,
}

/// Where a view's shots come from besides the turns: the session's folder (a relative source's base) and every read so
/// far; the paths no window has asked for yet collect in `wanted`.
pub struct Reads<'a> {
    pub cwd: Option<&'a str>,
    pub read: &'a BTreeMap<String, Picture>,
    pub wanted: &'a mut BTreeSet<String>,
}

impl Pictures {
    /// The session's turns changed: the screenshots their tools returned, again.
    pub fn saw(&mut self, turns: &[Turn]) {
        self.saved = saved(turns);
    }

    /// `named`'s images as a document draws them now.
    pub fn shots(&mut self, named: &Named, reads: &mut Reads<'_>, images: &mut Images) -> Shots {
        let mut out = Shots::default();
        for src in &named.images {
            let Some(path) = resolve(src, reads.cwd) else { continue };
            let shot = match self.thumb(&path, reads, images) {
                Ok(thumb) if thumb.failed => Shot::Missing { path, why: NOT_FOUND.to_owned() },
                Ok(thumb) => Shot::Shown { path, thumb },
                Err(Some(why)) => Shot::Missing { path, why },
                Err(None) => Shot::Loading { path },
            };
            out.images.push((src.clone(), shot));
        }
        let mut files = Vec::new();
        for written in &named.inline {
            // One thumbnail per file, however the block spells it (`shots/a.png`, `./shots/a.png`, `/w/shots/a.png`).
            let Some(file) = local(written, reads.cwd).filter(|f| !files.contains(f)) else { continue };
            if let Some(thumb) = self.thumb(&file, reads, images).ok().filter(|t| !t.failed) {
                out.inline.push((written.clone(), thumb));
                files.push(file);
            }
        }
        if !out.images.is_empty() {
            out.blank = Some(images.blank());
        }
        out
    }

    /// `path`'s picture, or why there is none (`None`: not read yet, asked for now unless it already was).
    fn thumb(&mut self, path: &str, reads: &mut Reads<'_>, images: &mut Images) -> Result<Thumb, Option<String>> {
        if let Some(&id) = self.ids.get(path) {
            return Ok(images.thumb(id));
        }
        let image = match (self.saved.get(path), reads.read.get(path)) {
            (Some(image), _) | (None, Some(Picture::Read(image))) => image,
            (None, Some(Picture::Missing(why))) => return Err(Some(why.clone())),
            (None, Some(Picture::Asked)) => return Err(None),
            (None, None) => {
                reads.wanted.insert(path.to_owned());
                return Err(None);
            }
        };
        let id = images.request(image);
        self.ids.insert(path.to_owned(), id);
        Ok(images.thumb(id))
    }
}

/// The reason a picture that would not decode reads as.
const NOT_FOUND: &str = "not_found";
