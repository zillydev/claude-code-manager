//! A path's read across checks: shown until the answer lands, replaced only when the file changed, and a missing file
//! read once created or a read one missing once deleted.

use std::collections::BTreeSet;
use std::sync::Arc;

use ccm_domain::MachineId;
use ccm_domain::backend::chat::ImageAttachment;

use super::{Again, Data, Picture};

const PATH: &str = "/w/shots/a.png";
const AT: Option<MachineId> = Some(MachineId::Local);

fn image(base64: &str) -> ImageAttachment {
    ImageAttachment { media_type: "image/png".into(), base64: base64.into() }
}

fn ask(data: &mut Data, again: Again) -> Vec<String> {
    data.ask_pictures(AT, BTreeSet::from([PATH.to_owned()]), again)
}

fn now(data: &Data) -> Option<&Picture> {
    data.pictures.get(&AT).and_then(|m| m.get(PATH))
}

fn read(data: &Data) -> Arc<ImageAttachment> {
    match now(data) {
        Some(Picture::Read(image)) => Arc::clone(image),
        other => panic!("{PATH} is not read: {other:?}"),
    }
}

#[test]
fn a_checked_path_keeps_its_read_until_a_changed_file_replaces_it() {
    let mut data = Data::default();
    assert_eq!(ask(&mut data, Again::Check), [PATH], "a path never asked for is read");
    assert_eq!(now(&data), Some(&Picture::Asked));
    assert!(ask(&mut data, Again::Check).is_empty(), "an unanswered ask is not repeated");
    data.picture(AT, PATH.into(), Ok(image("first")));
    let first = read(&data);

    assert_eq!(ask(&mut data, Again::Check), [PATH], "a path already read is read again");
    assert!(Arc::ptr_eq(&read(&data), &first), "its read draws until the answer lands");
    let version = data.versions.pictures;
    data.picture(AT, PATH.into(), Ok(image("first")));
    assert!(Arc::ptr_eq(&read(&data), &first), "an unchanged file keeps its read");
    assert_eq!(data.versions.pictures, version, "an unchanged file redraws nothing");

    assert_eq!(ask(&mut data, Again::Check), [PATH]);
    data.picture(AT, PATH.into(), Ok(image("second")));
    assert_eq!(read(&data).base64, "second", "an overwritten file's bytes replace the read");
    assert!(data.versions.pictures > version, "and the windows draw it");
}

#[test]
fn a_missing_file_reads_once_created_and_a_deleted_one_goes_missing() {
    let mut data = Data::default();
    ask(&mut data, Again::Check);
    data.picture(AT, PATH.into(), Err("not_found".into()));
    assert_eq!(ask(&mut data, Again::Check), [PATH], "a missing path is looked for again");
    assert_eq!(now(&data), Some(&Picture::Missing("not_found".into())), "and says why until the answer lands");
    data.picture(AT, PATH.into(), Ok(image("made")));
    assert_eq!(read(&data).base64, "made", "a file created since reads");

    ask(&mut data, Again::Check);
    data.picture(AT, PATH.into(), Err("not_found".into()));
    assert_eq!(now(&data), Some(&Picture::Missing("not_found".into())), "a file deleted since goes missing");
}

#[test]
fn an_afresh_ask_forgets_the_read_until_the_answer() {
    let mut data = Data::default();
    ask(&mut data, Again::Afresh);
    data.picture(AT, PATH.into(), Ok(image("first")));
    assert_eq!(ask(&mut data, Again::Afresh), [PATH]);
    assert_eq!(now(&data), Some(&Picture::Asked), "the earlier read is not handed out while the file is read again");
    data.picture(AT, PATH.into(), Ok(image("first")));
    assert_eq!(read(&data).base64, "first", "the answer lands even when the file is unchanged");
}

#[test]
fn turn_pictures_settle_from_legacy_reads_rekey_forget_and_bound_sessions() {
    use ccm_domain::SessionId;
    use ccm_domain::backend::transcript::{ImageSource, TurnImage, TurnImageKey};

    let sid = |s: &str| SessionId::new(s).unwrap_or_else(|e| panic!("{e}"));
    let key = |s: &str, t: &str| TurnImageKey { session: sid(s), turn: t.into(), block: 0, path: PATH.into() };
    let mut data = Data::default();
    let k1 = key("s1", "a1");
    assert_eq!(data.ask_turn_pictures(MachineId::Local, BTreeSet::from([k1.clone()])), std::slice::from_ref(&k1));
    assert!(data.ask_turn_pictures(MachineId::Local, BTreeSet::from([k1.clone()])).is_empty(), "in-flight ask is deduped");

    // Legacy remote daemon answering Event::ImageRead settles matching Asked turn pictures as Live.
    data.picture(Some(MachineId::Local), PATH.into(), Ok(image("legacy")));
    assert!(matches!(
        data.turn_pictures.get(&MachineId::Local).and_then(|m| m.get(&k1)),
        Some(super::TurnPicture::Read(ti)) if ti.image.base64 == "legacy" && ti.source == ImageSource::Live
    ));

    // Direct TurnImageRead updates source and rekey/forget move or drop entries.
    data.turn_picture(MachineId::Local, k1.clone(), Ok(TurnImage { image: image("snap"), source: ImageSource::Archived }));
    data.rekey_turn_pictures(&MachineId::Local, &sid("s1"), &sid("s2"));
    assert!(!data.turn_pictures[&MachineId::Local].contains_key(&k1));
    assert!(matches!(
        data.turn_pictures[&MachineId::Local].get(&key("s2", "a1")),
        Some(super::TurnPicture::Read(ti)) if ti.source == ImageSource::Archived
    ));
    data.forget_turn_pictures(&MachineId::Local, &[sid("s2")]);
    assert!(data.turn_pictures[&MachineId::Local].is_empty());

    // Bounded to TURN_PICTURE_SESSIONS recent sessions.
    for i in 0..12 {
        let k = key(&format!("sess-{i}"), "a1");
        data.turn_picture(MachineId::Local, k, Ok(TurnImage { image: image("x"), source: ImageSource::Live }));
    }
    assert!(data.turn_pictures[&MachineId::Local].len() <= super::TURN_PICTURE_SESSIONS);
}
