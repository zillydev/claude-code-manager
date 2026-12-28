use std::path::PathBuf;

use rune_kit::markdown::{Inline, Style};

use super::inline::{first_line, paragraphs};
use super::insight::{Segment, split};
use super::paths::{Target, is_path, target};
use super::tables::{BREAK, Kind, breakable, defs, parts};

#[test]
fn insight_blocks_split_out_and_an_unclosed_one_stays_prose() {
    let text = "Before.\n`★ Insight ─────`\n- one\n- two\n`─────────`\nAfter.";
    assert_eq!(
        split(text),
        [Segment::Markdown("Before.".into()), Segment::Insight("- one\n- two".into()), Segment::Markdown("After.".into())]
    );
    assert_eq!(split("`★ Insight`\nno close"), [Segment::Markdown("`★ Insight`\nno close".into())]);
    assert!(split("").is_empty());
}

#[test]
fn inline_code_names_a_file_when_it_reads_as_a_path() {
    for path in ["src/lib.rs", "~/notes.md", "Cargo.toml", "crates/ccm-ui/", "./run.sh", "a.b.json"] {
        assert!(is_path(path), "{path}");
    }
    for code in ["cargo test", "https://x.dev/a", "fn main()", "1.5", "--flag", "x", "foo.", "Vec<u8>", "//"] {
        assert!(!is_path(code), "{code}");
    }
}

/// The text of each span `inline` draws in `style`.
fn styled(inline: &Inline, style: Style) -> Vec<&str> {
    inline.spans.iter().filter(|s| s.2 == style).map(|&(a, b, _)| &inline.text[a as usize..b as usize]).collect()
}

#[test]
fn markdown_on_one_line_keeps_its_inline_styles() {
    let line = first_line("**Checking the cache** before `editing`\nthen more");
    let words: Vec<String> = line.text.split_whitespace().map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect()).collect();
    assert_eq!(words, ["Checking", "the", "cache", "before", "editing"], "{line:?}");
    assert!(styled(&line, Style::Strong).contains(&"Checking the cache"), "{line:?}");
    assert!(styled(&line, Style::Code).iter().any(|t| t.contains("editing")), "{line:?}");
    assert_eq!(first_line("- first item\n- second").text, "first item");
    assert_eq!(first_line("```rust\nlet x = 1;\nlet y;\n```").text, "let x = 1;");

    let flowing = paragraphs("Checked *both* caches.\n\nThen ran it.").unwrap_or_else(|| panic!("paragraphs only"));
    assert_eq!(flowing.text, "Checked both caches. Then ran it.");
    assert!(styled(&flowing, Style::Em).contains(&"both"), "{flowing:?}");
    assert!(paragraphs("Text\n\n- a list").is_none(), "a list needs the whole renderer");
}

