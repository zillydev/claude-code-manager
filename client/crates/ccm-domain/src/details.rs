//! The session Details popover's figures: models with their efforts, token totals and the session's length, worded as
//! the Tauri app words them.

use std::collections::BTreeMap;

use crate::backend::transcript::{EffortUsage, ModelUsage, Turn, TurnKind, TurnStats};
use crate::session::Provider;

/// A model as the transcript names it everywhere: no `claude-`, no trailing `-YYYYMMDD`.
pub fn short_model(model: &str) -> String {
    let short = model.replacen("claude-", "", 1);
    match short.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head.to_owned(),
        _ => short,
    }
}

/// The efforts after a model's count: the one effort when it covers every line, else each `effort ×n` joined by ` · `;
/// `None` when no line recorded one.
pub fn effort_summary(m: &ModelUsage) -> Option<String> {
    match m.efforts.as_slice() {
        [] => None,
        [only] if only.lines == m.lines => Some(only.effort.clone()),
        all => Some(all.iter().map(|e| format!("{} ×{}", e.effort, e.lines)).collect::<Vec<_>>().join(" · ")),
    }
}

/// A token count, floored: `950`, `12k`, then millions to one decimal (`1.3M`).
pub fn compact_tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}k", n / 1_000),
        _ => {
            let tenths = millions_tenths(n);
            format!("{}.{}M", tenths / 10, tenths % 10)
        }
    }
}

/// `n / 1e6` in tenths as JavaScript's `toFixed(1)` rounds it: the double's exact value, ties up (so 1,150,000, whose
/// double sits just below 1.15, gives 1.1). `n` is at least a million, so the double is `mantissa / 2^shift`, shift > 0.
fn millions_tenths(n: u64) -> u128 {
    let bits = (n as f64 / 1e6).to_bits();
    let shift = 1075 - ((bits >> 52) & 0x7ff);
    let scaled = u128::from((bits & ((1 << 52) - 1)) | (1 << 52)) * 10;
    let (tenths, rest) = (scaled >> shift, scaled & ((1 << shift) - 1));
    if rest << 1 >= 1 << shift { tenths + 1 } else { tenths }
}

/// `45s`, `12m`, `2h`, `2h 5m`.
pub fn format_duration(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3_600 => format!("{}m", secs / 60),
        _ => match (secs / 3_600, secs % 3_600 / 60) {
            (h, 0) => format!("{h}h"),
            (h, m) => format!("{h}h {m}m"),
        },
    }
}

/// The lifetime row: what the session processed in all, then its parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lifetime {
    /// `12k processed`: input, output and cache writes.
    pub processed: String,
    /// `9k in · 1k out · 2k cache-w · 40k cache-r`; Agy records no cache writes, so a zero there is left out.
    pub parts: String,
}

pub fn lifetime(stats: &TurnStats, provider: Provider) -> Lifetime {
    let input = stats.input_tokens.saturating_sub(stats.cache_write_tokens).saturating_sub(stats.cache_read_tokens);
    let processed = input.saturating_add(stats.output_tokens).saturating_add(stats.cache_write_tokens);
    let writes = if provider == Provider::Agy && stats.cache_write_tokens == 0 {
        String::new()
    } else {
        format!(" · {} cache-w", compact_tokens(stats.cache_write_tokens))
    };
    Lifetime {
        processed: format!("{} processed", compact_tokens(processed)),
        parts: format!(
            "{} in · {} out{writes} · {} cache-r",
            compact_tokens(input),
            compact_tokens(stats.output_tokens),
            compact_tokens(stats.cache_read_tokens)
        ),
    }
}

/// Model use summed from the turns, for a render that carries no store totals: a reply counts a line per API message
/// line (one when it has no message ids), each at the reply's effort. Most used first, ties by name.
pub fn models_from_turns(turns: &[Turn]) -> Vec<ModelUsage> {
    let mut counts: BTreeMap<&str, (u32, BTreeMap<&str, u32>)> = BTreeMap::new();
    for turn in turns {
        let TurnKind::Assistant { model: Some(model), effort, .. } = &turn.kind else { continue };
        let lines = u32::try_from(turn.message_ids.len().max(1)).unwrap_or(u32::MAX);
        let (count, efforts) = counts.entry(model).or_default();
        *count = count.saturating_add(lines);
        if let Some(effort) = effort {
            let e = efforts.entry(effort).or_default();
            *e = e.saturating_add(lines);
        }
    }
    let mut models: Vec<ModelUsage> = counts
        .into_iter()
        .map(|(model, (lines, efforts))| {
            let mut efforts: Vec<EffortUsage> =
                efforts.into_iter().map(|(effort, lines)| EffortUsage { effort: effort.to_owned(), lines }).collect();
            efforts.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| a.effort.cmp(&b.effort)));
            ModelUsage { model: model.to_owned(), lines, efforts }
        })
        .collect();
    models.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| a.model.cmp(&b.model)));
    models
}

