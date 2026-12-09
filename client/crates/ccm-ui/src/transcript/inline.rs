//! Markdown drawn on one line, as the Tauri app's `prose` does for a narration (`[&_p]:inline`) and a collapsed `∴`
//! (`line-clamp-1`): the inline text and styles rune-kit parses, without its block layout.

use rune_kit::markdown::{Block, Inline, Style, parse};

/// Markdown's inline text as one run: every paragraph flowing on (`[&_p]:inline`); `None` when another block needs
/// the whole renderer.
pub fn paragraphs(src: &str) -> Option<Inline> {
    let mut out = Inline::default();
    for block in parse(src) {
        let Block::Para(p) = block else { return None };
        if !out.text.is_empty() {
            out.text.push(' ');
        }
        let at = u32::try_from(out.text.len()).ok()?;
        out.text.push_str(&p.text);
        out.spans.extend(p.spans.iter().map(|&(a, b, st)| (a + at, b + at, st)));
    }
    Some(out)
}

/// The first line Markdown draws of `src` (`line-clamp-1`, a break at every newline): its first source line's text,
/// a list's or quote's first item, or a fenced block's first line.
pub fn first_line(src: &str) -> Inline {
    let first = src.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let fenced = ["```", "~~~"].iter().any(|f| first.trim_start().starts_with(f));
    first_inline(&parse(if fenced { src } else { first })).unwrap_or_default()
}

fn first_inline(blocks: &[Block]) -> Option<Inline> {
    blocks.iter().find_map(|b| match b {
        Block::Para(i) | Block::Heading(_, i) => Some(i.clone()),
        Block::List { items, .. } => items.iter().find_map(|item| first_inline(item)),
        Block::Quote(inner) => first_inline(inner),
        Block::Code(code) | Block::Diff(code) => {
            let line = code.lines().next().unwrap_or_default().to_owned();
            let spans = u32::try_from(line.len()).map(|end| vec![(0, end, Style::Code)]).unwrap_or_default();
            Some(Inline { spans, text: line, links: vec![] })
        }
        _ => None,
    })
}
