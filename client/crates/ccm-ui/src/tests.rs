//! Wiring Rune gives no way to read back: an `App`'s hooks, and which way the modules depend.

use std::path::{Path, PathBuf};

/// Every `.rs` file under `src/<folder>`.
fn sources(folder: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(folder)];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
        for path in entries.map(|e| e.unwrap_or_else(|e| panic!("{}: {e}", folder.display())).path()) {
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }
    out
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// `lib.rs`'s `window` builds every window with every hook. Another `App::new` would build a window without
/// them, and no test could see it: headless runs open no second window and `Runtime` keeps no hooks.
#[test]
fn every_window_is_built_by_the_one_hooked_constructor() {
    let mut builders = Vec::new();
    for path in sources("").into_iter().filter(|p| !p.ends_with("src/tests.rs")) {
        builders.extend(read(&path).matches("App::new(").map(|_| path.display().to_string()));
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

/// The window's state never reaches into the views: the views read the state, and what the state needs drawn (Copy as
/// image's picture) the app hands it as a function. A state module's own tests may build what a view would.
#[test]
fn the_state_never_names_the_views() {
    let named: Vec<String> = sources("state")
        .into_iter()
        .filter(|p| !p.ends_with("tests.rs"))
        .filter(|p| read(p).contains("crate::views"))
        .map(|p| p.display().to_string())
        .collect();
    assert!(named.is_empty(), "hand the state what it needs from the views through `Shared` instead: {named:?}");
}

/// Every selectable text names its selection colour: Rune's default is white at 0.2, which vanishes on a light surface.
/// Markdown takes its colour from its style (`MarkdownStyle::selection`).
#[test]
fn every_selectable_text_names_its_selection_colour() {
    let mut bare = Vec::new();
    for path in sources("views") {
        for statement in read(&path).split(';').filter(|s| s.contains(".selectable(true)")) {
            if !statement.contains(".selection_color(") && !statement.contains("Markdown::new(") {
                bare.push(format!("{}: {}", path.display(), statement.trim().lines().next().unwrap_or_default()));
            }
        }
    }
    assert!(bare.is_empty(), "add `.selection_color(p.text_selection)` beside `.selectable(true)`: {bare:?}");
}

/// File › New Window's key equivalent must parse, or the item would go in without ⌘N and a Space with no key window
/// would have no way to open one from the keyboard.
#[test]
fn the_new_window_item_carries_cmd_n() {
    let key = ccm_domain::window::SESSION_CAPS.menu_item.unwrap().shortcut.parse::<rune::Shortcut>();
    assert_eq!(key.map(|k| k.to_string()).ok().as_deref(), Some("super+n"));
}

#[test]
fn rune_callbacks_use_the_shell_even_when_el_erases_the_root_type() {
    for path in sources("views").into_iter().chain(sources("windows")) {
        let text = read(&path);
        for line in text.lines().filter(|line| !line.trim_start().starts_with("//")) {
            for ty in ["State", "SessionState", "TodosState", "Inspector"] {
                let body_closure = line.contains('|') && (line.contains(&format!(": &mut {ty}")) || line.contains(&format!(": &{ty},")));
                let method = line.contains(".on_") && line.contains(&format!("({ty}::"));
                assert!(
                    !body_closure && !method && !line.contains(&format!("Cx<{ty}>")),
                    "{}: bind Rune handlers to WindowShell and project the controller inside the callback: {line}",
                    path.display()
                );
            }
        }
    }
}