#[test]
fn a_link_opens_on_the_web_or_resolves_to_a_file_in_the_sessions_folder() {
    let (cwd, home) = (Some("/work/app"), Some("/Users/me"));
    let file = |p: &str| Some(Target::File(PathBuf::from(p)));
    assert_eq!(target("https://x.dev/a", cwd, home), Some(Target::Web("https://x.dev/a".into())));
    assert_eq!(target("mailto:me@x.dev", cwd, home), Some(Target::Web("mailto:me@x.dev".into())));
    assert_eq!(target("src/lib.rs", cwd, home), file("/work/app/src/lib.rs"));
    assert_eq!(target("./run.sh", cwd, home), file("/work/app/run.sh"));
    assert_eq!(target("src/lib.rs:12", cwd, home), file("/work/app/src/lib.rs"));
    assert_eq!(target("src/lib.rs:12:4", cwd, home), file("/work/app/src/lib.rs"));
    assert_eq!(target("src/lib.rs:10-20", cwd, home), file("/work/app/src/lib.rs"));
    assert_eq!(target("~/notes.md", cwd, home), file("/Users/me/notes.md"));
    assert_eq!(target("/etc/hosts#L3", cwd, home), file("/etc/hosts"));
    assert_eq!(target("file:///work/My%20App/a.rs:7", cwd, home), file("/work/My App/a.rs"));
    assert_eq!(target("file://localhost/tmp/x", cwd, home), file("/tmp/x"));
    assert_eq!(target("ccm://open/x", cwd, home), None, "another app's scheme");
    assert_eq!(target("HTTPS://x.dev/A", cwd, home), Some(Target::Web("https://x.dev/A".into())), "a scheme in any case");
    assert_eq!(target("FILE:///tmp/x", cwd, home), file("/tmp/x"));
    assert_eq!(target("file://build-box/tmp/x", cwd, home), None, "another machine's file");
    assert_eq!(target("file://localhostile/x", cwd, home), None);
    assert_eq!(target("~/notes.md", cwd, None), None, "no home to expand `~` against");
    for other in ["tel:5551234", "sms:+15551234", "data:text/plain,hi", "javascript:alert(1)", "TEL:12"] {
        assert_eq!(target(other, cwd, home), None, "{other} is no file");
    }
    assert_eq!(target("Makefile:12", cwd, home), file("/work/app/Makefile"), "a file with a line, not a scheme");
    assert_eq!(target("src/lib.rs", None, home), None, "a relative path needs the session's folder");
    assert_eq!(target("", cwd, home), None);
}

#[test]
fn a_table_cells_long_path_takes_breaks_and_nothing_else_does() {
    let path = "/work/code/deeply/nested/directory/file_0.rs";
    let src = format!(
        "Outside {path} stays.\n\n| Path | Code | Link | Short |\n|---|---|---|---|\n| {path} | `code_span_that_does_not_break` | https://example.com/a/very/long/link | a b |\n"
    );
    let out = breakable(&src);
    let unbroken = out.replace(BREAK, "");
    assert_eq!(unbroken, src, "only breaks are added");
    assert!(out.starts_with(&format!("Outside {path} stays.")), "prose outside a table keeps its path whole");
    assert!(out.contains(&format!("/{BREAK}work/{BREAK}code/{BREAK}deeply")), "{out}");
    assert!(out.contains(&format!("code_{BREAK}span_{BREAK}that")), "code breaks after its separators: {out}");
    assert!(out.contains("https://example.com/a/very/long/link"), "a bare link stays whole: {out}");
    assert!(out.contains("| a b |"));
    let run = breakable("| x |\n|---|\n| abcdefghijklmnopqrstuvwxyz |\n").replace(BREAK, "^");
    assert!(run.contains("abcdefghijkl^mnopqrstuvwx^yz"), "a long word breaks every run: {run}");
    assert!(matches!(breakable("no tables here"), std::borrow::Cow::Borrowed(_)));
}

#[test]
fn a_document_splits_into_runs_around_its_top_level_tables() {
    let src = "## Head\n\nBefore.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- after\n\n> quoted\n\n| c |\n|---|\n| 3 |\n";
    let got = parts(src, &[]);
    let shape: Vec<(bool, Kind, Kind)> = got.iter().map(|p| (p.table, p.first, p.last)).collect();
    assert_eq!(
        shape,
        [
            (false, Kind::Heading(2), Kind::Para),
            (true, Kind::Table, Kind::Table),
            (false, Kind::List, Kind::Quote),
            (true, Kind::Table, Kind::Table)
        ]
    );
    assert_eq!(got[0].src, "## Head\n\nBefore.\n");
    assert!(got[1].src.starts_with("| a | b |") && got[1].src.contains("| 1 | 2 |"), "{:?}", got[1].src);
    assert!(got[2].src.starts_with("- after") && got[2].src.trim_end().ends_with("> quoted"), "{:?}", got[2].src);
    assert_eq!(parts("> | in | quote |\n> |---|---|\n> | 1 | 2 |\n", &[]).len(), 1, "a table inside a quote stays in its run");
}

