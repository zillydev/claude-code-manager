//! A Claude session carrying screenshots inline, as a pasted or captured one lands in the session file: a prompt with
//! a wide strip, a short wide crop, a tall portrait, a square, an icon-sized image and a sliver of a portrait, and a
//! tool result with another wide strip. And one whose reply names PNG files on disk the way an agent writes them, a
//! `file://` link in a paragraph and a bare path in a list item; and one naming them relative to its folder, beside
//! example paths no file is at; and one whose prompts are images with no text, with blank text and with words. Built
//! at test time, since a captured screenshot is megabytes of base64.

use std::path::Path;
use std::sync::OnceLock;

use base64::Engine as _;
use rune::ClipboardImage;
use serde_json::json;

use super::Seed;
use super::fixtures::write_session;

/// The prompt's images in pixels: a 2000×405 window strip, a 474×140 crop, a tall portrait, a square, an icon and a
/// portrait so narrow its capped width is under the 28-point target.
pub const PROMPT_SHOTS: [(u32, u32); 6] = [(2000, 405), (474, 140), (600, 1400), (512, 512), (40, 24), (100, 1000)];
/// The tool result's images: a 2000×405 window strip and an icon.
pub const RESULT_SHOTS: [(u32, u32); 2] = [(2000, 405), (40, 24)];
/// The prompt's text, to find it by.
pub const PROMPT: &str = "Here are the screenshots of the broken layout.";

/// The session's name among the fixtures' ids.
pub const NAME: &str = "screenshots";

const ID: &str = "5c2ee7a1-0d1b-4c39-9a51-3e0f6b2a7d10";

/// The image-links session's name among the fixtures' ids.
pub const LINKS: &str = "image-links";
/// Its reply's opening paragraph, to find it by; a list linking one file and naming the other bare follows it, and a
/// closing paragraph that names the bare one again and links by reference.
pub const LINKS_REPLY: &str = "Here is the settings pane";
/// The list item naming the bare file, and the closing paragraph's opening.
pub const LINKS_ITEM: &str = "Saved the narrow one";
pub const LINKS_CLOSING: &str = "Both keep the toolbar pinned";
/// Where the closing paragraph's reference link goes, defined at the reply's end.
pub const LINKS_SPEC: &str = "https://example.com/spec";
/// A second reply's opening: a wide table, an Insight callout naming the bare file, and a closing paragraph naming the
/// linked one in inline code, whose opening this is.
pub const LINKS_MIXED: &str = "The measurements per column";
pub const LINKS_MIXED_CLOSING: &str = "And the wide one again:";
/// The file its reply links to (`link shot.png`, its space percent-encoded in the link) and the one it names bare.
pub const LINK_SHOT: (u32, u32) = (640, 400);
pub const BARE_SHOT: (u32, u32) = (300, 420);

const LINKS_ID: &str = "7d3f5b20-61c4-4e8a-b0a9-2c4d6e8f1a35";

/// The relative-images session's name among the fixtures' ids, and its reply's two paragraphs' openings: the first
/// names the bare file in inline code and links the other by a `./` path, then names `RELATIVE_MISSING`; the second
/// names the bare file again as `./shots/bare.png`.
pub const RELATIVE: &str = "relative-images";
pub const RELATIVE_REPLY: &str = "Fixed the settings pane";
pub const RELATIVE_AGAIN: &str = "The narrow one again";
/// The example paths its reply names, in inline code and by a link, that no file is at.
pub const RELATIVE_MISSING: [&str; 2] = ["screenshots/next-run.png", "screenshots/dark.png"];

const RELATIVE_ID: &str = "3b9e1c47-8f2a-4d6b-a1c3-5e7f9b2d4a68";

/// The image-only session's name among the fixtures' ids: prompts as the composer sends them, an empty text block
/// before their images. Line 1 is two images and no text, line 3 an image under text of only spaces and newlines,
/// line 5 an image and one that cannot be decoded under `WORDED`; each answered.
pub const IMAGE_ONLY: &str = "image-only";
pub const IMAGE_ONLY_PROMPTS: [u32; 3] = [1, 3, 5];
pub const WORDED: &str = "And this one, with words.";

const IMAGE_ONLY_ID: &str = "9e4a2c61-3b7d-4f18-a5c2-7d1e8b3f6a90";

/// The steered-images session's name among the fixtures' ids, and the lines of its two prompts sent while Claude worked:
/// an image under `STEERED_WORDS`, and an image alone.
pub const STEERED: &str = "steered-images";
pub const STEERED_PROMPTS: [u32; 2] = [3, 5];
pub const STEERED_WORDS: &str = "forgot to attach image";

const STEERED_ID: &str = "c4f7a1d2-6e58-4b93-8d0a-1f2b3c4d5e6f";

