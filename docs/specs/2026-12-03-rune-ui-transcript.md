# Rune client Phase 3B: the transcript

Slice 2 of `2026-12-03-rust-rune-plan.md` (§6, Phase 3B): the open session's transcript in `client/`, matching the Tauri app's look (`crates/app/frontend/src/components/{Transcript,ToolCall,…}.tsx`, `index.css`) on Phase 3A's tokens.

## Problem

The main pane draws a header over an empty `reading-column`. Nothing opens a transcript (`OpenTranscript` is sent only by a test), deltas drop late tool results, and there is no find bar, mark lane, lineage tree, fork, bookmark toggle or Copy as image. Without these the Rune client cannot replace the Tauri transcript.

## Non-goals

- The composer, live host streaming cards, queue/steer, question and permission cards (Phase 3C). The transcript renders the file's turns and the live tail's `TranscriptDelta`s only.
- Remembered scroll positions per session, persisted find toggles (find options live per window for the window's life), and rune-kit `mermaid`/`math`.
- Changing the dev profile or `scripts/profiles.sha256`. That needs the user's sign-off; if a perf gate cannot pass without it, the numbers are reported instead.
- Inline subagent transcripts (the `subagent-view-inline` prototype screenshot has no code in the Tauri app).

## Decisions

- **Scale.** Phase 3A's spacing, radii and font scale stay (one Tailwind unit ≈ 4 pt there). A transcript-specific Tauri measure with no 3A step becomes a new named token at the Tauri pt value: the 784 pt centred column, the 75 % user bubble, the 300 pt body box, the lane width and the jump-button offsets.
- **Markdown.** `rune_kit::Markdown`, styled per theme through `MarkdownStyle` from `tokens`. Each returned `El` gets `.selection_group(false)` so one drag crosses rows; an L3 drag test guards this. `★ Insight` blocks are pre-split into a callout like `MarkdownBlock.tsx`; inline-code paths in replies and command output render as file links (`code_link`), while tool bodies, task reports and peer messages keep inline code as code (Tauri `PlainMarkdown`); `on_link` opens web links and reveals files. A reply's Markdown image of a local file (`PathImage.tsx`) draws its picture with its path to copy under it, a loading box, or why it cannot show (through rune-kit's `images`/`image_frame`, handed a blank picture its frame replaces); the image paths in a paragraph's inline code draw thumbnails under the reply when they read. Files are read once app-wide through `Command::ReadImage` unless a tool returned them as saved screenshots. A quote's rule is its frame's left border (rune-kit's rule is a leaf as tall as the quote, which the scroll anchor would hold in place of the text in view).
- **Diffs.** `rune_kit::diff::DiffView` (Myers, word ranges, syntax) for Claude `Edit`/`Write`/`MultiEdit`/`bashEditDiff` and Agy `edit_file`/`replace_file_content`/`multi_replace_file_content`/`write_file`/`write_to_file`. The `Kit` it draws with comes from ccm tokens, with the palette's added and deleted colours as its hues: one hue draws a side's wash, bar and line numbers, so the bar and numbers are Tauri's marker colours. Its height is definite: `min(the view's rows, the mode's cap)` (its header, a line height per line, a folded row per gap), and the box is never auto-height. Each `DiffState` carries a window-unique id into its rows' memo version, since `DiffView` memoises rows by their in-diff key alone. It looks unlike Tauri's diff rows in these ways, each fixed in rune-kit at its pinned rev: line-number gutters with a 3-pt bar in the side's hue; a 44-pt file header row holding the Tauri heading line on the box's fill; folded lines as `N unchanged lines` in the interface face on a faint separator tint, where Tauri writes `⋯ line N` in italics; line washes at rune-kit's fixed 13 % (dark) or 10 % (light) of the hue in OKLab, a few channel units fainter than Tauri's 14 % (a hue matching it falls outside sRGB); and changed words at rune-kit's own strength over that. A reply's triple-backtick `diff` fence is rune-kit Markdown's: coloured lines with no fill, with `@@` and the `---`/`+++` file lines in one hunk colour, where Tauri draws the file lines in the comment colour.
- **Cards.** A pure card model (`ccm-ui/src/transcript/cards/`, no Rune elements; `serde_json` added to `ccm-ui`; a diff is rune-kit's diff model, so its rows are the ones `DiffView` draws) turns a `Block::ToolCall` into a card: header summary, chips, an input body (shell, diff, checklist, brief, question, pretty JSON) and a result body (text, ANSI, error, images, file changes). Find searches the same drawn text, so highlights land on what is drawn.
- **Find.** The domain `Matcher` runs over each row's drawn segments: card segments, and Markdown's rendered text (`rune_kit::markdown::Rendered`) with source ranges. Each match paints where an element draws it: a piece from an offset, a slice of it (an answer bubble's rows, a long peer's preview), or a collapsed `∴`'s first rendered line. `DiffView` paints no ranges in its code lines, so a diff's file heading paints its matches and the active match on a diff line selects that line and lands it mid-box. A matched collapsed body auto-expands and a matched clamped one lifts; clicking its `▾` overrides the auto-expand for that body until find's active match moves off the row, and its `show less` clamps it until find stops holding it. A global-find hit opens the bar on the query's free text, its active match the first in the hit's turn (`start_match_index`); a search with nothing new keeps the active match.
- **Branch banners.** With `Transcript.branch` set, a frozen banner says "Showing a branch this session rewound away from." and offers **Back to current branch** (a reopen with `branch: None`). A jump target missing from the drawn turns shows "That message is hidden by {mode} mode." with a mode reset when the mode hides it. Otherwise it shows "That message is on a branch this session rewound away from." with **Show this branch** (reopen with `branch: Some(uuid)`).
- **Ticks and ruler.** `virtual_rows` reports no tops for unbuilt rows. The transcript keeps its own per-row height cache: measured heights from built rows' layout, a per-kind estimate otherwise (read once per row revision), its tops summed again only when the rows or a measure change. Tick and ruler fractions come from it, and ticks settle as rows are measured.
- **Copy as image.** A turn is rebuilt by the same row builders in a second headless `Runtime` on a worker thread. They are pure functions of a row model, a `RowCtx` and an `Embed`, never `&State`. The `Embed` builds each `DiffView`, since `DiffView` binds to the state that holds its `DiffState`. On screen that is the window's state. The copy passes its own `Embed` over the same diffs, so a copied turn's diffs draw as the screen's do. It is rendered through `rune::render::{Gpu, Renderer, Offscreen}` with 16 pt padding on the transcript background and no hover chrome, then copied with `ClipboardImage::from_rgba` and `Tx::copy_rich_then`, whose answer (taken, or refused by the clipboard) is what the turn shows. Scale is `min(2, 16384 / height)`, and below 0.5 the copy fails with "Message too tall to capture". The state starts the worker through the `Draw` the app hands `Shared`, so it never names the views.
- **Selection.** Bodies (user text, Markdown, card bodies) are selectable in one scroll-level group, each surface with its own `selection_color`. Labels (times, model names, tool names, buttons) are not selectable.
- **Domain.** These are additive, serde-defaulted changes, each with a test:
  - `Block::Thinking { summarized }`. `keep.rs` hides summarized thinking where `narration` is `Hidden`, and a reply left with nothing drops out.
  - `TurnKind::TaskNotification { status, summary }`.
  - `TurnKind::Bash { stderr }`.
  - `jump::locate(uuid, all, drawn) -> Drawn | ModeHidden | OffPath`.
  - `marks::bookmark_toggles`.
  - A stable row key: `sent_as`, then `uuid`.

## State and invariants

`State.transcript` becomes a `TranscriptView` (its own module tree under `state/transcript/`). It holds:

- `view` (the live `OpenTranscript` number) and the `Transcript`.
- `version`: it bumps whenever the rows change (a turn, fold, mode, find, mark or chip), and `virtual_rows_version` reads it.
- `rows`: the flattened row models under the mode.
- `folds`: user overrides keyed by `(turn uuid, block, part)`.
- The find bar: a `TextEdit`, `FindOpts`, the tools toggle, matches, the active index and any error.
- The height cache.
- The pending scroll target, pending fork and lightbox.

- **I1 One open per window.** Showing a session sends `CloseTranscript` for the old view and `OpenTranscript` with a fresh view. An event for any other view is dropped.
- **I2 Deltas are exact.** `delta.turns` replace from `from`, `delta.results` settle their tool calls, and folding the same delta twice changes nothing (property test).
- **I3 Rows are a pure function** of `(turns, mode, folds, find reveal, marks)`: unit-tested without Rune. A row's key never changes for the same turn across a delta.
- **I4 Sticky bottom.** Pinned at the bottom, a growing last turn keeps the bottom in view. Scrolled up, nothing moves (0 px drift for the first visible row's first visible block).
- **I5 Anchor.** A width change (resize, sidebar toggle or collapse) keeps the first visible block's top within 0.5 pt. `paint_keep_mismatches() == 0` after. A width change rebuilds only rows that may hold a table, and reads no Markdown source's breaks, runs or table widths again. A mode switch keeps the row at the top of the view (or, hidden, the next row the mode keeps) where it was; at the bottom the view stays there.
- **I6 Find.** The match count and the active match are the same whatever the scroll position. ⌘G past the last wraps. Every button in the bar has `preserve_focus_on_press(true)`, so the field keeps focus.
- **I7 Jump buttons** mount only while the list scrolls and the reader is away from that end; they are unmounted, not transparent, otherwise.
- **I8 Marks.** ⌘]/⌘[ step through `marks::step_target` and wrap. The lane hides on a branch view and when there are no marks.
- **I9 Escape order.** Modal (lightbox, lineage) → menu/popover → find bar → stop. The find field keeps Escape while it has focus.
- **I10 Fork.** Only the window that asked opens the fork named by `Event::Forked`.

## Layout

The main pane is a column:

1. The header.
2. The find bar, when open.
3. The banners.
4. The scroll, with the mark lane pinned over its right edge just left of its bar (the scroll's right padding grows by the lane while it shows, as Tauri's does) and find's ruler over the bar while find has matches.

The scroll holds the reading column (centred at the column token, or the pane's width). Inside it is `virtual_rows` with `ScrollSpec::stick_bottom()` (Rune follows the bottom only while the scroll shows it, so a reader scrolled up or a landing elsewhere is not pulled down), `scroll_anchor()`, `selection_group(true)` and row gaps as wrapper padding. User turns sit right in a bubble no wider than 75 % (`.shrink()`, never `grow` + `min_w(0)`). Assistant turns run full width on the left. ↑/↓ jump buttons float at the scroll's bottom right. Files stay ≤ 400 lines and every literal lives in `tokens/`.

## Verification

- L1 and L2: the domain additions (thinking visibility, `jump::locate`, `bookmark_toggles`, row keys) and the fixture changes, under `cargo test -p ccm-domain` and `-p ccm-core`.
- Fixtures:
  - **`cards`** (new) holds a Claude session and an Agy session with every turn kind and tool card: images, narration, file changes, answered questions, all peer kinds, error results and several models and efforts.
  - **`torture-formatting`** gains deeply nested quotes and lists, wide GFM tables, a huge diff, long unbroken URLs, RTL prompts and a 2,000-turn session.
  - **`long-session`** gains bookmarks and forks for the lane.
- L3 in process (`cargo test -p ccm-ui`, under the sampler):
  - lifecycle and delta folding;
  - every card in pictures;
  - modes and ⌘⇧D;
  - the find bar's keys, toggles, editable counter, ↗ hand-off, focus-preserving buttons and the ▾ override;
  - the ruler;
  - lane ticks and ⌘]/⌘[;
  - the jump buttons;
  - branch banners;
  - the lineage overlay;
  - fork from the context menu and ⋯;
  - the bookmark toggle;
  - Copy as image (a PNG on the memory clipboard, no hover chrome);
  - the lightbox;
  - drag-select across rows with ⌘C.
- Gates (`tests/l3/transcript_gates/` plus `tests/perf/scroll.rs`, `#[ignore]`d in its own binary and run by `make perf-client`):
  - fast-scroll over `long-session` and the 2,000-turn torture session at 1/120 s gives `p90 < 8 ms`, with the distance moved within 1 % and every row passed presented;
  - 0 px drift (within 0.5 pt on every frame) across a resize and a sidebar toggle and drag, and a resize at the bottom stays there;
  - `set_paint_keep_strict(true)` holds throughout, a fractional fast scroll over the cards and torture included;
  - one drag from a bubble through Markdown and a card's bodies into the next bubble copies every body and no label;
  - the picture matrix adds transcript cases (`cards` Claude and Agy, `torture-formatting`, `long-session` with find and lane, branch, lineage, lightbox) in dark and light at 1280×800 and 820×560, with the layout invariants extended to transcript rows and a negative test.
- `scripts/app-tests.sh` (`windows=0`): a walk opening a session with ⌘F, ⌘⇧D and ⌘] through `--script`, and a `--snap` of `cards`.
- Also: `check-structure.sh`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo fmt --check`, `python3 -B scripts/check`, and `make test` at the root.
