//! rune-kit Markdown: an assistant turn streaming in, links routed through the app.
use rune::{El, Tx, col, text};
use rune_kit::{Kit, Markdown, MarkdownStyle};

use super::tokens;

#[derive(Default)]
pub struct Turn {
    pub id: String,
    pub text: String,
    pub done: bool,
    pub opened: Vec<String>,
}

/// One assistant reply. `streaming(!done)` keeps half-arrived markup from flashing as text.
pub fn reply(t: &Turn, dark: bool) -> El {
    let kit = Kit::neutral(dark);
    let p = tokens::palette(dark);
    let style = MarkdownStyle::from_kit(&kit).text(p.text).muted(p.muted).link(p.accent).code_block_font(tokens::code_font());
    let body = Markdown::new(t.text.as_str())
        .style(style)
        .streaming(!t.done)
        .selectable(true)
        .wrap_anywhere(true)
        .on_link_tx(|s: &mut Turn, url: &str, _tx: &mut Tx| s.opened.push(url.to_owned()))
        // The frame's root takes the block's key (`b{n}`): key what is inside it.
        .code_frame(|card, c| col().child(card).child(text("Copy").key(format!("copy-{}", c.index))))
        .build(&kit);
    col().key(t.id.as_str()).w_full().child(body)
}

#[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
/// Without a Kit, `render` takes the style directly.
pub fn plain(src: &str, dark: bool) -> El {
    Markdown::new(src).render(&MarkdownStyle::neutral(dark))
}

mod tests {
    use rune::{Cx, El, Env, Runtime};

    use super::{Turn, reply};

    fn texts<S>(rt: &Runtime<S>) -> Vec<String> {
        rt.elements().into_iter().filter_map(|e| e.text).collect()
    }

    fn md_view(t: &Turn, cx: &mut Cx<Turn>) -> El {
        reply(t, cx.system_dark())
    }

    #[test]
    fn streaming_markdown_never_shows_open_markers_and_finished_text_is_literal() {
        let turn = Turn { id: "t1".into(), text: "Hello **wor".into(), done: false, ..Turn::default() };
        let mut rt = Runtime::new(turn, md_view, (600.0, 400.0), Env::new(true, 2.0));
        rt.frame(0.0);
        let all = texts(&rt).join("|");
        assert!(all.contains("Hello wor"), "{all}");
        assert!(!all.contains("**"), "{all}");
        rt.update(|s, _| s.done = true);
        rt.frame(0.0);
        let all = texts(&rt).join("|");
        assert!(all.contains("**wor"), "a finished document is taken as written: {all}");
    }

    #[test]
    fn markdown_grows_by_appending_and_routes_link_presses() {
        let turn = Turn { id: "t1".into(), text: "Intro\n\n".into(), done: false, ..Turn::default() };
        let mut rt = Runtime::new(turn, md_view, (600.0, 400.0), Env::new(true, 2.0));
        rt.frame(0.0);
        rt.update(|s, _| {
            s.text.push_str("See [docs](https://example.com/docs) now.\n\n```rust\nfn main() {}\n```\n");
            s.done = true;
        });
        rt.frame(0.0);
        assert!(rt.find("t1").is_some());
        let paths: Vec<String> = rt.elements().into_iter().map(|e| e.path).collect();
        assert!(paths.iter().any(|p| p == "t1/#0/b2/copy-0"), "the frame's root is re-keyed b2: {paths:?}");
        assert!(rt.find("copy-0").is_some());
        assert!(rt.find("t1/b2/card").is_some(), "the card itself is keyed card");
        let Some((x, y)) = rt.find("https://example.com/docs") else { panic!("link not found: {:?}", texts(&rt)) };
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.opened, ["https://example.com/docs"]);
        assert!(rt.take_url_requests().is_empty(), "on_link_tx replaces the default open");
    }
}
