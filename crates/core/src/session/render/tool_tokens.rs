//! Per-tool-call context window growth: exact request-to-request deltas when one call ran alone, or
//! proportional attribution across parallel calls in the same step.

use std::ops::Range;

use serde::Serialize;

use super::RenderedBlock;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelUsage {
    pub model: String,
    pub turn_count: u32,
    /// Counts by reasoning effort, most used first; lines without one are left out.
    pub efforts: Vec<EffortUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EffortUsage {
    pub effort: String,
    pub turn_count: u32,
}

impl ModelUsage {
    /// Each model among `replies` (its model, and its effort when one was recorded), most used first.
    pub(crate) fn tally<'a>(replies: impl IntoIterator<Item = (&'a str, Option<&'a str>)>) -> Vec<ModelUsage> {
        let mut models: Vec<ModelUsage> = Vec::new();
        for (model, effort) in replies {
            let at = models.iter().position(|m| m.model == model).unwrap_or_else(|| {
                models.push(ModelUsage { model: model.to_owned(), turn_count: 0, efforts: Vec::new() });
                models.len() - 1
            });
            models[at].turn_count += 1;
            let Some(effort) = effort else { continue };
            match models[at].efforts.iter_mut().find(|e| e.effort == effort) {
                Some(e) => e.turn_count += 1,
                None => models[at].efforts.push(EffortUsage { effort: effort.to_owned(), turn_count: 1 }),
            }
        }
        for m in &mut models {
            m.efforts.sort_by(|a, b| b.turn_count.cmp(&a.turn_count).then_with(|| a.effort.cmp(&b.effort)));
        }
        models.sort_by_key(|m| std::cmp::Reverse(m.turn_count));
        models
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TokenBreakdown {
    pub input: u64,
    pub output: u64,
    pub cache_creation: u64,
    pub cache_read: u64,
}

/// Approximate bytes per token for tool payloads when splitting or falling back to an estimate.
pub const BYTES_PER_TOKEN: u64 = 3;
/// Approximate vision token weight per image returned by a tool call.
pub const IMAGE_TOKENS: u64 = 1_500;
const IMAGE_WEIGHT_BYTES: u64 = IMAGE_TOKENS * BYTES_PER_TOKEN;
/// Sibling assistant prose larger than this shares the step's delta instead of crediting it all to one call.
const EXACT_SIBLING_PROSE_MAX_BYTES: usize = 400;

/// How many tokens a tool call added to the context window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct ToolTokens {
    pub tokens: u64,
    /// `true` when measured unambiguously from the next request's context delta; `false` when split across
    /// parallel calls (or sibling prose) or estimated from payload size.
    pub exact: bool,
}

/// Payload metrics for one tool call in a step, used to weight proportional splits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallPayload {
    pub has_result: bool,
    pub input_bytes: usize,
    pub result_bytes: usize,
    pub images: usize,
}

/// Associative step-boundary metadata carried on an assistant turn while consecutive lines merge in
/// [`super::push_turn`] (and across incremental tail batches), so any batch split yields the same
/// per-call token attribution as a whole-file render.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepMeta {
    pub first_ctx: Option<u64>,
    pub first_end: usize,
    pub second_ctx: Option<u64>,
    pub multi_step: bool,
    pub open_start: usize,
    pub open_ctx: Option<u64>,
}

impl StepMeta {
    /// Metadata for a single unmerged assistant event of `blocks` blocks whose request filled `ctx`.
    pub fn single(blocks: usize, ctx: Option<u64>) -> Self {
        Self {
            first_ctx: ctx,
            first_end: blocks,
            second_ctx: None,
            multi_step: false,
            open_start: 0,
            open_ctx: ctx,
        }
    }

