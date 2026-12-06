//! A Claude session carrying screenshots inline, as a pasted or captured one lands in the session file: a prompt with
//! a wide strip, a short wide crop, a tall portrait, a square, an icon-sized image and a sliver of a portrait, and a
//! tool result with another wide strip. Built at test time, since a captured screenshot is megabytes of base64.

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
/// The tool result's image.
pub const RESULT_SHOT: (u32, u32) = (2000, 405);
/// The prompt's text, to find it by.
pub const PROMPT: &str = "Here are the screenshots of the broken layout.";

/// The session's name among the fixtures' ids.
pub const NAME: &str = "screenshots";

const ID: &str = "5c2ee7a1-0d1b-4c39-9a51-3e0f6b2a7d10";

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

fn raw_session() -> String {
    let line = |n: u32, parent: Option<u32>, body: serde_json::Value| {
        let mut v = json!({
            "uuid": uuid(n),
            "parentUuid": parent.map(uuid),
            "isSidechain": false,
            "timestamp": format!("2026-12-06T10:00:0{n}.000Z"),
            "sessionId": ID,
            "cwd": "/work",
            "version": "2.1.337",
            "userType": "external",
        });
        if let (Some(v), Some(body)) = (v.as_object_mut(), body.as_object()) {
            v.extend(body.clone());
        }
        v.to_string()
    };
    let mut prompt = vec![json!({ "type": "text", "text": PROMPT })];
    prompt.extend(PROMPT_SHOTS.iter().enumerate().map(|(i, &(w, h))| image(w, h, i)));
    let assistant = |content: serde_json::Value| json!({ "type": "assistant", "message": { "id": "msg_shots", "role": "assistant", "model": "claude-opus-5-5", "content": content } });
    let read = json!([{ "type": "tool_use", "id": "toolu_shot", "name": "Read", "input": { "file_path": "/work/shot.png" } }]);
    let result = json!([{ "type": "tool_result", "tool_use_id": "toolu_shot", "content": [image(RESULT_SHOT.0, RESULT_SHOT.1, 5)] }]);
    [
        line(1, None, json!({ "type": "user", "message": { "role": "user", "content": prompt } })),
        line(2, Some(1), assistant(read)),
        line(3, Some(2), json!({ "type": "user", "message": { "role": "user", "content": result } })),
        line(4, Some(3), assistant(json!([{ "type": "text", "text": "The wide strip is cut off at the right." }]))),
    ]
    .join("\n")
        + "\n"
}

fn uuid(n: u32) -> String {
    format!("5c2ee7a1-0000-4000-8000-{n:012}")
}

/// A `w`×`h` PNG image block: a checkerboard of 40-pixel squares, so a stretched thumbnail shows as oblong cells,
/// inside a 6-pixel frame, so a cropped one shows as a missing edge; tinted by `tint`.
fn image(w: u32, h: u32, tint: usize) -> serde_json::Value {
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
    let data = base64::engine::general_purpose::STANDARD.encode(png.png());
    json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": data } })
}
