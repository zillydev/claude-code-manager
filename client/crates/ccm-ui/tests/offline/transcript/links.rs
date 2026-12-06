//! Links in a reply: a web link opens in the browser, and a file (a path in inline code, a link to a relative or `~`
//! path) shows selected in Finder, resolved against the session's folder. Nothing launches: Rune records each request.

use std::path::PathBuf;

use rune::{PathAction, PathRequest};

use super::opened;
use crate::support::{Seed, click};

#[test]
fn a_web_link_opens_and_a_file_link_reveals_its_file_in_the_sessions_folder() {
    // `shapes/links` replies: Edit `src/lib.rs:12`, read [the docs](https://example.com/docs) or [notes](~/notes.md).
    let mut app = opened(Seed::new(), "shapes/links");
    let Some(cwd) = app.listed("shapes/links").cwd else { panic!("the session has a folder") };
    let rt = &mut app.rt;
    let home = std::env::home_dir().unwrap_or_else(|| panic!("a home folder"));

    click(rt, "https://example.com/docs");
    assert_eq!(rt.take_url_requests(), ["https://example.com/docs"]);
    assert!(rt.take_path_requests().is_empty());

    click(rt, "src/lib.rs:12");
    let reveal = |path: PathBuf| PathRequest { path, action: PathAction::Reveal };
    assert_eq!(rt.take_path_requests(), [reveal(PathBuf::from(&cwd).join("src/lib.rs"))]);

    click(rt, "~/notes.md");
    assert_eq!(rt.take_path_requests(), [reveal(home.join("notes.md"))]);
    assert!(rt.take_url_requests().is_empty(), "a file never goes to the browser");
}
