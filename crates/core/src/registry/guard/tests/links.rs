//! Where links on the disk lead.
use crate::registry::guard::links::{linked, Walk};
use std::{fs, os::unix::fs::symlink, path::PathBuf};

#[test]
fn a_walk_reads_the_folders_links_lead_to_once_each_up_to_its_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for dir in ["top/sub", "top/other", "away/deep", "end"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for (to, link) in [
        ("top/other", "top/inside"),
        ("away", "top/sub/out"),
        ("away", "away/deep/back"),
        ("end", "away/deep/on"),
        ("gone", "end/dangling"),
    ] {
        symlink(root.join(to), root.join(link)).unwrap();
    }
    let walk = |glob, limit, end: &str| {
        let end = root.join(end);
        let check = |link: &PathBuf| link.strip_prefix(&root).unwrap().to_owned();
        match linked(&root.join("top"), glob, limit, |link, target| {
            (target == end).then(|| check(&link.to_owned()))
        }) {
            Walk::Clear => "clear".into(),
            Walk::Found(link) => link.display().to_string(),
            Walk::TooLong => "too long".into(),
        }
    };
    assert_eq!(walk(None, 100, "away"), "top/sub/out");
    assert_eq!(walk(None, 100, "end"), "away/deep/on");
    assert_eq!(walk(None, 100, "gone"), "end/dangling");
    assert_eq!(walk(None, 100, "top/other"), "clear");
    assert_eq!(walk(Some("i*"), 100, "top/other"), "top/inside");
    assert_eq!(walk(Some("i*"), 100, "away"), "clear");
    assert_eq!(walk(None, 4, "gone"), "too long");
}
