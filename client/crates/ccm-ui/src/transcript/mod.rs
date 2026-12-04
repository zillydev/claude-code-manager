//! Pure rules for drawing a transcript's text, shared by the row builders and by find (which searches what they
//! draw, `find`): each tool call's card and the text its parts draw, `★ Insight` blocks split out of a reply, which inline
//! code names a file and where a link goes, which image files a reply names, Markdown's text on one line, and where a
//! table cell's long token breaks and a document splits around its tables, and the scale a copied turn draws at.
//! Terminal output's styled runs are the domain's (`ccm_domain::ansi`).

pub mod cards;
pub mod find;
pub mod inline;
pub mod insight;
pub mod paths;
pub mod shots;
pub mod tables;

#[cfg(test)]
mod tests;

use crate::tokens::transcript::{CAPTURE_MIN_SCALE, CAPTURE_SCALE, PEER_INLINE_CHARS};

/// A peer message's text opens on a press when it runs past one short line; a short one draws whole in its head.
pub fn peer_opens(body: &str) -> bool {
    body.contains('\n') || body.chars().count() > PEER_INLINE_CHARS
}

/// What a slash command printed, as its row draws it: nothing for an empty output or `/compact`'s `Compacted`.
pub fn command_output<'a>(command: &str, output: Option<&'a str>) -> Option<&'a str> {
    output.map(str::trim).filter(|o| !o.is_empty() && !(command.starts_with("/compact") && *o == "Compacted"))
}

/// A task's result is an agent's or workflow's report, drawn as Markdown, by the summary line over it.
pub fn task_report(summary: Option<&str>) -> bool {
    summary.is_some_and(|s| ["Agent ", "Dynamic workflow ", "Workflow "].iter().any(|w| s.starts_with(w)))
}

/// The scale Copy as image draws a turn `height` points tall at: twice, or less so it stays within `max_px` device
/// pixels; `None` below half scale, where the turn is too tall to capture.
pub fn capture_scale(height: f32, max_px: f32) -> Option<f32> {
    let scale = CAPTURE_SCALE.min(max_px / height);
    (scale >= CAPTURE_MIN_SCALE).then_some(scale)
}