#[test]
fn a_document_also_splits_after_each_block_holding_a_cut_and_carries_its_reference_definitions() {
    let src = "Intro.\n\n- see /s/a.png\n- and /s/b.png\n\nMiddle [ref][r].\n\n[r]: https://x.dev \"T\"\n\n## Head\n\nClosing.\n";
    let item = src.find("/s/a.png").unwrap_or_default();
    let got = parts(src, &[item]);
    let shape: Vec<(Kind, Kind, &str)> = got.iter().map(|p| (p.first, p.last, p.src.trim_end())).collect();
    assert_eq!(
        shape,
        [
            (Kind::Para, Kind::List, "Intro.\n\n- see /s/a.png\n- and /s/b.png"),
            (Kind::Para, Kind::Para, src[src.find("Middle").unwrap_or_default()..].trim_end())
        ],
        "the run ends after the list holding the cut; the definition between later blocks stays inside its run"
    );
    let parts_ = parts(src, &[item, src.find("Middle").unwrap_or_default()]);
    assert_eq!(parts_.len(), 3, "a cut in the middle paragraph leaves the definition between runs");
    assert!(!parts_.iter().any(|p| p.src.contains("[r]:")), "{parts_:?}");
    assert_eq!(defs(src), "[r]: https://x.dev \"T\"", "what a split-out run carries so `[ref][r]` still resolves");
    assert_eq!(defs("[b]: /b\n\ntext [a] [b]\n\n[a]: /a\n"), "[b]: /b\n[a]: /a", "in source order");
    assert_eq!(defs("No definitions here: none."), "");
}

#[test]
fn inline_image_paths_are_found_at_the_byte_their_block_first_names_them() {
    use super::shots::inline_at;
    let src = "Intro.\n\n- [wide](file:///s/a%20b.png)\n- saved to /s/c.png today\n\nAgain `/s/c.png` and `/s/d.png`.\n";
    let got = inline_at(src);
    let paths: Vec<&str> = got.iter().map(|(_, p)| p.as_str()).collect();
    assert_eq!(paths, ["/s/a b.png", "/s/c.png", "/s/d.png"], "each once, where first named");
    let list = src.find("- [wide]").unwrap_or_default()..src.find("\n\nAgain").unwrap_or_default();
    assert!(list.contains(&got[0].0) && list.contains(&got[1].0), "the link and the plain text sit in the list: {got:?}");
    assert!(got[2].0 > list.end, "the code sits in the closing paragraph: {got:?}");
}

#[test]
fn find_matches_markdown_as_drawn_and_maps_each_match_to_the_source_it_draws() {
    use ccm_domain::find::matcher::{FindOpts, Matcher};

    use super::find::Text;
    let m = |q: &str| Matcher::compile(q, FindOpts::default()).unwrap_or_else(|e| panic!("{e}"));
    let doc = Text::markdown("An **alpha** and [a link](https://x.dev/alpha).");
    let Text::Markdown { src, .. } = &doc else { panic!("markdown") };
    let found = doc.find(&m("alpha and a"));
    assert_eq!(found.len(), 1, "one match across the bold and the link text");
    let drawn: String = found[0].ranges.iter().map(|r| &src[r.clone()]).collect();
    assert_eq!(drawn, "alpha and a", "no `**`, no `[`: {:?}", found[0]);
    assert_eq!(found[0].shown, Some((0, 3..14)), "and where it sits in the paragraph's drawn text");
    assert_eq!(doc.find(&m("x.dev")).len(), 0, "a link's target is not drawn");
    let path = "/srv/very/long/path/to/some/module/file.rs";
    let table = Text::markdown(&format!("| a | b |\n|---|---|\n| {path} | x |\n"));
    let Text::Markdown { src, .. } = &table else { panic!("markdown") };
    assert!(src.contains(super::tables::BREAK), "the cell's path takes breaks");
    let found = table.find(&m("module/file"));
    assert_eq!(found.len(), 1, "a match runs across a break");
    let drawn: String = found[0].ranges.iter().map(|r| &src[r.clone()]).collect::<String>().replace(super::tables::BREAK, "");
    assert_eq!(drawn, "module/file");
    let plain = Text::Plain("x alpha".into()).find(&m("alpha"));
    assert_eq!(
        plain.iter().map(|f| (f.ranges.clone(), f.shown.clone())).collect::<Vec<_>>(),
        [(std::iter::once(2..7).collect::<Vec<_>>(), None)]
    );
}

