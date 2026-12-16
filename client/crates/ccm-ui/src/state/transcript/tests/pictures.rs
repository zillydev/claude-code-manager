//! A view's image files across reads: a block naming a path for the first time asks for it again, and a read whose
//! bytes changed decodes again, so the thumbnail draws the file as it is now.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::TranscriptDelta;
use ccm_domain::{SessionId, appearance, marks::RefKind};

use super::super::images::Images;
use super::super::shots::{Pictures, Reads, Shot, Shots};
use super::super::{Sources, TranscriptView};
use super::{opened, reply, text, user};
use crate::state::catalog::Picture;
use crate::transcript::shots::Named;

const PATH: &str = "/w/shots/a.png";
/// A 48×32 checkerboard and a single pixel.
const WIDE: &str = "iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAIAAADbtmxLAAAAR0lEQVR42mOIWPYfK6p73o4V0Vo9w6iDRh006qAR56CBshiX+lEHjTpo1EEjz0GjJfWog0YdNOqg0fbQaNUx6qBRB41wBwEA7O67prJEjSgAAAAASUVORK5CYII=";
const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn read(base64: &str) -> Picture {
    Picture::Read(Arc::new(ImageAttachment { media_type: "image/png".into(), base64: base64.into() }))
}

fn shots(pictures: &mut Pictures, images: &mut Images, at: (&str, usize), picture: &Picture) -> (Shots, BTreeSet<String>) {
    let named = Named { images: vec![PATH.to_owned()], inline: vec![] };
    let read = BTreeMap::from([(PATH.to_owned(), picture.clone())]);
    let mut wanted = BTreeSet::new();
    let shots = pictures.shots(at, &named, &mut Reads { cwd: None, read: &read, wanted: &mut wanted }, images);
    (shots, wanted)
}

fn id(shots: &Shots) -> u64 {
    match shots.shot(PATH) {
        Some(Shot::Shown { thumb, .. }) => thumb.id,
        other => panic!("{PATH} is not shown: {other:?}"),
    }
}

fn size(shots: &Shots, images: &Images) -> Option<[u32; 2]> {
    images.wait();
    images.thumb(id(shots)).size
}

#[test]
fn an_overwritten_file_draws_as_it_is_now() {
    let (mut pictures, mut images) = (Pictures::default(), Images::default());
    let wide = read(WIDE);
    let (first, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &wide);
    assert_eq!(wanted, BTreeSet::from([PATH.to_owned()]), "a block naming a read path for the first time checks it");
    assert_eq!(size(&first, &images), Some([48, 32]));
    let (again, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &wide);
    assert!(wanted.is_empty(), "a rebuild of the same block reads nothing");
    assert_eq!(id(&again), id(&first), "nor decodes anything again");

    let (later, wanted) = shots(&mut pictures, &mut images, ("a3", 0), &wide);
    assert_eq!(wanted, BTreeSet::from([PATH.to_owned()]), "a later reply naming it again checks it again");
    assert_eq!(id(&later), id(&first));

    let (now, _) = shots(&mut pictures, &mut images, ("a3", 0), &read(DOT));
    assert_ne!(id(&now), id(&first), "the overwritten file's read decodes again");
    assert_eq!(size(&now, &images), Some([1, 1]), "and draws as it is now");
    let (earlier, _) = shots(&mut pictures, &mut images, ("a1", 0), &read(DOT));
    assert_eq!(size(&earlier, &images), Some([1, 1]), "in the earlier reply naming it too");
}

#[test]
fn a_missing_file_draws_once_created() {
    let (mut pictures, mut images) = (Pictures::default(), Images::default());
    let (missing, _) = shots(&mut pictures, &mut images, ("a1", 0), &Picture::Missing("not_found".into()));
    assert!(matches!(missing.shot(PATH), Some(Shot::Missing { why, .. }) if why == "not_found"), "{missing:?}");
    let (made, wanted) = shots(&mut pictures, &mut images, ("a2", 0), &Picture::Missing("not_found".into()));
    assert_eq!(wanted, BTreeSet::from([PATH.to_owned()]), "a reply naming a missing file looks for it again");
    assert!(matches!(made.shot(PATH), Some(Shot::Missing { .. })), "and says why until the answer lands");
    let (made, _) = shots(&mut pictures, &mut images, ("a2", 0), &read(WIDE));
    assert_eq!(size(&made, &images), Some([48, 32]), "a file created since draws");
    let (gone, _) = shots(&mut pictures, &mut images, ("a2", 0), &Picture::Missing("not_found".into()));
    assert!(matches!(gone.shot(PATH), Some(Shot::Missing { .. })), "and one deleted since says so: {gone:?}");
}

#[test]
fn a_block_first_named_while_its_file_is_out_checks_it_once_the_answer_is_in() {
    let (mut pictures, mut images) = (Pictures::default(), Images::default());
    let (_, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &Picture::Asked);
    assert!(wanted.is_empty(), "an ask still out is not repeated");
    let (_, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &read(WIDE));
    assert_eq!(wanted, BTreeSet::from([PATH.to_owned()]), "that ask may have left before the file changed, so it is checked");
    let (_, wanted) = shots(&mut pictures, &mut images, ("a1", 0), &read(WIDE));
    assert!(wanted.is_empty(), "once");
}

fn wanted(tv: &mut TranscriptView, read: &BTreeMap<String, Picture>) -> BTreeSet<String> {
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
    let read = BTreeMap::from([(PATH.to_owned(), read(WIDE))]);
    assert!(wanted(&mut tv, &read).is_empty(), "a rebuild of the same reply reads nothing");
    let rewound = TranscriptDelta { from: 1, turns: vec![reply("a2", vec![text(&said)])], ..TranscriptDelta::default() };
    assert!(tv.delta(1, rewound));
    assert_eq!(wanted(&mut tv, &read), BTreeSet::from([PATH.to_owned()]), "the reply in its place names the file anew");
}
