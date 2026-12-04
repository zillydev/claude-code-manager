//! Links in a reply: a web link opens in the browser, and a file (a path in inline code, a link to a relative or `~`
//! path) shows selected in Finder, resolved against the session's folder. Nothing launches: Rune records each request.

use std::path::PathBuf;

use rune::{PathAction, PathRequest};

use super::{first_idle, idle_with, opened, reply, user};
use crate::support::{click, sid};

#[test]
fn a_web_link_opens_and_a_file_link_reveals_its_file_in_the_sessions_folder() {
    let text = "Edit `src/lib.rs:12`, read [the docs](https://example.com/docs) or [notes](~/notes.md).";
    let d = idle_with(vec![user("u1", "Where?"), reply("a1", text)]);
    let cwd = d.rows.iter().find(|r| r.id == sid(first_idle())).and_then(|r| r.cwd.clone());
    let Some(cwd) = cwd else { panic!("the idle session has a folder") };
    let (_backend, mut rt) = opened(d, first_idle(), ccm_ui::tokens::WINDOW);
    let home = std::env::home_dir().unwrap_or_else(|| panic!("a home folder"));

    click(&mut rt, "https://example.com/docs");
    assert_eq!(rt.take_url_requests(), ["https://example.com/docs"]);
    assert!(rt.take_path_requests().is_empty());

    click(&mut rt, "src/lib.rs:12");
    let reveal = |path: PathBuf| PathRequest { path, action: PathAction::Reveal };
    assert_eq!(rt.take_path_requests(), [reveal(PathBuf::from(&cwd).join("src/lib.rs"))]);

    click(&mut rt, "~/notes.md");
    assert_eq!(rt.take_path_requests(), [reveal(home.join("notes.md"))]);
    assert!(rt.take_url_requests().is_empty(), "a file never goes to the browser");
}