    /// Merges `next` (appended after `last_len` existing blocks) into `self`. Returns the block range
    /// and context delta of the step that just closed (or whose shared message just gained more blocks),
    /// if any.
    pub fn merge(
        &mut self,
        last_len: usize,
        same_message: bool,
        next: StepMeta,
    ) -> Option<(Range<usize>, Option<u64>)> {
        if same_message {
            let merged_end = last_len + next.first_end;
            let shared_ctx = self.open_ctx.or(next.first_ctx);
            let range_start = self.open_start;
            if !self.multi_step {
                self.first_ctx = self.first_ctx.or(next.first_ctx);
                self.first_end = merged_end;
                self.second_ctx = next.second_ctx;
                self.multi_step = next.multi_step;
            }
            if next.multi_step {
                let delta = positive_diff(shared_ctx, next.second_ctx);
                self.open_start = last_len + next.open_start;
                self.open_ctx = next.open_ctx;
                return Some((range_start..merged_end, delta));
            }
            self.open_ctx = next.open_ctx.or(self.open_ctx);
            None
        } else {
            let delta = positive_diff(self.open_ctx, next.first_ctx);
            let closed = self.open_start..last_len;
            if !self.multi_step {
                self.first_end = last_len;
                self.second_ctx = next.first_ctx;
                self.multi_step = true;
            }
            self.open_start = last_len + next.open_start;
            self.open_ctx = next.open_ctx;
            Some((closed, delta))
        }
    }
}

/// Positive growth from `before` to `after`; `None` when either request reported no usage or context shrank.
pub(crate) fn positive_diff(before: Option<u64>, after: Option<u64>) -> Option<u64> {
    let (b, a) = (before?, after?);
    (b > 0 && a > b).then(|| a - b)
}

/// Attributes a measured step `delta` across `calls` (and any large `sibling_prose_bytes`). Calls without a
/// result stay `None`, and when `delta` is absent or zero every call stays `None` (UI computes the `~` fallback).
pub fn attribute_step(
    calls: &[CallPayload],
    sibling_prose_bytes: usize,
    delta: Option<u64>,
) -> Vec<Option<ToolTokens>> {
    let Some(delta) = delta.filter(|&d| d > 0) else {
        return vec![None; calls.len()];
    };
    let settled = calls.iter().filter(|c| c.has_result).count();
    if settled == 0 {
        return vec![None; calls.len()];
    }
    if calls.len() == 1
        && calls[0].has_result
        && sibling_prose_bytes <= EXACT_SIBLING_PROSE_MAX_BYTES
    {
        return vec![Some(ToolTokens {
            tokens: delta,
            exact: true,
        })];
    }
    let prose_weight = if sibling_prose_bytes > EXACT_SIBLING_PROSE_MAX_BYTES {
        sibling_prose_bytes as u64
    } else {
        0
    };
    let weights: Vec<u64> = calls
        .iter()
        .map(|c| {
            if !c.has_result {
                return 0;
            }
            let text_bytes = c.input_bytes.saturating_add(c.result_bytes) as u64;
            let image_bytes = (c.images as u64).saturating_mul(IMAGE_WEIGHT_BYTES);
            text_bytes.saturating_add(image_bytes).max(1)
        })
        .collect();
    let total_weight: u64 = weights
        .iter()
        .copied()
        .sum::<u64>()
        .saturating_add(prose_weight);
    if total_weight == 0 {
        return vec![None; calls.len()];
    }
    calls
        .iter()
        .zip(weights)
        .map(|(c, w)| {
            if !c.has_result {
                return None;
            }
            let share = ((u128::from(delta) * u128::from(w) + u128::from(total_weight) / 2)
                / u128::from(total_weight))
            .max(1) as u64;
            Some(ToolTokens {
                tokens: share,
                exact: false,
            })
        })
        .collect()
}

