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
