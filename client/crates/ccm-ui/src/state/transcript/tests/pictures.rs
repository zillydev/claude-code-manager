//! A view's image files across reads: each `(turn, block, path)` keys its own snapshot so an overwritten path keeps
//! its earlier version in earlier turns while a newer reply gets the updated file, and missing files draw once created.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{ImageSource, TranscriptDelta, TurnImage, TurnImageKey};
use ccm_domain::{SessionId, appearance, marks::RefKind};

use super::super::images::Images;
use super::super::shots::{Pictures, Reads, Shot, Shots};
use super::super::{Sources, TranscriptView};
use super::{opened, reply, sid, text, user};
use crate::state::catalog::TurnPicture;
use crate::transcript::shots::Named;

const PATH: &str = "/w/shots/a.png";
/// A 48×32 checkerboard and a single pixel.
const WIDE: &str = "iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAIAAADbtmxLAAAAR0lEQVR42mOIWPYfK6p73o4V0Vo9w6iDRh006qAR56CBshiX+lEHjTpo1EEjz0GjJfWog0YdNOqg0fbQaNUx6qBRB41wBwEA7O67prJEjSgAAAAASUVORK5CYII=";
const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn read(base64: &str, source: ImageSource) -> TurnPicture {
    TurnPicture::Read(Arc::new(TurnImage { image: ImageAttachment { media_type: "image/png".into(), base64: base64.into() }, source }))
}

fn key(turn: &str, block: usize) -> TurnImageKey {
    TurnImageKey { session: sid(1), turn: turn.to_owned(), block, path: PATH.to_owned() }
}

fn shots(
    pictures: &mut Pictures,
    images: &mut Images,
    at: (&str, usize),
    read_map: &BTreeMap<TurnImageKey, TurnPicture>,
) -> (Shots, BTreeSet<TurnImageKey>) {
    let named = Named { images: vec![PATH.to_owned()], inline: vec![] };
    let mut wanted = BTreeSet::new();
    let session = sid(1);
    let shots = pictures.shots(at, &named, &mut Reads { session: &session, cwd: None, read: read_map, wanted: &mut wanted }, images);
    (shots, wanted)
}

fn id(shots: &Shots) -> u64 {
    match shots.shot(PATH) {
        Some(Shot::Shown { thumb, .. }) => thumb.id,
        other => panic!("{PATH} is not shown: {other:?}"),
    }
}

fn source(shots: &Shots) -> ImageSource {
    match shots.shot(PATH) {
        Some(Shot::Shown { source, .. }) => *source,
        other => panic!("{PATH} is not shown: {other:?}"),
    }
}

fn size(shots: &Shots, images: &Images) -> Option<[u32; 2]> {
    images.wait();
    images.thumb(id(shots)).size
}

#[test]
fn earlier_and_later_turns_keep_distinct_versions_for_the_same_path() {
    let (mut pictures, mut images) = (Pictures::default(), Images::default());
    let mut map = BTreeMap::from([(key("a1", 0), read(WIDE, ImageSource::Snapshot))]);
    let (first, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &map);
    assert_eq!(wanted, BTreeSet::from([key("a1", 0)]), "a block naming a read path for the first time checks it");
    assert_eq!(size(&first, &images), Some([48, 32]));
    assert_eq!(source(&first), ImageSource::Snapshot);
    let (again, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &map);
    assert!(wanted.is_empty(), "a rebuild of the same block reads nothing");
    assert_eq!(id(&again), id(&first), "nor decodes anything again");

    map.insert(key("a3", 0), read(DOT, ImageSource::Live));
    let (later, wanted) = shots(&mut pictures, &mut images, ("a3", 0), &map);
    assert_eq!(wanted, BTreeSet::from([key("a3", 0)]), "a later reply asks for its own turn key");
    assert_ne!(id(&later), id(&first), "the overwritten file decodes separately for the later turn");
    assert_eq!(size(&later, &images), Some([1, 1]));
    assert_eq!(source(&later), ImageSource::Live);

    let (earlier, _) = shots(&mut pictures, &mut images, ("a1", 0), &map);
    assert_eq!(size(&earlier, &images), Some([48, 32]), "earlier turn keeps its pinned version");
    assert_eq!(source(&earlier), ImageSource::Snapshot);
}

