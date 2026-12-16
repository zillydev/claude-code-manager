//! The image files a reply names, as its row draws them (`Shot`, inline thumbnails), read again whenever a block names
//! one it had not, so a file overwritten at the same path draws as it is now.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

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

/// What a view knows of the files its session names: the screenshots its tools returned, the image each path decoded
/// as and from which read (`None`: the saved screenshot), and by row key the blocks that named each path once read.
#[derive(Default)]
pub struct Pictures {
    saved: HashMap<String, ImageAttachment>,
    ids: HashMap<String, (Option<Arc<ImageAttachment>>, u64)>,
    named: HashMap<String, HashMap<String, HashSet<usize>>>,
}

/// Where a view's shots come from besides the turns: the session's folder (a relative source's base) and every read so
/// far; the paths to read (never asked for, or named by a block for the first time) collect in `wanted`.
pub struct Reads<'a> {
    pub cwd: Option<&'a str>,
    pub read: &'a BTreeMap<String, Picture>,
    pub wanted: &'a mut BTreeSet<String>,
}

impl Pictures {
    /// The session's turns changed: the screenshots their tools returned, again, and a path whose screenshot changed
    /// decodes again.
    pub fn saw(&mut self, turns: &[Turn]) {
        let now = saved(turns);
        self.ids.retain(|path, (from, _)| from.is_some() || now.get(path).is_some_and(|image| self.saved.get(path) == Some(image)));
        self.saved = now;
    }

    /// The images `named`, block `at` (its turn's row key, the block) of a document, as it draws them now.
    pub fn shots(&mut self, at: (&str, usize), named: &Named, reads: &mut Reads<'_>, images: &mut Images) -> Shots {
        let mut out = Shots::default();
        for src in &named.images {
            let Some(path) = resolve(src, reads.cwd) else { continue };
            let shot = match self.thumb(at, &path, reads, images) {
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
            if let Some(thumb) = self.thumb(at, &file, reads, images).ok().filter(|t| !t.failed) {
                out.inline.push((written.clone(), thumb));
                files.push(file);
            }
        }
        if !out.images.is_empty() {
            out.blank = Some(images.blank());
        }
        out
    }

    /// `path`'s picture, or why there is none (`None`: not read yet). Asked for when never read or when block `at` names
    /// it for the first time, the read before drawing until the answer replaces it.
    fn thumb(&mut self, at: (&str, usize), path: &str, reads: &mut Reads<'_>, images: &mut Images) -> Result<Thumb, Option<String>> {
        if let Some(image) = self.saved.get(path) {
            return Ok(decoded(&mut self.ids, path, None, image, images));
        }
        let read = reads.read.get(path);
        let (row, block) = at;
        // An ask still out may have left before the file changed, so the block counts once its answer is in.
        let first = read != Some(&Picture::Asked)
            && !self.named.get(path).and_then(|rows| rows.get(row)).is_some_and(|blocks| blocks.contains(&block));
        if first {
            self.named.entry(path.to_owned()).or_default().entry(row.to_owned()).or_default().insert(block);
        }
        if first || read.is_none() {
            reads.wanted.insert(path.to_owned());
        }
        match read {
            Some(Picture::Read(image)) => Ok(decoded(&mut self.ids, path, Some(image), image, images)),
            Some(Picture::Missing(why)) => Err(Some(why.clone())),
            Some(Picture::Asked) | None => Err(None),
        }
    }
}

/// `path`'s image as decoded from `from`, decoded again when `from` is not the read it last decoded.
fn decoded(
    ids: &mut HashMap<String, (Option<Arc<ImageAttachment>>, u64)>,
    path: &str,
    from: Option<&Arc<ImageAttachment>>,
    image: &ImageAttachment,
    images: &mut Images,
) -> Thumb {
    let same = |was: &Option<Arc<ImageAttachment>>| match (was, from) {
        (None, None) => true,
        (Some(was), Some(from)) => Arc::ptr_eq(was, from),
        _ => false,
    };
    if let Some((_, id)) = ids.get(path).filter(|(was, _)| same(was)) {
        return images.thumb(*id);
    }
    let id = images.request(image);
    ids.insert(path.to_owned(), (from.cloned(), id));
    images.thumb(id)
}

/// The reason a picture that would not decode reads as.
const NOT_FOUND: &str = "not_found";
