//! One line of an `agy` export (`transcript_full.jsonl`), and the lenient reading that keeps an odd field from costing
//! its step. [`super::payload`] rebuilds the same lines from the database for the steps an export lacks.

use chrono::{DateTime, Utc};
use serde::Deserialize;

use super::StepKind;

/// An image a step carries: a file its exported line names, or the bytes its database row holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Media {
    File(String),
    Inline { media_type: String, bytes: Vec<u8> },
}

/// A field read as its default when the export holds some other shape there: one odd field must not cost the step.
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).unwrap_or_default())
}

/// A list whose odd elements read as defaults in place, since a call is paired with its result by position.
pub(crate) fn lenient_each<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let items: Vec<serde_json::Value> = lenient(d)?;
    Ok(items.into_iter().map(|item| serde_json::from_value(item).unwrap_or_default()).collect())
}

/// Media as the paths or URIs listed, bare or inside an object.
fn media_refs<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Media>, D::Error> {
    let items: Vec<serde_json::Value> = lenient(d)?;
    let named = |item: &serde_json::Value| ["path", "uri"].iter().find_map(|k| item.get(k)?.as_str().map(str::to_string));
    Ok(items
        .into_iter()
        .filter_map(|item| match item {
            serde_json::Value::String(s) => Some(s),
            other => named(&other),
        })
        .map(Media::File)
        .collect())
}

/// One line of `transcript_full.jsonl`: a step as `agy` exports it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StepLine {
    pub step_index: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub source: String,
    #[serde(rename = "type", default, deserialize_with = "lenient")]
    pub kind: String,
    #[serde(default, deserialize_with = "lenient")]
    pub status: String,
    #[serde(default, deserialize_with = "lenient")]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "lenient")]
    pub content: String,
    #[serde(default, deserialize_with = "lenient")]
    pub thinking: String,
    #[serde(default, deserialize_with = "lenient")]
    pub model: String,
    #[serde(default, deserialize_with = "lenient")]
    pub input_tokens: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub cache_read_tokens: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub output_tokens: u64,
    #[serde(default, deserialize_with = "lenient_each")]
    pub tool_calls: Vec<ToolCallLine>,
    #[serde(default, deserialize_with = "lenient")]
    pub error: Option<String>,
    #[serde(default, deserialize_with = "media_refs")]
    pub media: Vec<Media>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ToolCallLine {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

impl StepLine {
    pub fn step_kind(&self) -> StepKind {
        StepKind::of_line(&self.kind)
    }

    /// The context window its request filled; 0 on a step agy is still writing.
    pub fn request(&self) -> u64 {
        self.input_tokens.saturating_add(self.cache_read_tokens)
    }
}

/// Call `each` with every whole line of the export, in file order. A last line still being written
/// is left for the next read. Returns the bytes consumed.
pub(crate) fn for_each_line<'de, T: Deserialize<'de>>(
    buf: &'de [u8],
    mut each: impl FnMut(T),
) -> u64 {
    let mut consumed = 0usize;
    for line in buf.split_inclusive(|b| *b == b'\n') {
        let whole = line.ends_with(b"\n");
        let text = line.trim_ascii();
        if !text.is_empty() {
            match serde_json::from_slice::<T>(text) {
                Ok(v) => each(v),
                Err(_) if !whole => break,
                Err(_) => {}
            }
        }
        consumed += line.len();
    }
    consumed as u64
}