#[test]
fn a_copied_turn_draws_at_twice_its_size_until_it_would_pass_the_texture_limit() {
    use super::capture_scale;
    assert_eq!(capture_scale(400.0, 16384.0), Some(2.0));
    assert_eq!(capture_scale(16384.0, 16384.0), Some(1.0));
    assert_eq!(capture_scale(32768.0, 16384.0), Some(0.5), "half scale still captures");
    assert_eq!(capture_scale(32769.0, 16384.0), None, "past half scale it is too tall");
    assert_eq!(capture_scale(0.0, 16384.0), Some(2.0));
}

/// The torture "Mix quotes and lists." reply (`ccm-core/tests/fixtures/transcripts/torture-mix.md`) parses as lists
/// inside quotes inside lists all the way down, never as indented code (a line indented past its container's content
/// reads as code).
#[test]
fn the_torture_mix_nests_lists_and_quotes_in_each_other_all_the_way_down() {
    use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};

    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ccm-core/tests/fixtures/transcripts/torture-mix.md");
    let mix = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let (mut depth, mut deepest, mut indented, mut items) = (0, 0, 0, 0);
    for event in Parser::new_ext(&mix, pulldown_cmark::Options::all()) {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)) => indented += 1,
            Event::Start(Tag::List(_) | Tag::BlockQuote(_)) => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            Event::End(TagEnd::List(_) | TagEnd::BlockQuote(_)) => depth -= 1,
            Event::Start(Tag::Item) => items += 1,
            _ => {}
        }
    }
    assert_eq!(indented, 0, "no line of the mix reads as indented code");
    assert_eq!(items, 24, "every item is a list item");
    // The outer quote, a list per item and a quote in every other item.
    assert_eq!(deepest, 1 + 24 + 12, "lists and quotes nest in each other down the mix");
}

#[test]
fn a_reply_names_its_local_images_and_the_image_paths_in_its_prose_code() {
    use super::shots::{code_path, named, resolve};
    assert_eq!(resolve("/tmp/a.PNG", None).as_deref(), Some("/tmp/a.PNG"));
    assert_eq!(resolve("file:///tmp/my%20shot.png", None).as_deref(), Some("/tmp/my shot.png"));
    assert_eq!(resolve("./shots/b.jpg", Some("/work/app/")).as_deref(), Some("/work/app/shots/b.jpg"));
    assert_eq!(resolve("~/c.webp", None).as_deref(), Some("~/c.webp"));
    for remote in ["https://x.dev/a.png", "data:image/png;base64,AA", "//cdn/a.png", "/tmp/notes.txt", "b.png"] {
        assert_eq!(resolve(remote, None), None, "{remote}");
    }
    assert_eq!(code_path(" /tmp/x.gif "), Some("/tmp/x.gif"));
    assert_eq!([code_path("//x.png"), code_path("/tmp/x.rs"), code_path("/tmp/.png")], [None, None, None]);
    let src = "![a](/s/a.png) and `/s/b.png`, `/s/b.png` again\n\n- item `~/c.png`\n\n# `/s/heading.png`\n\n```\n/s/fence.png\n```\n\n\
| `/s/cell.png` |\n|---|\n| x |\n\n> `/s/quoted.png`";
    let n = named(src);
    assert_eq!(n.images, ["/s/a.png"]);
    assert_eq!(n.inline, ["/s/b.png", "~/c.png", "/s/quoted.png"], "a paragraph's and an item's own code, each once");
}

