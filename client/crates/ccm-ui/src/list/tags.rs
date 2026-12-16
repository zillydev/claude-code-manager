//! The Tags… editor's rules: which registered tags it suggests, and the one meta write adding or removing a tag makes.
//! A name the registry lacks is registered in the same write as it lands on the session, through a 3-way `Save`.

use ccm_core::persist::next_palette_color;
use ccm_domain::SessionId;
use ccm_domain::backend::meta::{MetaCommand, MetaDoc, TagDef};

/// The session's tags as stored.
pub fn tags_of<'a>(doc: &'a MetaDoc, session: &SessionId) -> &'a [String] {
    doc.sessions.get(session.as_str()).map_or(&[], |m| m.tags.as_slice())
}

/// The registered tags not on the session whose names contain `query` (any case), archived ones only when asked, in
/// registry order.
pub fn suggestions<'a>(doc: &'a MetaDoc, session: &SessionId, query: &str, archived: bool) -> Vec<&'a TagDef> {
    let on = tags_of(doc, session);
    let query = query.trim().to_lowercase();
    doc.tags
        .iter()
        .filter(|t| (archived || !t.archived) && !on.iter().any(|o| o.eq_ignore_ascii_case(&t.name)))
        .filter(|t| query.is_empty() || t.name.to_lowercase().contains(&query))
        .collect()
}

/// Adds `typed` (trimmed; a registered name in any case is that tag) to the session: `SetTags` for a registered tag,
/// a `Save` registering a new one in the palette colour fewest tags use. None when blank or already on it.
pub fn add(doc: &MetaDoc, session: &SessionId, typed: &str) -> Option<MetaCommand> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    let known = doc.tags.iter().find(|t| t.name.eq_ignore_ascii_case(typed));
    let name = known.map_or(typed, |t| t.name.as_str()).to_owned();
    let on = tags_of(doc, session);
    if on.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
        return None;
    }
    let tags: Vec<String> = on.iter().cloned().chain([name.clone()]).collect();
    if known.is_some() {
        return Some(MetaCommand::SetTags { session: session.clone(), tags });
    }
    let mut next = doc.clone();
    next.tags.push(TagDef { name, color: next_palette_color(&doc.tags).to_owned(), archived: false });
    next.sessions.entry(session.to_string()).or_default().tags = tags;
    Some(MetaCommand::Save { base: doc.clone(), next })
}

/// Takes `name` off the session; None when it is not on it.
pub fn remove(doc: &MetaDoc, session: &SessionId, name: &str) -> Option<MetaCommand> {
    let on = tags_of(doc, session);
    on.iter().any(|t| t.eq_ignore_ascii_case(name)).then(|| MetaCommand::SetTags {
        session: session.clone(),
        tags: on.iter().filter(|t| !t.eq_ignore_ascii_case(name)).cloned().collect(),
    })
}

#[cfg(test)]
mod tests;
