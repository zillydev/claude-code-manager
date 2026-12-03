//! The query tokenizer. Left to right, each token is the first of `key:"quoted"`, `key:bare`, a `"free phrase"` or a
//! bare word that matches; `key` is ASCII word characters, and a quote with no closing quote is part of a bare word.

/// One token of a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Token<'a> {
    /// `key:value`: `raw` is the whole token as typed, `value` is unquoted.
    Keyed { raw: &'a str, key: &'a str, value: &'a str },
    /// A bare word, or a quoted phrase without its quotes.
    Free(&'a str),
}

pub(super) fn tokens(input: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut rest = input.trim_start();
    while !rest.is_empty() {
        let (token, len) = next(rest);
        out.push(token);
        rest = rest[len..].trim_start();
    }
    out
}

/// The token at the start of `s` (non-empty, starting with a non-space) and its byte length.
fn next(s: &str) -> (Token<'_>, usize) {
    let key_len = s.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
    if key_len > 0 && s.as_bytes().get(key_len) == Some(&b':') {
        let (key, value_at) = (&s[..key_len], key_len + 1);
        let v = &s[value_at..];
        let value = match quoted(v) {
            Some(inner) => Some((inner, inner.len() + 2)),
            None => (!v.is_empty() && !v.starts_with(char::is_whitespace)).then(|| (word(v), word(v).len())),
        };
        if let Some((value, len)) = value {
            let len = value_at + len;
            return (Token::Keyed { raw: &s[..len], key, value }, len);
        }
    }
    match quoted(s) {
        Some(inner) => (Token::Free(inner), inner.len() + 2),
        None => (Token::Free(word(s)), word(s).len()),
    }
}

/// The text between a leading `"` and the next `"`, if `s` opens a closed quote.
fn quoted(s: &str) -> Option<&str> {
    let body = s.strip_prefix('"')?;
    body.find('"').map(|end| &body[..end])
}

/// The run of non-space characters `s` starts with.
fn word(s: &str) -> &str {
    &s[..s.find(char::is_whitespace).unwrap_or(s.len())]
}
