//! The image files a reply names, as its row draws them (`Shot`, inline thumbnails), keyed per `(turn, block, path)`
//! so each turn keeps its own archived snapshot and status (`Live`, `Archived`, `Snapshot`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use ccm_domain::SessionId;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{ImageSource, Turn, TurnImage, TurnImageKey};

use super::images::{Images, Pic, Thumb};
use crate::list::paths::expand;
use crate::state::catalog::TurnPicture;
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
        source: ImageSource,
    },
    /// `not_found`, `not_image`, `too_large`, or a picture that would not decode.
    Missing {
        path: String,
        why: String,
    },
}

/// One document's images: each Markdown image's shot by its source as written, its prose's paths' thumbnails by path
/// with their snapshot status, and the blank picture handed to Markdown for each image, whose frame then draws the shot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Shots {
    pub images: Vec<(String, Shot)>,
    pub inline: Vec<(String, Thumb, ImageSource)>,
    pub blank: Option<Pic>,
}

impl Shots {
    pub fn shot(&self, src: &str) -> Option<&Shot> {
        self.images.iter().find(|(s, _)| s == src).map(|(_, shot)| shot)
    }
}

type SlotKey = (String, usize, String);

/// What a view knows of the files its session names: the screenshots its tools returned, the image each `(row, block,
/// path)` decoded as and from which read (`None`: the saved screenshot), and by row key the blocks that asked for each
/// path in this view.
#[derive(Default)]
pub struct Pictures {
    saved: HashMap<String, ImageAttachment>,
    ids: HashMap<SlotKey, (Option<Arc<TurnImage>>, u64)>,
    named: HashMap<String, HashMap<String, HashSet<usize>>>,
}

/// Where a view's shots come from besides the turns: the session, its folder (a relative source's base) and every
/// turn-scoped read so far; the keys to read (never asked for, or named by a block in this view for the first time)
/// collect in `wanted`.
pub struct Reads<'a> {
    pub session: &'a SessionId,
    pub cwd: Option<&'a str>,
    pub read: &'a BTreeMap<TurnImageKey, TurnPicture>,
    pub wanted: &'a mut BTreeSet<TurnImageKey>,
}

impl Pictures {
    /// The session's turns changed: the screenshots their tools returned, again, and a path whose screenshot changed
    /// decodes again.
    pub fn saw(&mut self, turns: &[Turn]) {
        let now = saved(turns);
        self.ids.retain(|(_, _, path), (from, _)| from.is_some() || now.get(path).is_some_and(|image| self.saved.get(path) == Some(image)));
        self.saved = now;
    }

    /// The images `named`, block `at` (its turn's row key, the block) of a document, as it draws them now.
    pub fn shots(&mut self, at: (&str, usize), named: &Named, reads: &mut Reads<'_>, images: &mut Images) -> Shots {
        let mut out = Shots::default();
        for src in &named.images {
            let Some(path) = resolve(src, reads.cwd) else { continue };
            let shot = match self.thumb(at, &path, reads, images) {
                Ok((thumb, _)) if thumb.failed => Shot::Missing { path, why: NOT_FOUND.to_owned() },
                Ok((thumb, source)) => Shot::Shown { path, thumb, source },
                Err(Some(why)) => Shot::Missing { path, why },
                Err(None) => Shot::Loading { path },
            };
            out.images.push((src.clone(), shot));
        }
        let mut files = Vec::new();
        for written in &named.inline {
            // One thumbnail per file, however the block spells it (`shots/a.png`, `./shots/a.png`, `/w/shots/a.png`).
            let Some(file) = local(written, reads.cwd).filter(|f| !files.contains(f)) else { continue };
            if let Some((thumb, source)) = self.thumb(at, &file, reads, images).ok().filter(|(t, _)| !t.failed) {
                out.inline.push((written.clone(), thumb, source));
                files.push(file);
            }
        }
        if !out.images.is_empty() {
            out.blank = Some(images.blank());
        }
        out
    }

    /// Finds a decoded image id and its snapshot source for `target`, preferring the exact `(row, block)` if provided.
    pub fn image_for_path(
        &self,
        target: &Path,
        home: Option<&str>,
        at: Option<(&str, usize)>,
        images: &Images,
    ) -> Option<(u64, ImageSource)> {
        let matches_path = |path: &str| Path::new(&expand(path, home)) == target;
        let ready = |id: u64| images.get(id).is_some_and(|img| img.size().is_some());
        if let Some((row, block)) = at {
            for ((r, b, p), (from, id)) in &self.ids {
                if r == row && *b == block && matches_path(p) && ready(*id) {
                    return Some((*id, from.as_ref().map_or(ImageSource::Live, |ti| ti.source)));
                }
            }
        }
        for ((_, _, p), (from, id)) in &self.ids {
            if matches_path(p) && ready(*id) {
                return Some((*id, from.as_ref().map_or(ImageSource::Live, |ti| ti.source)));
            }
        }
        None
    }

    /// `path`'s picture and snapshot source, or why there is none (`None`: not read yet). Asked for when never read or
    /// when block `at` names it for the first time in this view, the previous read drawing until the answer replaces it.
    fn thumb(
        &mut self,
        at: (&str, usize),
        path: &str,
        reads: &mut Reads<'_>,
        images: &mut Images,
    ) -> Result<(Thumb, ImageSource), Option<String>> {
        let (row, block) = at;
        if let Some(image) = self.saved.get(path) {
            return Ok((decoded(&mut self.ids, (row, block, path), None, image, images), ImageSource::Live));
        }
        let key = TurnImageKey { session: reads.session.clone(), turn: row.to_owned(), block, path: path.to_owned() };
        let read = reads.read.get(&key);
        // An ask still out may have left before the file changed, so the block counts once its answer is in.
        let first = read != Some(&TurnPicture::Asked)
            && !self.named.get(path).and_then(|rows| rows.get(row)).is_some_and(|blocks| blocks.contains(&block));
        if first {
            self.named.entry(path.to_owned()).or_default().entry(row.to_owned()).or_default().insert(block);
        }
        if first || read.is_none() {
            reads.wanted.insert(key);
        }
        match read {
            Some(TurnPicture::Read(turn_image)) => {
                let thumb = decoded(&mut self.ids, (row, block, path), Some(turn_image), &turn_image.image, images);
                Ok((thumb, turn_image.source))
            }
            Some(TurnPicture::Missing(why)) => Err(Some(why.clone())),
            Some(TurnPicture::Asked) | None => Err(None),
        }
    }
}

/// `slot`'s image as decoded from `from`, decoded again when `from` is not the read it last decoded.
fn decoded(
    ids: &mut HashMap<SlotKey, (Option<Arc<TurnImage>>, u64)>,
    slot: (&str, usize, &str),
    from: Option<&Arc<TurnImage>>,
    image: &ImageAttachment,
    images: &mut Images,
) -> Thumb {
    let same = |was: &Option<Arc<TurnImage>>| match (was, from) {
        (None, None) => true,
        (Some(was), Some(from)) => Arc::ptr_eq(was, from),
        _ => false,
    };
    let key = (slot.0.to_owned(), slot.1, slot.2.to_owned());
    if let Some((_, id)) = ids.get(&key).filter(|(was, _)| same(was)) {
        return images.thumb(*id);
    }
    let id = images.request(image);
    ids.insert(key, (from.cloned(), id));
    images.thumb(id)
}

/// The reason a picture that would not decode reads as.
const NOT_FOUND: &str = "not_found";
