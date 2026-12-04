//! `cards`: a Claude session and an Agy session that between them hold every turn kind and every tool card the
//! transcript draws (inputs as each CLI writes them, results ok and failed, images, file changes, answered and open
//! questions, all three peer kinds), from several models at several efforts, so a picture test can target any card.

mod agy;
mod claude;
mod turns;

use ccm_domain::Provider;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::Block;
use serde_json::Value;

use super::ScenarioData;
use super::build::{Book, Scene};

/// A 48×32 checkerboard PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAIAAADbtmxLAAAAR0lEQVR42mOIWPYfK6p73o4V0Vo9w6iDRh006qAR56CBshiX+lEHjTpo1EEjz0GjJfWog0YdNOqg0fbQaNUx6qBRB41wBwEA7O67prJEjSgAAAAASUVORK5CYII=";

pub(super) fn png() -> ImageAttachment {
    ImageAttachment { media_type: "image/png".to_owned(), base64: PNG.to_owned() }
}

/// A call whose input the CLI wrote as `input`, answered by `output`.
fn call(book: &mut Book, name: &str, input: &Value, output: &str) -> Block {
    book.tool(name, &input.to_string(), output, false)
}

/// A call that failed with `output`.
fn failed(book: &mut Book, name: &str, input: &Value, output: &str) -> Block {
    book.tool(name, &input.to_string(), output, true)
}

/// The image files the Claude session's last reply names that the fake's disk holds.
const SHOTS_ON_DISK: [&str; 2] = ["/fake/shots/after.png", "/fake/shots/before.png"];

pub(super) fn cards() -> ScenarioData {
    let mut scene = Scene::new("cards");
    for path in SHOTS_ON_DISK {
        scene.image(path, png());
    }
    scene.session(0xe01, Provider::Claude, "Every Claude card", "core", claude::book(0xe01).turns());
    scene.session(0xe02, Provider::Agy, "Every Agy card", "core", agy::book(0xe02).turns());
    scene.finish()
}
