//! Reading a call's JSON input the way the Tauri app's card helpers do: a field counts only as a non-empty string, a
//! CLI's two spellings of one field are tried in turn, and a body or result shown as JSON is pretty-printed with two
//! spaces, as `JSON.stringify(v, null, 2)` writes it.

use std::borrow::Cow;

use serde_json::Value;

/// `key` of `v` when it is a non-empty string.
pub fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The first of `keys` `v` holds as a non-empty string: each CLI spells the same field its own way.
pub fn pick<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| str_of(v, k))
}

/// `key` of `v` as text: a non-empty string, or a number written out.
pub fn text_of(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Whether `key` of `v` is `true`.
pub fn is_true(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool) == Some(true)
}

/// `key` of `v` as a whole number of at least one.
pub fn positive(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64).filter(|n| *n > 0)
}

/// `v` printed with two-space indents.
pub fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

/// The most a one-line result may hold to be read as JSON and pretty-printed.
const PRETTY_MAX: usize = 200_000;

/// A one-line result that is JSON (the common MCP shape) pretty-printed; anything else, a result already spread over
/// lines, or a huge one, as it came.
pub fn pretty_result(text: &str) -> Cow<'_, str> {
    let t = text.trim();
    if t.len() > PRETTY_MAX || text.contains('\n') || !(t.starts_with('{') || t.starts_with('[')) {
        return Cow::Borrowed(text);
    }
    serde_json::from_str::<Value>(t).map_or(Cow::Borrowed(text), |v| Cow::Owned(pretty(&v)))
}

/// The ASCII word characters a JavaScript `\w` matches.
pub fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The run of `[\w-]` at the start of `s`.
pub fn word_dash(s: &str) -> &str {
    let end = s.find(|c: char| !(is_word(c) || c == '-')).unwrap_or(s.len());
    &s[..end]
}

/// The run of `\w` at the start of `s`.
pub fn word(s: &str) -> &str {
    let end = s.find(|c: char| !is_word(c)).unwrap_or(s.len());
    &s[..end]
}

/// Where `needle` first starts at a word boundary (`\bneedle`, its first character a word character) in `s`.
pub fn find_word(s: &str, needle: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = s[from..].find(needle).map(|i| i + from) {
        if !s[..at].chars().next_back().is_some_and(is_word) {
            return Some(at);
        }
        from = at + needle.len();
    }
    None
}

/// The rest of the first line of `s` that starts with `prefix` (a multiline `^prefix(.*)$`).
pub fn line_after<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.lines().find_map(|l| l.strip_prefix(prefix))
}