#[test]
fn a_file_link_names_its_image_decoded_and_without_its_fragment() {
    use super::shots::link_path;
    assert_eq!(link_path("file:///tmp/shot.png").as_deref(), Some("/tmp/shot.png"));
    assert_eq!(link_path(" file:///tmp/a%20b.PNG#L1 ").as_deref(), Some("/tmp/a b.PNG"));
    assert_eq!(link_path("file://~/shots/c.webp").as_deref(), Some("~/shots/c.webp"));
    assert_eq!(link_path("/tmp/a.png").as_deref(), Some("/tmp/a.png"), "a bare absolute href, as a file link opens it");
    let not = ["file:///repo/README.md#L10", "https://example.com/a.png", "file://relative.png", "file:////host/a.png", "//cdn/a.png"];
    for not in not.into_iter().chain(["data:image/png;base64,AA.png", "#frag.png", "mailto:a@b.png", "~bob/a.png", "shots/"]) {
        assert_eq!(link_path(not), None, "{not}");
    }
}

#[test]
fn relative_image_paths_in_code_and_links_are_named_and_never_in_plain_text() {
    use super::shots::{code_path, link_path, named};
    for rel in ["screenshots/a.png", "./a.png", "a.PNG", "../up/a.webp", "screenshots/...png", "docs/x.png"] {
        assert_eq!(code_path(rel), Some(rel), "{rel}");
    }
    let not = ["shots/a b.png", "~bob/a.png", "-a.png", "c:a.png", "https://x.dev/a.png", "shots/.png", ".png", "shots/a.rs"];
    for not in not.into_iter().chain(["a\nb.png", "//a.png", "shots/"]) {
        assert_eq!(code_path(not), None, "{not}");
    }
    assert_eq!(link_path("./shots/b.png#L1").as_deref(), Some("./shots/b.png"));
    assert_eq!(link_path("shots/link%20shot.png").as_deref(), Some("shots/link shot.png"), "a link's href may hold an escaped space");
    let src = "See `screenshots/a.png`, [b](./shots/b.png) and [c][c]; screenshots/plain.png stays text.\n\n\
- `../up/d.gif`\n\n```\nshots/fence.png\n```\n\n[c]: shots/c.jpg";
    assert_eq!(named(src).inline, ["screenshots/a.png", "./shots/b.png", "shots/c.jpg", "../up/d.gif"]);
}

#[test]
fn an_image_path_reads_from_its_own_file_or_one_in_an_absolute_session_folder() {
    use super::shots::{local, resolve};
    assert_eq!(local("/tmp/a.png", None).as_deref(), Some("/tmp/a.png"));
    assert_eq!(local("~/a.png", None).as_deref(), Some("~/a.png"));
    assert_eq!(local("shots/a.png", Some("/w/app")).as_deref(), Some("/w/app/shots/a.png"));
    assert_eq!(local("./a.png", Some(" /w/app/ ")).as_deref(), Some("/w/app/a.png"));
    assert_eq!(local("a.png", Some("/")).as_deref(), Some("/a.png"));
    assert_eq!(local("../up/a.png", Some("/w/app")).as_deref(), Some("/w/app/../up/a.png"), "the reader resolves `..` as the OS does");
    for cwd in [None, Some(""), Some("w/app"), Some("~/app")] {
        assert_eq!(local("shots/a.png", cwd), None, "no absolute folder to join a relative path to: {cwd:?}");
    }
    assert_eq!(resolve("shots/a.png", Some("relative/cwd")), None, "a Markdown image's source keeps to the same rule");
}

