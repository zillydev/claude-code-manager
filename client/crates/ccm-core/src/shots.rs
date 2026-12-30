//! Image files a reply names: a Markdown image's local source; an image path in a paragraph's or list item's own inline
//! code or link (absolute, `~/`, or relative to the session's folder), or its plain text (absolute or `~/` only); and
//! the screenshots a tool returned beside the path it saved them to. A question's text and its options' descriptions
//! name images as prose does.

use std::collections::{BTreeSet, HashMap};

use ccm_domain::appearance::is_ask_tool;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde_json::Value;

/// The file extensions a preview reads, as the backend's reader takes them.
const EXTENSIONS: [&str; 9] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "heic"];

/// The longest extension a bare file name is taken to have.
const EXT_MAX: usize = 5;

/// claude-in-chrome's line beside the screenshot it returns.
const SAVED: &str = "Screenshot saved to:";

/// Whether inline code names a file path (no spaces, not a URL, and either has `/` or `stem.ext`).
pub fn is_path(code: &str) -> bool {
    let code = code.trim();
    if code.is_empty() || code.chars().any(char::is_whitespace) || code.contains("://") || code.starts_with('-') {
        return false;
    }
    if code.contains('/') {
        return code.chars().any(char::is_alphanumeric) && !code.contains("//");
    }
    let Some((stem, ext)) = code.rsplit_once('.') else { return false };
    let named = stem.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c)) && stem.chars().any(char::is_alphabetic);
    named
        && (1..=EXT_MAX).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && ext.chars().any(|c| c.is_ascii_alphabetic())
}