/// Lays the session out under `dir` as `fixtures::lay_out` lays out a fixture; its id.
pub fn image_session(dir: &Path) -> String {
    static RAW: OnceLock<String> = OnceLock::new();
    let raw = RAW.get_or_init(raw_session);
    write_session(ID, "/work", None, raw, dir);
    ID.to_owned()
}

/// `seed` on a copy of the fixtures that holds the session too.
pub fn with_screenshots(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(NAME.into(), image_session(root)))
}

/// `seed` on a copy of the fixtures that holds the image-links session and the two files it names.
pub fn with_image_links(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(LINKS.into(), links_session(root)))
}

/// `seed` on a copy of the fixtures that holds the relative-images session and the two files it names in its folder.
pub fn with_relative_images(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(RELATIVE.into(), relative_session(root)))
}

/// `seed` on a copy of the fixtures that holds the image-only session.
pub fn with_image_only(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(IMAGE_ONLY.into(), image_only_session(root)))
}

/// `seed` on a copy of the fixtures that holds the steered-images session.
pub fn with_steered_images(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(STEERED.into(), steered_session(root)))
}

fn steered_session(dir: &Path) -> String {
    let queued = |prompt: serde_json::Value| json!({ "type": "attachment", "attachment": { "type": "queued_command", "prompt": prompt, "commandMode": "prompt", "origin": { "kind": "human" } } });
    let reply = |id: &str, text: &str| json!({ "type": "assistant", "message": { "id": id, "role": "assistant", "model": "claude-opus-5-5", "content": [{ "type": "text", "text": text }] } });
    let [worded, alone] = STEERED_PROMPTS;
    let asked = json!({ "type": "user", "message": { "role": "user", "content": "The counts here should leave out sub-todos." } });
    let raw = [
        line(STEERED_ID, 1, None, asked),
        line(STEERED_ID, 2, Some(1), reply("msg_asked", "Looking at how the headings count.")),
        line(STEERED_ID, worded, Some(2), queued(json!([{ "type": "text", "text": STEERED_WORDS }, image(474, 140, 1)]))),
        line(STEERED_ID, worded + 1, Some(worded), reply("msg_worded", "That is the repo heading.")),
        line(STEERED_ID, alone, Some(worded + 1), queued(json!([image(512, 512, 3)]))),
        line(STEERED_ID, alone + 1, Some(alone), reply("msg_alone", "And that is the picker.")),
    ]
    .join("\n")
        + "\n";
    write_session(STEERED_ID, "/work", None, &raw, dir);
    STEERED_ID.to_owned()
}

fn image_only_session(dir: &Path) -> String {
    let user = |text: &str, shots: &[((u32, u32), usize)]| {
        let mut content = vec![json!({ "type": "text", "text": text })];
        content.extend(shots.iter().map(|&((w, h), tint)| image(w, h, tint)));
        json!({ "type": "user", "message": { "role": "user", "content": content } })
    };
    let reply = |id: &str, text: &str| json!({ "type": "assistant", "message": { "id": id, "role": "assistant", "model": "claude-opus-5-5", "content": [{ "type": "text", "text": text }] } });
    let [alone, blank, worded] = IMAGE_ONLY_PROMPTS;
    let raw = [
        line(IMAGE_ONLY_ID, alone, None, user("", &[((474, 140), 1), ((512, 512), 3)])),
        line(IMAGE_ONLY_ID, alone + 1, Some(alone), reply("msg_alone", "Both show the toolbar cut off at the right.")),
        line(IMAGE_ONLY_ID, blank, Some(alone + 1), user(" \n\n  ", &[((2000, 405), 0)])),
        line(IMAGE_ONLY_ID, blank + 1, Some(blank), reply("msg_blank", "The same strip, wider.")),
        line(IMAGE_ONLY_ID, worded, Some(blank + 1), unreadable(user(WORDED, &[((474, 140), 4)]))),
        line(IMAGE_ONLY_ID, worded + 1, Some(worded), reply("msg_worded", "That one is fixed.")),
    ]
    .join("\n")
        + "\n";
    write_session(IMAGE_ONLY_ID, "/work", None, &raw, dir);
    IMAGE_ONLY_ID.to_owned()
}

/// `line` with an image block whose bytes are no PNG at the end of its content.
fn unreadable(mut line: serde_json::Value) -> serde_json::Value {
    let data = base64::engine::general_purpose::STANDARD.encode(b"not a png");
    let block = json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": data } });
    if let Some(content) = line["message"]["content"].as_array_mut() {
        content.push(block);
    }
    line
}

/// Writes the two PNG files the image sessions name under `dir`'s `work/shots/`; that folder.
fn shot_files(dir: &Path) -> std::path::PathBuf {
    let shots = dir.join("work/shots");
    std::fs::create_dir_all(&shots).unwrap_or_else(|e| panic!("{}: {e}", shots.display()));
    for (name, (w, h), tint) in [("link shot.png", LINK_SHOT, 1), ("bare.png", BARE_SHOT, 3)] {
        let at = shots.join(name);
        std::fs::write(&at, png(w, h, tint)).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    }
    shots
}