#[test]
fn plain_text_names_bare_absolute_and_home_image_paths_between_its_boundaries() {
    use super::shots::text_paths;
    assert_eq!(text_paths("/Users/z/shots/sessions-dark-1280x800.png"), ["/Users/z/shots/sessions-dark-1280x800.png"]);
    assert_eq!(
        text_paths("Saved to /tmp/a.png. Also see (~/shots/b.PNG) and \"/tmp/c.webp\"! [/tmp/d.gif], {/tmp/e.jpg}; '/tmp/f.svg'"),
        ["/tmp/a.png", "~/shots/b.PNG", "/tmp/c.webp", "/tmp/d.gif", "/tmp/e.jpg", "/tmp/f.svg"]
    );
    assert_eq!(text_paths("/tmp/a.png, /tmp/a.png? /tmp/é.png;"), ["/tmp/a.png", "/tmp/é.png"], "each once, past a word's letters");
    assert_eq!(text_paths("https://example.com/a.png http://host/b.jpg //cdn.x.com/c.png file:///d.png"), Vec::<&str>::new());
    assert_eq!(text_paths("screenshots/rel.png /tmp/a.png.bak /tmp/readme.md x/tmp/y.png ~a.png /.png ~/.png"), Vec::<&str>::new());
    assert_eq!(text_paths("/tmp/a.png.\n~/b.jpeg"), ["/tmp/a.png", "~/b.jpeg"], "a sentence's full stop and a line's end close one");
}

#[test]
fn a_question_names_images_in_its_text_and_its_options_descriptions() {
    use ccm_domain::backend::transcript::Block;

    use super::shots::{ask_paths, block_named};
    assert_eq!(
        ask_paths("Which? See /w/__shots__/a.png and `b.png`.", ["As in ~/c.png", "/w/__shots__/a.png again", "none"]),
        ["/w/__shots__/a.png", "b.png", "~/c.png"],
        "each once, a path whole where Markdown would read emphasis"
    );
    let call = |name: &str, input_json: &str| Block::ToolCall {
        id: "t".into(),
        name: name.into(),
        input_json: input_json.into(),
        summary: String::new(),
        result: None,
        context_tokens: None,
    };
    let input = r#"{"questions":[{"question":"A or B? /w/ab.png","options":[{"label":"/w/label.png","description":"/w/a.png"},"B"]},{"question":"/w/2.png?"}]}"#;
    assert_eq!(block_named(&call("AskUserQuestion", input)).inline, ["/w/ab.png", "/w/a.png", "/w/2.png"]);
    assert!(block_named(&call("Bash", input)).is_empty() && block_named(&call("AskUserQuestion", "not json")).is_empty());
}