/// `%XX` escapes decoded; a malformed one stays as written.
pub fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&b) = bytes.get(at) {
        let hex = bytes.get(at + 1..at + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b, hex) {
            (b'%', Some(v)) => {
                out.push(v);
                at += 3;
            }
            _ => {
                out.push(b);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether `path`'s file name is a name, a `.` and an image extension.
pub fn is_image(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// An absolute path (not a URL's `//`) or a `~/` one.
fn rooted(path: &str) -> bool {
    (path.starts_with('/') && !path.starts_with("//")) || path.starts_with("~/")
}

/// A path that is neither rooted, another user's `~name`, nor a scheme's (`data:`, `c:`).
fn relative(path: &str) -> bool {
    !path.starts_with(['/', '~']) && !scheme(path)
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
    local(&path, cwd)
}

/// The file an image path a reply names reads from: a rooted one as written, a relative one joined to `cwd` (`./`
/// dropped), or `None` when there is no absolute `cwd` to join it to.
pub fn local(path: &str, cwd: Option<&str>) -> Option<String> {
    if rooted(path) {
        return Some(path.to_owned());
    }
    let cwd = cwd.map(str::trim).filter(|c| c.starts_with('/'))?.trim_end_matches('/');
    Some(format!("{cwd}/{}", path.strip_prefix("./").unwrap_or(path)))
}

/// Whether `src` starts with a URL scheme (`https:`, `data:`, `c:`…).
fn scheme(src: &str) -> bool {
    let Some((head, _)) = src.split_once(':') else { return false };
    head.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && head.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

/// Inline code that is an image path, trimmed: absolute or `~/`, or relative as a file link takes it (`is_path`:
/// no spaces, not a URL).
pub fn code_path(code: &str) -> Option<&str> {
    let p = code.trim();
    let named = (rooted(p) && !p.contains('\n')) || (is_path(p) && relative(p));
    (named && is_image(p)).then_some(p)
}

/// A link's href naming a local image, percent-decoded and without its `#fragment`: a `file://` one's absolute or `~/`
/// path, or a bare absolute, `~/` or relative path.
pub fn link_path(href: &str) -> Option<String> {
    let href = href.trim();
    let href = href.split_once('#').map_or(href, |(path, _)| path);
    let path = match href.strip_prefix("file://") {
        Some(rest) => Some(unescape(rest)).filter(|p| rooted(p))?,
        None if href.starts_with("//") || scheme(href) => return None,
        None => unescape(href),
    };
    let named = rooted(&path) || relative(&path);
    (named && !path.contains('\n') && is_image(&path)).then_some(path)
}

/// The bare absolute or `~/` image paths in plain text, in order (`TEXT_IMAGE_RE`): each starts the text or follows a
/// space, `(`, `[`, `{` or a quote, and ends it or comes before a space, `,;!?)]}`, a quote or a sentence's `.`, so a
/// URL's `//`, a relative path and a `.png.bak` name none.
pub fn text_paths(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut from = 0;
    while let Some(start) = text.get(from..).and_then(|rest| rest.find(['/', '~'])).map(|at| from + at) {
        let rest = &text[start..];
        let prefix = if rest.starts_with("~/") { Some(2) } else { (rest.starts_with('/') && !rest.starts_with("//")).then_some(1) };
        let opens = text[..start].chars().next_back().is_none_or(|c| c.is_whitespace() || "([{\"'".contains(c));
        let found = prefix.filter(|_| opens).and_then(|prefix| path_end(text, start, prefix));
        match found {
            Some(end) => {
                let path = &text[start..end];
                if !out.contains(&path) {
                    out.push(path);
                }
                from = end;
            }
            None => from = start + 1,
        }
    }
    out
}

/// Where the longest image path starting at `start` (its `/` or `~/` `prefix` bytes long) ends, if one does.
fn path_end(text: &str, start: usize, prefix: usize) -> Option<usize> {
    let run = text[start..].find(|c: char| c.is_whitespace() || "\"'`<>()[]".contains(c)).map_or(text.len(), |n| start + n);
    let mut ends = text[start..run].char_indices().map(|(at, c)| start + at + c.len_utf8()).rev();
    ends.find(|&end| text.as_bytes().get(start + prefix..end).is_some_and(names_image) && closes(&text[end..]))
}

/// Whether `name` is at least one byte, a `.` and an image extension.
fn names_image(name: &[u8]) -> bool {
    EXTENSIONS.iter().any(|ext| {
        let dot = name.len().checked_sub(ext.len() + 1);
        dot.is_some_and(|dot| dot > 0 && name[dot] == b'.' && name[dot + 1..].eq_ignore_ascii_case(ext.as_bytes()))
    })
}

/// Whether a path may end before `after`: at the text's end, a space, closing punctuation, a quote, or a `.` no word
/// goes on from.
fn closes(after: &str) -> bool {
    let mut chars = after.chars();
    match chars.next() {
        None => true,
        Some('.') => !chars.next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_'),
        Some(c) => c.is_whitespace() || ",;!?)]}\"'".contains(c),
    }
}

/// The images a Markdown document names, each once and in order: its Markdown images' sources as written, and the image
/// paths of its paragraphs' and list items' own prose: their inline code, `file://` links and plain text (not a link's
/// label or an image's alt text).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub images: Vec<String>,
    pub inline: Vec<String>,
}

impl Named {
    pub fn is_empty(&self) -> bool {
        self.images.is_empty() && self.inline.is_empty()
    }

    /// Every resolved local image path this block names, deduplicated in order.
    pub fn resolved(&self, cwd: Option<&str>) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for src in &self.images {
            if let Some(path) = resolve(src, cwd)
                && seen.insert(path.clone())
            {
                out.push(path);
            }
        }
        for written in &self.inline {
            if let Some(path) = local(written, cwd)
                && seen.insert(path.clone())
            {
                out.push(path);
            }
        }
        out
    }
}

/// The extensions rune-kit's Markdown parses with, so the document read is the one drawn (and quotes stay straight).
const OPTIONS: Options = Options::ENABLE_STRIKETHROUGH.union(Options::ENABLE_TABLES).union(Options::ENABLE_TASKLISTS);

pub fn named(src: &str) -> Named {
    let mut out = Named::default();
    walk(src, |name| match name {
        Name::Image(src) => push(&mut out.images, src),
        Name::Inline(_, path) => push(&mut out.inline, path),
    });
    out
}

/// The image paths `src`'s prose names (`Named::inline`), each once and in order, with the byte where it is first named.
pub fn inline_at(src: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    walk(src, |name| {
        if let Name::Inline(at, path) = name
            && !out.iter().any(|(_, p)| p == path)
        {
            out.push((at, path.to_owned()));
        }
    });
    out
}

/// The image paths a question names in its text and its options' descriptions, each once and in order.
pub fn ask_paths<'a>(question: &'a str, descriptions: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out = Vec::new();
    for src in std::iter::once(question).chain(descriptions) {
        // A question draws as plain text, so a path Markdown would split (`/__shots__/a.png`) counts whole and its end
        // (`/a.png`) not at all.
        text_paths(src).into_iter().for_each(|p| push(&mut out, p));
        for path in named(src).inline {
            if !(rooted(&path) && out.iter().any(|whole| whole.ends_with(&path))) {
                push(&mut out, &path);
            }
        }
    }
    out
}

/// The images `block` names: a reply's text, or what a question call asks.
pub fn block_named(block: &Block) -> Named {
    match block {
        Block::Text { text } => named(text),
        Block::ToolCall { name, input_json, .. } if is_ask_tool(name) => Named { images: Vec::new(), inline: asked(input_json) },
        _ => Named::default(),
    }
}

fn asked(input_json: &str) -> Vec<String> {
    let input: Value = serde_json::from_str(input_json).unwrap_or_default();
    let list = |v: &Value, key: &str| v.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for q in list(&input, "questions") {
        let options = list(&q, "options");
        let descriptions = options.iter().filter_map(|o| o.get("description")?.as_str());
        let text = ["question", "title"].iter().find_map(|k| q.get(*k)?.as_str()).unwrap_or_default();
        ask_paths(text, descriptions).iter().for_each(|p| push(&mut out, p));
    }
    out
}

/// Every local image path referenced by `turn`'s replies and questions, as `(block_idx, resolved_path)` pairs.
pub fn turn_paths(turn: &Turn, cwd: Option<&str>) -> Vec<(usize, String)> {
    let TurnKind::Assistant { blocks, .. } = &turn.kind else { return Vec::new() };
    let mut out = Vec::new();
    for (b, block) in blocks.iter().enumerate() {
        for path in block_named(block).resolved(cwd) {
            out.push((b, path));
        }
    }
    out
}

/// A Markdown image's source as written, or an image path prose names at a byte of the source.
enum Name<'a> {
    Image(&'a str),
    Inline(usize, &'a str),
}

/// Every image `src` names, in order, each time it is named.
fn walk(src: &str, mut on: impl FnMut(Name<'_>)) {
    if !src.contains('.') {
        return;
    }
    let mut blocks: Vec<bool> = Vec::new();
    // Links and images open around here: their labels and alt text are not prose of their own.
    let mut labels = 0usize;
    // The prose's run of text so far, which the parser may hand over in pieces, and where it starts.
    let (mut text, mut text_at) = (String::new(), 0);
    for (event, range) in Parser::new_ext(src, OPTIONS).into_offset_iter() {
        let prose = blocks.last() == Some(&true) && labels == 0;
        if prose && text.is_empty() && matches!(event, Event::Text(_) | Event::SoftBreak | Event::HardBreak) {
            text_at = range.start;
        }
        match event {
            Event::Text(t) if prose => text.push_str(&t),
            Event::SoftBreak | Event::HardBreak if prose => text.push('\n'),
            event => {
                text_paths(&text).into_iter().for_each(|p| on(Name::Inline(text_at, p)));
                text.clear();
                match event {
                    Event::Start(Tag::Image { dest_url, .. }) => {
                        on(Name::Image(&dest_url));
                        labels += 1;
                    }
                    Event::Start(Tag::Link { dest_url, .. }) => {
                        if let Some(path) = link_path(&dest_url).filter(|_| prose) {
                            on(Name::Inline(range.start, &path));
                        }
                        labels += 1;
                    }
                    Event::End(TagEnd::Image | TagEnd::Link) => labels = labels.saturating_sub(1),
                    Event::Start(tag) if is_block(&tag) => blocks.push(matches!(tag, Tag::Paragraph | Tag::Item)),
                    Event::End(end) if is_block_end(end) => drop(blocks.pop()),
                    Event::Code(code) if prose => code_path(&code).into_iter().for_each(|p| on(Name::Inline(range.start, p))),
                    _ => {}
                }
            }
        }
    }
    text_paths(&text).into_iter().for_each(|p| on(Name::Inline(text_at, p)));
}

fn push(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|i| i == item) {
        list.push(item.to_owned());
    }
}

/// The blocks prose can sit in; only a paragraph's or a list item's own shows its thumbnails (a code block in an item
/// is not its prose).
fn is_block(tag: &Tag<'_>) -> bool {
    matches!(tag, Tag::Paragraph | Tag::Item | Tag::Heading { .. } | Tag::TableCell | Tag::BlockQuote(_) | Tag::List(_) | Tag::CodeBlock(_))
}

fn is_block_end(end: TagEnd) -> bool {
    matches!(
        end,
        TagEnd::Paragraph
            | TagEnd::Item
            | TagEnd::Heading(_)
            | TagEnd::TableCell
            | TagEnd::BlockQuote(_)
            | TagEnd::List(_)
            | TagEnd::CodeBlock
    )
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