fn relative_session(dir: &Path) -> String {
    shot_files(dir);
    let [next, dark] = RELATIVE_MISSING;
    let text = format!(
        "{RELATIVE_REPLY}: the narrow one is `shots/bare.png`, the wide one [link shot.png](./shots/link%20shot.png). \
The next run will write `{next}` and [the dark one]({dark}).\n\n{RELATIVE_AGAIN} as `./shots/bare.png`."
    );
    let raw = [
        line(RELATIVE_ID, 1, None, json!({ "type": "user", "message": { "role": "user", "content": "Where are the shots?" } })),
        line(
            RELATIVE_ID,
            2,
            Some(1),
            json!({ "type": "assistant", "message": { "id": "msg_rel", "role": "assistant", "model": "claude-opus-5-5", "content": [{ "type": "text", "text": text }] } }),
        ),
    ]
    .join("\n")
        + "\n";
    write_session(RELATIVE_ID, "/work", None, &raw, dir);
    RELATIVE_ID.to_owned()
}

fn links_session(dir: &Path) -> String {
    let shots = shot_files(dir);
    let shots = shots.display();
    let text = format!(
        "{LINKS_REPLY} after the fix, wide and narrow:\n\n- The wide one: [link shot.png](file://{shots}/link%20shot.png#L1).\n\
- {LINKS_ITEM} to {shots}/bare.png.\n\n{LINKS_CLOSING}, as [the spec][spec] asks, while the list scrolls; \
`{shots}/bare.png` shows it at 300 points.\n\n[spec]: {LINKS_SPEC}"
    );
    let assistant = |id: &str, text: String| json!({ "type": "assistant", "message": { "id": id, "role": "assistant", "model": "claude-opus-5-5", "content": [{ "type": "text", "text": text }] } });
    let user = |text: &str| json!({ "type": "user", "message": { "role": "user", "content": text } });
    let cols = 14;
    let row = |cell: &dyn Fn(usize) -> String| {
        let cells: Vec<String> = (0..cols).map(cell).collect();
        format!("| {cells} |", cells = cells.join(" | "))
    };
    let table =
        [row(&|i| format!("Measurement {i}")), row(&|_| "---".to_owned()), row(&|i| format!("value {i} with some width"))].join("\n");
    let mixed = format!(
        "{LINKS_MIXED}:\n\n{table}\n\n`★ Insight ─────────────────────────────────────`\n- The narrow layout: {shots}/bare.png\n\
`─────────────────────────────────────────────────`\n\n{LINKS_MIXED_CLOSING} `{shots}/link shot.png`."
    );
    let raw = [
        line(LINKS_ID, 1, None, user("Show me the settings pane.")),
        line(LINKS_ID, 2, Some(1), assistant("msg_links", text)),
        line(LINKS_ID, 3, Some(2), user("And the measurements?")),
        line(LINKS_ID, 4, Some(3), assistant("msg_mixed", mixed)),
    ]
    .join("\n")
        + "\n";
    write_session(LINKS_ID, "/work", None, &raw, dir);
    LINKS_ID.to_owned()
}

/// Line `n` of session `id`, after line `parent`.
pub(super) fn line(id: &str, n: u32, parent: Option<u32>, body: serde_json::Value) -> String {
    let mut v = json!({
        "uuid": uuid(n),
        "parentUuid": parent.map(uuid),
        "isSidechain": false,
        "timestamp": format!("2026-12-06T10:00:0{n}.000Z"),
        "sessionId": id,
        "cwd": "/work",
        "version": "2.1.337",
        "userType": "external",
    });
    if let (Some(v), Some(body)) = (v.as_object_mut(), body.as_object()) {
        v.extend(body.clone());
    }
    v.to_string()
}

fn raw_session() -> String {
    let line = |n: u32, parent: Option<u32>, body: serde_json::Value| line(ID, n, parent, body);
    let mut prompt = vec![json!({ "type": "text", "text": PROMPT })];
    prompt.extend(PROMPT_SHOTS.iter().enumerate().map(|(i, &(w, h))| image(w, h, i)));
    let assistant = |content: serde_json::Value| json!({ "type": "assistant", "message": { "id": "msg_shots", "role": "assistant", "model": "claude-opus-5-5", "content": content } });
    let read = json!([{ "type": "tool_use", "id": "toolu_shot", "name": "Read", "input": { "file_path": "/work/shot.png" } }]);
    let shots: Vec<serde_json::Value> = RESULT_SHOTS.iter().enumerate().map(|(i, &(w, h))| image(w, h, 5 + i)).collect();
    let result = json!([{ "type": "tool_result", "tool_use_id": "toolu_shot", "content": shots }]);
    [
        line(1, None, json!({ "type": "user", "message": { "role": "user", "content": prompt } })),
        line(2, Some(1), assistant(read)),
        line(3, Some(2), json!({ "type": "user", "message": { "role": "user", "content": result } })),
        line(4, Some(3), assistant(json!([{ "type": "text", "text": "The wide strip is cut off at the right." }]))),
    ]
    .join("\n")
        + "\n"
}

