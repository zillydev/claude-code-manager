//! The session Details popover's figures: models with their efforts, token totals and the session's length, each
//! worded for display.

use crate::backend::transcript::{ModelUsage, TurnStats};
use crate::session::Provider;

/// A model as the transcript names it everywhere: no `claude-`, no trailing `-YYYYMMDD`.
pub fn short_model(model: &str) -> String {
    let short = model.replacen("claude-", "", 1);
    match short.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head.to_owned(),
        _ => short,
    }
}

/// A model id as people name it: `claude-opus-5-5` → `Opus 5.5`, `claude-fable-5-2[1m]` → `Fable 5.2 (1M)`,
/// `opus-5-5` → `Opus 5.5`; an id it cannot read as a family and a version (`opus`, `gemini-4-neon`) as it is.
pub fn model_name(id: &str) -> String {
    let (bare, tag) = match id.strip_suffix(']').and_then(|s| s.rsplit_once('[')) {
        Some((bare, tag)) => (bare, Some(tag)),
        None => (id, None),
    };
    let short = short_model(bare);
    let mut parts = short.split('-');
    let family = parts.next().unwrap_or_default();
    let version: Vec<&str> = parts.collect();
    let readable = !family.is_empty()
        && family.bytes().all(|b| b.is_ascii_alphabetic())
        && !version.is_empty()
        && version.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    if !readable {
        return id.to_owned();
    }
    let mut name = family[..1].to_ascii_uppercase() + &family[1..];
    name.push(' ');
    name.push_str(&version.join("."));
    if let Some(tag) = tag.filter(|t| !t.is_empty()) {
        name.push_str(&format!(" ({})", tag.to_ascii_uppercase()));
    }
    name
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

/// A reply's footer: its context window, then how far it moved since the reply `before` it (`(+128k)`, `(−133k)` after
/// a compaction), left out when it did not.
pub fn turn_context(now: u64, before: Option<u64>) -> String {
    let total = format!("{} context", compact_tokens(now));
    match before.map(|b| (now.cmp(&b), now.abs_diff(b))) {
        Some((std::cmp::Ordering::Greater, d)) => format!("{total} (+{})", compact_tokens(d)),
        Some((std::cmp::Ordering::Less, d)) => format!("{total} (\u{2212}{})", compact_tokens(d)),
        _ => total,
    }
}

/// Visual emphasis tier for a tool call's context-window addition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolTokenTier {
    /// Under 1k tokens: dim.
    Small,
    /// 1k to under 10k tokens: muted.
    Normal,
    /// 10k to under 20k tokens: amber warning.
    Warning,
    /// 20k tokens and above: red danger.
    Danger,
}

const TOOL_TOKENS_SMALL: u64 = 1_000;
const TOOL_TOKENS_WARNING: u64 = 10_000;
const TOOL_TOKENS_DANGER: u64 = 20_000;
const TOOL_BYTES_PER_TOKEN: u64 = 3;
const TOOL_IMAGE_TOKENS: u64 = 1_500;

/// Fallback token estimate for a settled tool call when no next-request usage delta is available.
pub fn estimate_tool_tokens(input_json: &str, result_text: &str, images: usize) -> u64 {
    let text_tokens = (input_json.len().saturating_add(result_text.len()) as u64).div_ceil(TOOL_BYTES_PER_TOKEN);
    text_tokens.saturating_add((images as u64).saturating_mul(TOOL_IMAGE_TOKENS)).max(1)
}

/// Emphasis tier for a tool call's token count.
pub fn tool_token_tier(tokens: u64) -> ToolTokenTier {
    match tokens {
        0..TOOL_TOKENS_SMALL => ToolTokenTier::Small,
        TOOL_TOKENS_SMALL..TOOL_TOKENS_WARNING => ToolTokenTier::Normal,
        TOOL_TOKENS_WARNING..TOOL_TOKENS_DANGER => ToolTokenTier::Warning,
        _ => ToolTokenTier::Danger,
    }
}

/// Compact label for a tool call's context-window addition (`+420`, `+4.2k`, `~6.8k`, `+14.8k`, `+128k`, `+1.3M`).
pub fn tool_tokens_label(tokens: u64, exact: bool) -> String {
    let prefix = if exact { "+" } else { "~" };
    match tokens {
        0..1_000 => format!("{prefix}{tokens}"),
        1_000..100_000 => {
            let tenths = (tokens + 50) / 100;
            if tenths >= 1_000 { format!("{prefix}{}k", tenths / 10) } else { format!("{prefix}{}.{}k", tenths / 10, tenths % 10) }
        }
        _ => format!("{prefix}{}", compact_tokens(tokens)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::transcript::EffortUsage;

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
    fn model_names_read_family_and_version() {
        let cases = [
            ("claude-opus-5-5", "Opus 5.5"),
            ("claude-fable-5-2[1m]", "Fable 5.2 (1M)"),
            ("opus-5-5", "Opus 5.5"),
            ("claude-haiku-4-5-20251001", "Haiku 4.5"),
            ("claude-sonnet-5", "Sonnet 5"),
            ("opus", "opus"),
            ("default", "default"),
            ("gemini-4-neon", "gemini-4-neon"),
            ("claude-3-5-sonnet-20241022", "claude-3-5-sonnet-20241022"),
            ("", ""),
        ];
        for (id, name) in cases {
            assert_eq!(model_name(id), name, "{id}");
        }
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
    fn a_turn_context_reads_its_total_and_its_move_since_the_last_reply() {
        let cases = [
            (14_300, None, "14k context"),
            (142_900, Some(14_300), "142k context (+128k)"),
            (15_200, Some(148_000), "15k context (\u{2212}132k)"),
            (142_900, Some(142_900), "142k context"),
            (142_900, Some(142_100), "142k context (+800)"),
            (1_250_000, Some(950_000), "1.3M context (+300k)"),
            (2_100_000, Some(900_000), "2.1M context (+1.2M)"),
        ];
        for (now, before, s) in cases {
            assert_eq!(turn_context(now, before), s, "{now} after {before:?}");
        }
    }

    #[test]
    fn tool_tokens_format_with_precision_and_tiers() {
        let cases = [
            (420, true, "+420", ToolTokenTier::Small),
            (999, false, "~999", ToolTokenTier::Small),
            (1_000, true, "+1.0k", ToolTokenTier::Normal),
            (4_249, true, "+4.2k", ToolTokenTier::Normal),
            (6_800, false, "~6.8k", ToolTokenTier::Normal),
            (14_800, true, "+14.8k", ToolTokenTier::Warning),
            (28_400, true, "+28.4k", ToolTokenTier::Danger),
            (99_950, true, "+100k", ToolTokenTier::Danger),
            (128_400, true, "+128k", ToolTokenTier::Danger),
            (1_250_000, true, "+1.3M", ToolTokenTier::Danger),
        ];
        for (n, exact, label, tier) in cases {
            assert_eq!(tool_tokens_label(n, exact), label, "{n} exact={exact}");
            assert_eq!(tool_token_tier(n), tier, "{n}");
        }
        assert_eq!(estimate_tool_tokens("{}", "abcdef", 0), 3);
        assert_eq!(estimate_tool_tokens("{}", "", 2), 3_001);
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
}