/// From the earliest turn's time to the latest's, in whole seconds; `None` when no turn has a time.
pub fn duration_from_turns(turns: &[Turn]) -> Option<u64> {
    let times = turns.iter().filter_map(|t| t.at_ms);
    let (first, last) = (times.clone().min()?, times.max()?);
    u64::try_from((last - first) / 1_000).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::testkit::{assistant, text, user};

    fn usage(model: &str, lines: u32, efforts: &[(&str, u32)]) -> ModelUsage {
        let efforts = efforts.iter().map(|(e, n)| EffortUsage { effort: (*e).to_owned(), lines: *n }).collect();
        ModelUsage { model: model.to_owned(), lines, efforts }
    }

    #[test]
    fn models_drop_the_vendor_and_the_date() {
        assert_eq!(short_model("claude-opus-4-5-20251101"), "opus-4-5");
        assert_eq!(short_model("claude-sonnet-4-5"), "sonnet-4-5");
        assert_eq!(short_model("gemini-3-pro"), "gemini-3-pro");
        assert_eq!(short_model("model-2025"), "model-2025", "only an eight-digit date");
    }

    #[test]
    fn efforts_read_as_one_word_or_a_breakdown() {
        assert_eq!(effort_summary(&usage("m", 3, &[])), None);
        assert_eq!(effort_summary(&usage("m", 3, &[("high", 3)])).as_deref(), Some("high"));
        assert_eq!(effort_summary(&usage("m", 4, &[("high", 3)])).as_deref(), Some("high ×3"), "a line without one");
        assert_eq!(effort_summary(&usage("m", 5, &[("high", 3), ("low", 2)])).as_deref(), Some("high ×3 · low ×2"));
    }

    #[test]
    fn token_counts_floor_and_millions_round_to_a_tenth() {
        let cases = [(0, "0"), (999, "999"), (1_000, "1k"), (12_999, "12k"), (999_999, "999k"), (1_000_000, "1.0M")];
        let millions = [(1_249_999, "1.2M"), (1_250_000, "1.3M"), (12_345_678, "12.3M"), (1_150_000, "1.1M"), (1_350_000, "1.4M")];
        for (n, s) in cases.into_iter().chain(millions).chain([(2_250_000, "2.3M"), (1_050_000, "1.1M"), (u64::MAX, "18446744073709.6M")]) {
            assert_eq!(compact_tokens(n), s, "{n}");
        }
    }

    #[test]
    fn durations_read_in_the_largest_units() {
        let cases = [(0, "0s"), (59, "59s"), (60, "1m"), (3_599, "59m"), (3_600, "1h"), (7_500, "2h 5m")];
        for (secs, s) in cases {
            assert_eq!(format_duration(secs), s);
        }
    }

    #[test]
    fn lifetime_splits_the_input_and_leaves_out_agy_cache_writes() {
        let stats = TurnStats {
            input_tokens: 9_000 + 2_000 + 40_000,
            output_tokens: 1_500,
            cache_write_tokens: 2_000,
            cache_read_tokens: 40_000,
            ..TurnStats::default()
        };
        let l = lifetime(&stats, Provider::Claude);
        assert_eq!((l.processed.as_str(), l.parts.as_str()), ("12k processed", "9k in · 1k out · 2k cache-w · 40k cache-r"));
        let agy = TurnStats { cache_write_tokens: 0, input_tokens: 49_000, ..stats };
        assert_eq!(lifetime(&agy, Provider::Agy).parts, "9k in · 1k out · 40k cache-r");
        assert_eq!(lifetime(&agy, Provider::Claude).parts, "9k in · 1k out · 0 cache-w · 40k cache-r");
    }

    #[test]
    fn models_and_duration_sum_from_the_turns() {
        let reply = |model: &str, effort: Option<&str>, lines: usize, at: i64| {
            let mut t = assistant(&["a"], vec![text("x")]);
            t.kind = TurnKind::Assistant { model: Some(model.into()), effort: effort.map(Into::into), blocks: Vec::new() };
            t.message_ids = vec!["m".to_owned(); lines];
            t.at_ms = Some(at);
            t
        };
        let mut first = user("u", "hi");
        first.at_ms = Some(1_000);
        let turns =
            [first, reply("opus", Some("high"), 2, 5_000), reply("sonnet", None, 1, 9_000), reply("opus", Some("low"), 0, 3_726_000)];
        assert_eq!(models_from_turns(&turns), [usage("opus", 3, &[("high", 2), ("low", 1)]), usage("sonnet", 1, &[])]);
        assert_eq!(duration_from_turns(&turns), Some(3_725));
        assert_eq!(duration_from_turns(&[user("u", "no time")]), None);
    }
}