#[test]
fn a_reply_names_the_image_files_its_paragraphs_and_items_link_and_write_bare() {
    use super::shots::named;
    let src = "Saved /s/plain.png and `/s/code.png`, **`/s/strong.jpg`** \
[a.png](file:///s/plain.png) [c](file:///s/c%20shot.png#frag) [notes](file:///s/notes.md) \
[/s/label.png](https://example.com/d.png) ![/s/alt.png](/s/img.png) `cargo test`

- see ~/item.png
- [linked](file:///s/item-link.gif)
  - nested /s/nested.webp

# /s/heading.png

```
/s/fence.png
```

- item

  ```
  /s/item-fence.png
  ```

| /s/cell.png |
|---|
| x |

> quoted /s/quoted.png

https://example.com/web.png //cdn/x.png";
    let n = named(src);
    assert_eq!(n.images, ["/s/img.png"]);
    assert_eq!(
        n.inline,
        [
            "/s/plain.png",
            "/s/code.png",
            "/s/strong.jpg",
            "/s/c shot.png",
            "~/item.png",
            "/s/item-link.gif",
            "/s/nested.webp",
            "/s/quoted.png"
        ],
        "a paragraph's and an item's own code, file links and plain text, each once: never a link's label or an image's \
alt, a heading, a fence or a table cell"
    );
}

#[test]
fn a_saved_screenshot_pairs_with_the_path_its_tool_said() {
    use ccm_domain::backend::chat::ImageAttachment;
    use ccm_domain::backend::transcript::{Block, ToolResult, Turn, TurnKind};
    let img = |n: &str| ImageAttachment { media_type: "image/png".into(), base64: n.into() };
    let call = |text: &str, images: Vec<ImageAttachment>| Block::ToolCall {
        id: "t".into(),
        name: "mcp__claude-in-chrome__computer".into(),
        input_json: "{}".into(),
        summary: String::new(),
        result: Some(ToolResult { tool_id: "t".into(), text: text.into(), is_error: false, images, file_changes: None }),
        context_tokens: None,
    };
    let blocks = vec![
        call("Took it.\n  Screenshot saved to: /tmp/one.png\n", vec![img("1")]),
        call("Screenshot saved to: /tmp/a.png\nScreenshot saved to: /tmp/b.png", vec![img("2")]),
    ];
    let turn = Turn {
        uuid: "a".into(),
        uuids: vec![],
        sent_as: None,
        merged_uuids: vec![],
        message_ids: vec![],
        fork_uuid: None,
        at_ms: None,
        kind: TurnKind::Assistant { model: None, effort: None, fast: None, context_tokens: None, block_times: Vec::new(), blocks },
    };
    let saved = super::shots::saved(&[turn]);
    assert_eq!(saved.get("/tmp/one.png"), Some(&img("1")));
    assert_eq!(saved.len(), 1, "two paths for one image pair with neither");
}

#[test]
fn a_command_carries_a_prompt_when_it_has_arguments_and_is_not_one_of_the_clis_settings() {
    use super::command::prompted;
    let swarm = "/swarm I want you to audit\n\nthen compare the two";
    let Some(split) = prompted(swarm) else { panic!("{swarm:?} carries a prompt") };
    assert_eq!((&swarm[split.name.clone()], &swarm[split.prompt.clone()]), ("/swarm", "I want you to audit\n\nthen compare the two"));
    for (command, name, prompt) in [
        ("/plan tighten the cache", "/plan", "tighten the cache"),
        ("/grill-me\n\n  ask me first ", "/grill-me", "ask me first"),
        ("/anthropic-skills:docs x", "/anthropic-skills:docs", "x"),
        ("/btw is it done?", "/btw", "is it done?"),
    ] {
        let Some(split) = prompted(command) else { panic!("{command:?} carries a prompt") };
        assert_eq!((&command[split.name], &command[split.prompt]), (name, prompt), "{command:?}");
    }
    for command in ["/compact", "/clear", "/context", "/swarm", "/swarm  \n", "/model opus", "/effort high", "/rename better name"] {
        assert_eq!(prompted(command), None, "{command:?} draws on one line");
    }
    for command in ["/compact keep the auth bits", "/add-dir /work/other", "swarm audit it", "/ audit it", ""] {
        assert_eq!(prompted(command), None, "{command:?} draws on one line");
    }
}

#[test]
fn a_command_prints_nothing_for_an_empty_output_or_compacts_compacted() {
    use super::command::output;
    assert_eq!(output("/model opus", Some("  Set model to opus\n")), Some("Set model to opus"));
    assert_eq!(output("/clear", Some(" \n")), None);
    assert_eq!(output("/compact", Some("Compacted")), None);
    assert_eq!(output("/compact keep the auth bits", Some("Compacted")), None);
    assert_eq!(output("/context", Some("Compacted")), Some("Compacted"));
    assert_eq!(output("/compact-notes", Some("Compacted")), Some("Compacted"), "another command named like it");
    assert_eq!(output("/swarm audit", None), None);
}

#[test]
fn a_file_links_line_comes_off_before_its_escapes_are_decoded() {
    let (cwd, home) = (Some("/work/app"), Some("/Users/me"));
    let file = |p: &str| Some(Target::File(PathBuf::from(p)));
    assert_eq!(target("file:///work/app/a%23b.rs#L4", cwd, home), file("/work/app/a#b.rs"), "an escaped # is part of the name");
    assert_eq!(target("file:///work/app/a%3A12.rs:7", cwd, home), file("/work/app/a:12.rs"));
    assert_eq!(super::paths::line_in("file:///work/app/a%23b.rs#L4"), Some(4));
    assert_eq!(super::paths::line_in("src/lib.rs:12:3"), Some(12));
}