/// Attributes `delta` across the tool calls inside `blocks`, counting sibling `RenderedBlock::Text` bytes.
pub(crate) fn attribute_blocks(blocks: &mut [RenderedBlock], delta: Option<u64>) {
    let mut prose_bytes = 0usize;
    let mut indices = Vec::new();
    let mut payloads = Vec::new();
    for (idx, block) in blocks.iter().enumerate() {
        match block {
            RenderedBlock::Text { text } => prose_bytes = prose_bytes.saturating_add(text.len()),
            RenderedBlock::ToolCall {
                input_full, result, ..
            } => {
                indices.push(idx);
                payloads.push(CallPayload {
                    has_result: result.is_some(),
                    input_bytes: input_full.to_string().len(),
                    result_bytes: result.as_ref().map_or(0, |r| r.text.len()),
                    images: result.as_ref().map_or(0, |r| r.images.len()),
                });
            }
            RenderedBlock::Thinking { .. }
            | RenderedBlock::Narration { .. }
            | RenderedBlock::ThinkingSummary { .. } => {}
        }
    }
    if indices.is_empty() {
        return;
    }
    let attributed = attribute_step(&payloads, prose_bytes, delta);
    for (idx, tokens) in indices.into_iter().zip(attributed) {
        if let RenderedBlock::ToolCall { context_tokens, .. } = &mut blocks[idx] {
            *context_tokens = tokens;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_and_their_efforts_are_counted_most_used_first() {
        let ran = [("a", Some("low")), ("b", Some("low")), ("b", Some("high")), ("b", Some("high")), ("b", None)];
        let effort = |effort: &str, turn_count| EffortUsage { effort: effort.into(), turn_count };
        let b = ModelUsage { model: "b".into(), turn_count: 4, efforts: vec![effort("high", 2), effort("low", 1)] };
        let a = ModelUsage { model: "a".into(), turn_count: 1, efforts: vec![effort("low", 1)] };
        assert_eq!(ModelUsage::tally(ran), [b, a]);
    }

    fn call(in_b: usize, out_b: usize, images: usize) -> CallPayload {
        CallPayload {
            has_result: true,
            input_bytes: in_b,
            result_bytes: out_b,
            images,
        }
    }

    #[test]
    fn single_call_without_large_prose_is_exact() {
        let got = attribute_step(&[call(200, 8_000, 0)], 120, Some(3_854));
        assert_eq!(
            got,
            vec![Some(ToolTokens {
                tokens: 3_854,
                exact: true
            })]
        );
    }

    #[test]
    fn parallel_calls_split_delta_proportionally_as_approximate() {
        let got = attribute_step(&[call(100, 900, 0), call(100, 2_900, 0)], 0, Some(4_000));
        assert_eq!(
            got,
            vec![
                Some(ToolTokens {
                    tokens: 1_000,
                    exact: false
                }),
                Some(ToolTokens {
                    tokens: 3_000,
                    exact: false
                }),
            ]
        );
    }

    #[test]
    fn large_sibling_prose_shares_delta_and_marks_call_approximate() {
        let got = attribute_step(&[call(100, 900, 0)], 1_000, Some(2_000));
        assert_eq!(
            got,
            vec![Some(ToolTokens {
                tokens: 1_000,
                exact: false
            })]
        );
    }

    #[test]
    fn unanswered_call_and_missing_delta_stay_none() {
        let pending = CallPayload {
            has_result: false,
            input_bytes: 200,
            result_bytes: 0,
            images: 0,
        };
        assert_eq!(attribute_step(&[pending], 0, Some(1_000)), vec![None]);
        assert_eq!(attribute_step(&[call(200, 1_000, 0)], 0, None), vec![None]);
    }

    #[test]
    fn image_weight_increases_proportional_share() {
        // Call 0 has 1 image (4,500B weight) + 500B text = 5,000B; call 1 has 5,000B text -> 50/50 split.
        let got = attribute_step(&[call(100, 400, 1), call(100, 4_900, 0)], 0, Some(6_000));
        assert_eq!(
            got,
            vec![
                Some(ToolTokens {
                    tokens: 3_000,
                    exact: false
                }),
                Some(ToolTokens {
                    tokens: 3_000,
                    exact: false
                }),
            ]
        );
    }
}
