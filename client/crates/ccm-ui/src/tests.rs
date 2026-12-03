//! Wiring Rune gives no way to read back: an `App`'s hooks.

use std::path::Path;

/// `lib.rs`'s `window` builds every window with every hook. Another `App::new` would build a window without
/// them, and no test could see it: headless runs open no second window and `Runtime` keeps no hooks.
#[test]
fn every_window_is_built_by_the_one_hooked_constructor() {
    let mut builders = Vec::new();
    let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
        for path in entries.map(|e| e.unwrap_or_else(|e| panic!("{}: {e}", folder.display())).path()) {
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|x| x == "rs") && !path.ends_with("src/tests.rs") {
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                builders.extend(text.matches("App::new(").map(|_| path.display().to_string()));
            }
        }
    }
    assert_eq!(builders.len(), 1, "one App::new, in lib.rs's window(): {builders:?}");
    assert!(builders[0].ends_with("src/lib.rs"), "{builders:?}");
}

/// About names the Rune it runs on: the short rev must be the one `client/Cargo.toml` pins, so a Rune bump updates it.
#[test]
fn about_names_the_pinned_rune_rev() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap_or_else(|e| panic!("{}: {e}", manifest.display()));
    let pin = text.lines().find(|l| l.starts_with("rune = ")).unwrap_or_else(|| panic!("no rune pin in {}", manifest.display()));
    assert!(pin.contains(&format!("rev = \"{}", crate::RUNE_REV)), "set ccm_ui::RUNE_REV to the pinned rev's first 8 characters: {pin}");
}
