use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;

use super::MessageContent;

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct AttachmentEvent {
    #[serde(default)]
    pub uuid: Option<Uuid>,
    #[serde(default, rename = "parentUuid")]
    pub parent_uuid: Option<Uuid>,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub attachment: serde_json::Value,
}

impl AttachmentEvent {
    /// Whether this is a prompt or notice delivered while Claude worked, which no user line repeats.
    pub fn is_queued_prompt(&self) -> bool {
        self.attachment.get("type").and_then(|t| t.as_str()) == Some("queued_command")
    }

    /// A queued prompt's content, in the shapes a user line's takes.
    pub fn queued_prompt(&self) -> Option<MessageContent> {
        let prompt = self.attachment.get("prompt").filter(|_| self.is_queued_prompt())?;
        MessageContent::deserialize(prompt).ok()
    }
}
