use anyhow::{bail, ensure, Context, Result};
use chrono::NaiveDate;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Fields {
    pub summary: String,
    pub verified: Option<NaiveDate>,
    pub keywords: Vec<String>,
    pub env: Option<String>,
}

fn scalar(raw: &str) -> Result<String> {
    let raw = raw.trim();
    let value = if raw.starts_with('"') {
        serde_json::from_str::<String>(raw).context("invalid quoted string")?
    } else if let Some(s) = raw.strip_prefix('\'') {
        s.strip_suffix('\'')
            .context("unbalanced single quote")?
            .replace("''", "'")
    } else {
        ensure!(!raw.starts_with(['[', '{']), "expected a scalar");
        raw.into()
    };
    ensure!(
        !value.trim().is_empty() && !value.contains(['\n', '\r']),
        "expected non-empty single line"
    );
    Ok(value.trim().into())
}

fn inline(raw: &str) -> Result<Vec<String>> {
    let text = raw
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .context("keywords must be a list")?;
    let mut quote = None;
    let mut escaped = false;
    let mut values = vec![];
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if let Some(q) = quote {
            if q == '"' && ch == '\\' {
                escaped = true
            } else if ch == q {
                quote = None
            }
        } else if matches!(ch, '\'' | '"') && text[start..i].trim().is_empty() {
            quote = Some(ch);
        } else if ch == ',' {
            values.push(scalar(&text[start..i])?);
            start = i + 1;
        }
    }
    ensure!(quote.is_none(), "unbalanced keyword quote");
    if !text[start..].trim().is_empty() {
        values.push(scalar(&text[start..])?);
    }
    Ok(values)
}

pub(super) fn read<'a>(
    text: &'a str,
    slug: &str,
    schema: &super::notes::Schema,
) -> (Fields, &'a str, Vec<String>) {
    let mut fields = Fields::default();
    let mut errors = Vec::new();
    let Some((header, body)) = text
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
    else {
        return (fields, text, vec!["expected --- frontmatter fences".into()]);
    };
    let mut keys = BTreeSet::new();
    let mut lines = header.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            errors.push("invalid frontmatter line".into());
            continue;
        };
        if !keys.insert(key) {
            errors.push(format!("duplicate key {key}"));
            continue;
        }
        let raw = value.trim();
        let result = (|| -> Result<()> {
            match key {
                "summary" => {
                    fields.summary = scalar(raw)?;
                    ensure!(
                        fields.summary.chars().count() <= 110,
                        "summary exceeds 110 characters"
                    );
                    ensure!(
                        !fields.summary.ends_with('\\'),
                        "summary ends in a stray backslash"
                    );
                }
                "verified" => {
                    let date = scalar(raw)?;
                    let d = NaiveDate::parse_from_str(&date, "%Y-%m-%d")
                        .context("verified must be a YYYY-MM-DD date")?;
                    ensure!(
                        d.to_string() == date && !date.starts_with("0000"),
                        "verified must be a YYYY-MM-DD date"
                    );
                    fields.verified = Some(d);
                }
                "env" => {
                    let e = scalar(raw)?;
                    ensure!(schema.accepts_env(&e), "unknown env {e}, see kb.toml");
                    fields.env = Some(e);
                }
                "keywords" => {
                    if raw.is_empty() {
                        while let Some(item) =
                            lines.next_if(|l| l.trim().is_empty() || l.starts_with(' '))
                        {
                            if !item.trim().is_empty() {
                                fields.keywords.push(scalar(
                                    item.trim_start()
                                        .strip_prefix("- ")
                                        .context("expected a list of keywords")?,
                                )?);
                            }
                        }
                    } else {
                        fields.keywords = inline(raw)?;
                    }
                    ensure!(!fields.keywords.is_empty(), "omit empty keywords");
                    ensure!(
                        !fields.keywords.iter().any(|k| k.eq_ignore_ascii_case(slug)),
                        "keywords repeat filename {slug}"
                    );
                }
                _ => bail!("unknown frontmatter key {key}"),
            }
            Ok(())
        })();
        if let Err(e) = result {
            errors.push(format!("{key}: {e:#}"));
        }
    }
    for key in ["summary", "verified"] {
        if !keys.contains(key) {
            errors.push(format!("missing {key}"));
        }
    }
    (fields, body, errors)
}