#[test]
fn a_missing_file_draws_once_created() {
    let (mut pictures, mut images) = (Pictures::default(), Images::default());
    let miss = BTreeMap::from([(key("a1", 0), TurnPicture::Missing("not_found".into()))]);
    let (missing, _) = shots(&mut pictures, &mut images, ("a1", 0), &miss);
    assert!(matches!(missing.shot(PATH), Some(Shot::Missing { why, .. }) if why == "not_found"), "{missing:?}");

    let miss2 = BTreeMap::from([(key("a2", 0), TurnPicture::Missing("not_found".into()))]);
    let (made, wanted) = shots(&mut pictures, &mut images, ("a2", 0), &miss2);
    assert_eq!(wanted, BTreeSet::from([key("a2", 0)]), "a reply naming a missing file looks for it again");
    assert!(matches!(made.shot(PATH), Some(Shot::Missing { .. })), "and says why until the answer lands");

    let live = BTreeMap::from([(key("a2", 0), read(WIDE, ImageSource::Live))]);
    let (made, _) = shots(&mut pictures, &mut images, ("a2", 0), &live);
    assert_eq!(size(&made, &images), Some([48, 32]), "a file created since draws");
    let archived = BTreeMap::from([(key("a2", 0), read(WIDE, ImageSource::Archived))]);
    let (kept, _) = shots(&mut pictures, &mut images, ("a2", 0), &archived);
    assert_eq!(size(&kept, &images), Some([48, 32]), "a deleted file keeps drawing from its archived snapshot");
    assert_eq!(source(&kept), ImageSource::Archived);
}

#[test]
fn a_block_first_named_while_its_file_is_out_checks_it_once_the_answer_is_in() {
    let (mut pictures, mut images) = (Pictures::default(), Images::default());
    let asked = BTreeMap::from([(key("a1", 0), TurnPicture::Asked)]);
    let (_, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &asked);
    assert!(wanted.is_empty(), "an ask still out is not repeated");
    let live = BTreeMap::from([(key("a1", 0), read(WIDE, ImageSource::Live))]);
    let (_, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &live);
    assert_eq!(wanted, BTreeSet::from([key("a1", 0)]), "that ask may have left before the file changed, so it is checked");
    let (_, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &live);
    assert!(wanted.is_empty(), "once");
}

fn wanted(tv: &mut TranscriptView, read: &BTreeMap<TurnImageKey, TurnPicture>) -> BTreeSet<TurnImageKey> {
    let chip = |_: &SessionId, _: RefKind| None;
    let clock = |_: Option<i64>| String::new();
    let mode = appearance::by_id("default");
    let sources = Sources {
        mode,
        derived: &[],
        bookmarks: &[],
        lineage: None,
        chip: &chip,
        clock: &clock,
        find: None,
        cwd: None,
        pictures: read,
        running: false,
        opening: false,
    };
    tv.rebuild(&sources)
}

#[test]
fn a_reply_replaced_at_the_same_index_checks_the_file_it_names_again() {
    let said = format!("Rewrote `{PATH}`.");
    let mut tv = opened(vec![user("u1", "Shot?"), reply("a1", vec![text(&said)])]);
    let read = BTreeMap::from([(key("a1", 0), read(WIDE, ImageSource::Live))]);
    assert!(wanted(&mut tv, &read).is_empty(), "a rebuild of the same reply reads nothing");
    let rewound = TranscriptDelta { from: 1, turns: vec![reply("a2", vec![text(&said)])], ..TranscriptDelta::default() };
    assert!(tv.delta(1, rewound));
    assert_eq!(wanted(&mut tv, &read), BTreeSet::from([key("a2", 0)]), "the reply in its place asks for its own turn key");
}
