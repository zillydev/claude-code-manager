//! Message previews over the fake's files: each asked message's turn as one line, its text before any tool call, as
//! core previews a real file.

use ccm_domain::backend::MessagePreview;
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_domain::naming::truncate_title;
use ccm_domain::{Event, SessionId};

use super::Store;

impl Store {
    /// `Command::MessagePreviews`: in the order asked, leaving out a message no turn of `session` holds.
    pub(in crate::fake) fn previews(&self, session: &SessionId, messages: &[String]) -> Event {
        let turns = self.disk.turns(session);
        let holding = |m: &String| turns.iter().find(|t| t.uuid == *m || t.uuids.contains(m));
        let previews = messages.iter().filter_map(|m| preview(m, holding(m)?)).collect();
        Event::MessagePreviews { session: session.clone(), previews }
    }
}

fn preview(message: &str, turn: &Turn) -> Option<MessagePreview> {
    let (role, text) = match &turn.kind {
        TurnKind::User { text, .. } => ("user", text.clone()),
        TurnKind::Command { command, .. } => ("user", command.clone()),
        TurnKind::Bash { command, .. } => ("user", format!("! {command}")),
        TurnKind::Assistant { blocks, .. } => {
            let said = blocks.iter().find_map(|b| if let Block::Text { text } = b { Some(text.clone()) } else { None });
            let called = || {
                blocks
                    .iter()
                    .find_map(|b| if let Block::ToolCall { name, summary, .. } = b { Some(format!("{name} {summary}")) } else { None })
            };
            ("assistant", said.or_else(called)?)
        }
        _ => return None,
    };
    let text = truncate_title(&text);
    (!text.is_empty()).then(|| MessagePreview { message_uuid: message.to_owned(), role: Some(role.to_owned()), text, at_ms: turn.at_ms })
}
