//! Message previews through core's `message_previews`: one parse of the session's file for every asked message.

use std::collections::HashSet;

use ccm_domain::backend::MessagePreview;
use claude_code_manager_core::store::message_previews;
use uuid::Uuid;

use super::SessionFile;

/// `messages`' previews in the order asked; one that is no uuid, or that the file does not hold, is left out.
pub(super) fn previews(file: &SessionFile, messages: &[String]) -> Vec<MessagePreview> {
    let wanted: HashSet<Uuid> = messages.iter().filter_map(|m| Uuid::parse_str(m).ok()).collect();
    let found = message_previews(&file.path, &wanted);
    messages
        .iter()
        .filter_map(|m| {
            let preview = found.get(&Uuid::parse_str(m).ok()?)?;
            let at_ms = preview.ts.map(|t| t.timestamp_millis());
            Some(MessagePreview { message_uuid: m.clone(), role: None, text: preview.snippet.clone(), at_ms })
        })
        .collect()
}
