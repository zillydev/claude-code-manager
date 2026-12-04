//! Image files a reply names (`lib/imagePaths.ts`): a Markdown image's local source, an absolute or `~/` image path in
//! a paragraph's or list item's inline code, and the screenshots a tool returned beside the path it saved them to.

use std::collections::HashMap;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use super::paths::unescape;

/// The file extensions a preview reads, as the backend's reader takes them.
const EXTENSIONS: [&str; 9] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "heic"];

/// claude-in-chrome's line beside the screenshot it returns.
const SAVED: &str = "Screenshot saved to:";

fn is_image(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// The local file a Markdown image's `src` names (absolute or `~/…`, a relative one joined to `cwd`), or `None` for a
/// remote or data source, a file that is not an image, and a relative one with no `cwd`.
pub fn resolve(src: &str, cwd: Option<&str>) -> Option<String> {
    let src = src.trim();
    let raw = match src.strip_prefix("file://") {
        Some(rest) => rest,
        None if src.starts_with("//") || scheme(src) => return None,
        None => src,
    };
    let path = unescape(raw);
    if !is_image(&path) {
        return None;
    }
    if path.starts_with('/') || path.starts_with("~/") {
        return Some(path);
    }
    let cwd = cwd?.trim_end_matches('/');
    Some(format!("{cwd}/{}", path.strip_prefix("./").unwrap_or(&path)))
}

/// Whether `src` starts with a URL scheme (`https:`, `data:`, `c:`…).
fn scheme(src: &str) -> bool {
    let Some((head, _)) = src.split_once(':') else { return false };
    head.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && head.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

/// Inline code that is an absolute or `~/` image path, trimmed.
pub fn code_path(code: &str) -> Option<&str> {
    let p = code.trim();
    let rooted = (p.starts_with('/') && !p.starts_with("//")) || p.starts_with("~/");
    (rooted && !p.contains('\n') && is_image(p)).then_some(p)
}

/// The images a Markdown document names, each once and in order: its Markdown images' sources as written, and the image
/// paths in its paragraphs' and list items' own inline code.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub images: Vec<String>,
    pub code: Vec<String>,
}

impl Named {
    pub fn is_empty(&self) -> bool {
        self.images.is_empty() && self.code.is_empty()
    }
}

pub fn named(src: &str) -> Named {
    let mut out = Named::default();
    if !src.contains('.') {
        return out;
    }
    let mut blocks: Vec<bool> = Vec::new();
    for event in Parser::new_ext(src, Options::all()) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => push(&mut out.images, &dest_url),
            Event::Start(tag) if is_block(&tag) => blocks.push(matches!(tag, Tag::Paragraph | Tag::Item)),
            Event::End(end) if is_block_end(end) => drop(blocks.pop()),
            Event::Code(code) if blocks.last() == Some(&true) => {
                if let Some(path) = code_path(&code) {
                    push(&mut out.code, path);
                }
            }
            _ => {}
        }
    }
    out
}

fn push(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|i| i == item) {
        list.push(item.to_owned());
    }
}

/// The blocks inline code can sit in; only a paragraph's or a list item's own shows its thumbnails.
fn is_block(tag: &Tag<'_>) -> bool {
    matches!(tag, Tag::Paragraph | Tag::Item | Tag::Heading { .. } | Tag::TableCell | Tag::BlockQuote(_) | Tag::List(_))
}

fn is_block_end(end: TagEnd) -> bool {
    matches!(end, TagEnd::Paragraph | TagEnd::Item | TagEnd::Heading(_) | TagEnd::TableCell | TagEnd::BlockQuote(_) | TagEnd::List(_))
}

/// The screenshots tools returned, by the path each said it saved them to: a result's paths and images pair by order,
/// and only when their counts agree.
pub fn saved(turns: &[Turn]) -> HashMap<String, ImageAttachment> {
    let mut out = HashMap::new();
    for turn in turns {
        let TurnKind::Assistant { blocks, .. } = &turn.kind else { continue };
        for block in blocks {
            let Block::ToolCall { result: Some(result), .. } = block else { continue };
            if result.images.is_empty() {
                continue;
            }
            let paths: Vec<&str> =
                result.text.lines().filter_map(|l| l.trim_start().strip_prefix(SAVED)?.split_whitespace().next()).collect();
            if paths.len() == result.images.len() {
                out.extend(paths.into_iter().map(str::to_owned).zip(result.images.iter().cloned()));
            }
        }
    }
    out
}
