//! Folder paths as the user types and reads them: `~` expanded against the home folder, the home folder shown as
//! `~`, and the folders the newest sessions ran in.

use ccm_domain::SessionRow;

/// `path` with a leading `~` (alone or before `/`) replaced by `home`; unchanged without a home or a leading `~`.
pub fn expand(path: &str, home: Option<&str>) -> String {
    let path = path.trim();
    match (home, path.strip_prefix('~')) {
        (Some(home), Some(rest)) if rest.is_empty() || rest.starts_with('/') => format!("{}{rest}", home.trim_end_matches('/')),
        _ => path.to_owned(),
    }
}

/// `path` expanded (`expand`), when that makes it absolute: a folder a session can start in.
pub fn absolute(path: &str, home: Option<&str>) -> Option<String> {
    Some(expand(path, home)).filter(|p| p.starts_with('/'))
}

/// `path` with `home` at its start shown as `~`.
pub fn abbreviate(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(|h| h.trim_end_matches('/')).filter(|h| !h.is_empty()) else { return path.to_owned() };
    match path.strip_prefix(home) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// The newest `limit` distinct folders of `rows` whose path, as shown (`~` for home), holds `query` (lowercase): the
/// query picks among every folder before the cap, so an older folder is still found by name.
pub fn recent_matching<'a>(rows: impl IntoIterator<Item = &'a SessionRow>, query: &str, home: Option<&str>, limit: usize) -> Vec<String> {
    let matches =
        |r: &&SessionRow| query.is_empty() || r.cwd.as_deref().is_some_and(|c| abbreviate(c, home).to_lowercase().contains(query));
    recent_folders(rows.into_iter().filter(matches), limit)
}

/// The folders `rows` ran in, newest first (rows come newest first), each once, at most `limit`.
pub fn recent_folders<'a>(rows: impl IntoIterator<Item = &'a SessionRow>, limit: usize) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for cwd in rows.into_iter().filter_map(|r| r.cwd.as_deref()) {
        if folders.len() == limit {
            break;
        }
        if !folders.iter().any(|f| f == cwd) {
            folders.push(cwd.to_owned());
        }
    }
    folders
}
