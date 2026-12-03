//! Message previews: one-line snippets of chosen messages, for views that show a message without opening its session
//! (the bookmarks browser).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePreview {
    /// The message line that was asked for.
    pub message_uuid: String,
    /// `user` or `assistant`, when the store can tell; core's previews of a real file carry no role.
    pub role: Option<String>,
    /// One line of the message's text (or its tool call), at most `naming::TITLE_MAX_CHARS` long.
    pub text: String,
    pub at_ms: Option<i64>,
}
