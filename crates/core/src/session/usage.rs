//! Token usage counted once per API message.

use std::collections::HashMap;

use super::event::{AssistantEvent, Usage};

impl AssistantEvent {
    /// The context window this reply's request filled. Claude Code also writes all-zero usage mid-reply and on
    /// `<synthetic>` lines, which measure nothing and must not replace the last real figure.
    pub fn context_tokens(&self) -> Option<u64> {
        let real = self.message.model.as_deref() != Some("<synthetic>");
        self.message.usage.as_ref().map(Usage::context).filter(|&n| n > 0 && real)
    }
}

/// Input, output, cache-write and cache-read tokens.
pub type Tokens = [u64; 4];

/// Token usage counted once per API message. Claude Code writes one line per content block and repeats the message's
/// usage on each, and a line written while the reply still streams carries only part of it, so a message counts at
/// the most any of its lines says, field by field.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageOnce {
    most: HashMap<String, Tokens>,
}

impl UsageOnce {
    /// What `a`'s usage adds to the total; `None` when it reports none.
    pub fn take(&mut self, a: &AssistantEvent) -> Option<Tokens> {
        let u = a.message.usage.as_ref()?;
        let line = [u.input_tokens, u.output_tokens, u.cache_creation_input_tokens, u.cache_read_input_tokens];
        Some(self.line(a.message.id.as_deref(), line))
    }

    /// What a line of message `id` reporting `tokens` adds to the total: how far it raises the message's most so far,
    /// or all of it when the line names no message. Summed over a message's lines, that is its most.
    pub fn line(&mut self, id: Option<&str>, tokens: Tokens) -> Tokens {
        let Some(id) = id else { return tokens };
        let Some(most) = self.most.get_mut(id) else {
            self.most.insert(id.to_string(), tokens);
            return tokens;
        };
        let mut added = [0; 4];
        for ((most, added), n) in most.iter_mut().zip(&mut added).zip(tokens) {
            *added = n.saturating_sub(*most);
            *most = (*most).max(n);
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(lines: &[(Option<&str>, Tokens)]) -> Tokens {
        let mut once = UsageOnce::default();
        let mut sum = [0; 4];
        for (id, tokens) in lines {
            for (s, n) in sum.iter_mut().zip(once.line(*id, *tokens)) {
                *s += n;
            }
        }
        sum
    }

    #[test]
    fn a_message_counts_at_the_most_its_lines_say_not_its_first_streaming_line() {
        let partial = [10, 65, 5, 1000];
        let whole = [10, 9_546, 5, 1000];
        assert_eq!(total(&[(Some("m1"), partial), (Some("m1"), whole), (Some("m1"), whole)]), whole);
        assert_eq!(total(&[(Some("m1"), whole), (Some("m1"), partial)]), whole, "a later, smaller line takes nothing back");
    }

    #[test]
    fn each_field_takes_its_own_most() {
        assert_eq!(total(&[(Some("m1"), [7, 3, 0, 0]), (Some("m1"), [2, 40, 0, 9])]), [7, 40, 0, 9]);
    }

    #[test]
    fn messages_add_up_and_a_line_with_no_id_always_counts() {
        assert_eq!(total(&[(Some("m1"), [1, 2, 3, 4]), (Some("m2"), [1, 2, 3, 4]), (None, [1, 1, 1, 1]), (None, [1, 1, 1, 1])]), [4, 6, 8, 10]);
    }
}