/// Line `n`'s uuid in a generated session.
pub fn uuid(n: u32) -> String {
    format!("5c2ee7a1-0000-4000-8000-{n:012}")
}

/// A `w`×`h` PNG image block of `png`'s picture.
fn image(w: u32, h: u32, tint: usize) -> serde_json::Value {
    let data = base64::engine::general_purpose::STANDARD.encode(png(w, h, tint));
    json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": data } })
}

/// A `w`×`h` PNG: a checkerboard of 40-pixel squares, so a stretched thumbnail shows as oblong cells,
/// inside a 6-pixel frame, so a cropped one shows as a missing edge; tinted by `tint`.
pub fn png(w: u32, h: u32, tint: usize) -> Vec<u8> {
    const TINTS: [[u8; 3]; 6] = [[66, 133, 244], [52, 168, 83], [251, 188, 5], [171, 71, 188], [0, 172, 193], [255, 112, 67]];
    let [r, g, b] = TINTS[tint % TINTS.len()];
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let edge = x < 6 || y < 6 || x + 6 >= w || y + 6 >= h;
            let px = if edge {
                [234, 67, 53]
            } else if (x / 40 + y / 40) % 2 == 0 {
                [r, g, b]
            } else {
                [245, 245, 245]
            };
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
    }
    let png = ClipboardImage::from_rgba(w, h, &rgba).unwrap_or_else(|| panic!("a {w}×{h} PNG"));
    png.png().to_vec()
}

/// The answered-question session's name among the fixtures' ids: its question names the first of `MOCKS` and an
/// option's description the second, beside a path no file is at.
pub const ASKED: &str = "question-images";
const ASKED_ID: &str = "5b8f0d37-6c2e-4a91-9d14-e07a3c5b2f68";
/// The two mockups a question names, by path in their session's folder, and their pixels.
pub const MOCKS: [(&str, (u32, u32)); 2] = [("shots/mock-a.png", (640, 400)), ("shots/mock-b.png", (400, 900))];

/// `seed` on a copy of the fixtures that holds the answered-question session, and `hosted` moved to the same folder, so
/// a card waiting in it can name the same two files.
pub fn with_question_images(seed: Seed, hosted: &'static str) -> Seed {
    seed.copy(move |root, ids| {
        let work = root.join("work");
        std::fs::create_dir_all(work.join("shots")).unwrap_or_else(|e| panic!("{}: {e}", work.display()));
        for (tint, (name, (w, h))) in MOCKS.into_iter().enumerate() {
            std::fs::write(work.join(name), png(w, h, tint)).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        super::relocate(root, &ids[hosted], &work);
        ids.insert(ASKED.into(), asked_session(root));
    })
}

fn asked_session(dir: &Path) -> String {
    let [(a, _), (b, _)] = MOCKS;
    let question = format!("Which layout should the page get? Mockup: `{a}`");
    let input = json!({ "questions": [{ "question": question, "header": "Layout", "multiSelect": false, "options": [
        { "label": "Stacked", "description": format!("One column, as in `{b}`") },
        { "label": "Split", "description": "Two columns, not drawn yet: `shots/none.png`" },
    ] }] });
    let call = json!([{ "type": "tool_use", "id": "toolu_ask", "name": "AskUserQuestion", "input": input }]);
    let answered =
        format!("Your questions have been answered: \"{question}\"=\"Stacked\". You can now continue with these answers in mind.");
    let result = json!([{ "type": "tool_result", "tool_use_id": "toolu_ask", "content": answered }]);
    let assistant = |id: &str, content: serde_json::Value| json!({ "type": "assistant", "message": { "id": id, "role": "assistant", "model": "claude-opus-5-5", "content": content } });
    let user = |content: serde_json::Value| json!({ "type": "user", "message": { "role": "user", "content": content } });
    let raw = [
        line(ASKED_ID, 1, None, user("Mock up two layouts and ask me.".into())),
        line(ASKED_ID, 2, Some(1), assistant("msg_ask", call)),
        line(ASKED_ID, 3, Some(2), user(result)),
        line(ASKED_ID, 4, Some(3), assistant("msg_done", json!([{ "type": "text", "text": "Stacked it is." }]))),
    ]
    .join("\n")
        + "\n";
    write_session(ASKED_ID, "/work", None, &raw, dir);
    ASKED_ID.to_owned()
}
