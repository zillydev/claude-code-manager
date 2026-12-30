//! The questions Codex asked without waiting that no prompt has followed, read off the transcript, so a session opened
//! again shows them as one chatted with does.

use ccm_domain::appearance::is_posted_ask;
use ccm_domain::backend::chat::AsyncQuestion;
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_domain::machines::request::OpenAsk;
use serde_json::Value;

/// The asks after the last prompt in `turns`, newest first.
pub fn open(turns: &[Turn]) -> Vec<OpenAsk> {
    let after = turns.iter().rev().take_while(|t| !matches!(t.kind, TurnKind::User { .. }));
    let blocks = after.filter_map(|t| if let TurnKind::Assistant { blocks, .. } = &t.kind { Some(blocks) } else { None });
    blocks.flat_map(|b| b.iter().rev()).filter_map(ask).collect()
}

fn ask(block: &Block) -> Option<OpenAsk> {
    let Block::ToolCall { id, name, input_json, .. } = block else { return None };
    if !is_posted_ask(name) {
        return None;
    }
    let input: Value = serde_json::from_str(input_json).ok()?;
    let questions = input.get("questions")?.as_array()?.iter().filter_map(|q| {
        let options = q.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        Some(AsyncQuestion { title: q.get("title")?.as_str()?.to_owned(), options: options.map(str::to_owned).collect() })
    });
    Some(OpenAsk { id: id.clone(), questions: questions.collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(kind: TurnKind) -> Turn {
        Turn {
            uuid: String::new(),
            uuids: Vec::new(),
            sent_as: None,
            merged_uuids: Vec::new(),
            message_ids: Vec::new(),
            fork_uuid: None,
            at_ms: None,
            kind,
        }
    }

    fn reply(asks: &[(&str, &str)]) -> Turn {
        let call = |(id, input): &(&str, &str)| Block::ToolCall {
            id: (*id).into(),
            name: "request_user_input_async".into(),
            summary: String::new(),
            input_json: (*input).into(),
            result: None,
            context_tokens: None,
        };
        let blocks = asks.iter().map(call).collect();
        turn(TurnKind::Assistant { model: None, effort: None, fast: None, blocks, context_tokens: None, block_times: Vec::new() })
    }

    #[test]
    fn only_asks_after_the_last_prompt_are_open_newest_first() {
        let prompt = || turn(TurnKind::User { text: "go".into(), images: Vec::new() });
        let one = r#"{"questions":[{"title":"One?","options":["a","b"]}]}"#;
        let free = r#"{"questions":[{"title":"Two?","options":null},{"options":["x"]}]}"#;
        let ids = |turns: &[Turn]| open(turns).into_iter().map(|a| a.id).collect::<Vec<_>>();
        let turns = [prompt(), reply(&[("old", one)]), prompt(), reply(&[("a", one), ("bad", "{")]), reply(&[("b", free)])];
        assert_eq!(ids(&turns), ["b", "a"]);
        assert_eq!(open(&turns)[0].questions, [AsyncQuestion { title: "Two?".into(), options: vec![] }], "no options is a free answer");
        assert!(ids(&turns[..3]).is_empty(), "a prompt followed it");
    }
}
