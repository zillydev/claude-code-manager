use anyhow::{ensure, Result};
use std::collections::HashSet;

pub(super) fn label(value: &str, allow_empty: bool) -> Result<&str> {
    ensure!(
        !value.chars().any(char::is_control),
        "names and aliases cannot contain control characters"
    );
    let value = value.trim();
    ensure!(
        allow_empty || !value.is_empty(),
        "name or alias cannot be empty"
    );
    Ok(value)
}

pub(super) fn aliases(values: &[String]) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for value in values {
        let value = label(value, false)?;
        if seen.insert(value.to_lowercase()) {
            result.push(value.to_owned());
        }
    }
    Ok(result)
}
