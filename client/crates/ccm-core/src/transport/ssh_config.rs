//! Suggestions only. OpenSSH resolves the destination and applies its own configuration.
use glob::Pattern;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Block {
    hosts: Vec<String>,
    user: Option<String>,
}

impl Block {
    fn applies(&self, host: &str) -> bool {
        let mut matched = false;
        for name in &self.hosts {
            let pattern = name.trim_start_matches('!');
            if Pattern::new(pattern).is_ok_and(|p| p.matches(host)) {
                if name.starts_with('!') {
                    return false;
                }
                matched = true;
            }
        }
        matched
    }
}

pub fn hosts(home: &Path) -> Vec<String> {
    let root = home.join(".ssh");
    let mut blocks = vec![Block { hosts: vec!["*".into()], user: None }];
    parse(&root.join("config"), home, &mut BTreeSet::new(), &mut blocks, 0);
    let mut names = BTreeSet::new();
    for name in blocks.iter().flat_map(|b| &b.hosts) {
        if name.starts_with('!') || name.contains(['*', '?', '[']) || !super::ssh::valid_target(name) {
            continue;
        }
        let user = blocks.iter().filter(|b| b.applies(name)).find_map(|b| b.user.as_deref());
        if user != Some("git") {
            names.insert(name.clone());
        }
    }
    names.into_iter().collect()
}

fn parse(path: &Path, home: &Path, seen: &mut BTreeSet<PathBuf>, blocks: &mut Vec<Block>, depth: usize) {
    if depth >= 16 || seen.len() >= 512 || !path.is_file() {
        return;
    }
    let Ok(real) = path.canonicalize() else { return };
    if !seen.insert(real) {
        return;
    }
    let Ok(content) = fs::read_to_string(path) else { return };
    for line in content.lines() {
        let line = line.trim();
        let Some((key, rest)) = line.split_once(|c: char| c == '=' || c.is_whitespace()) else { continue };
        let values = words(rest.trim_start_matches([' ', '\t', '=']));
        match key.to_ascii_lowercase().as_str() {
            "host" => blocks.push(Block { hosts: values, user: None }),
            "match" => blocks.push(Block::default()),
            "user" => {
                if let Some(last) = blocks.last_mut()
                    && last.user.is_none()
                {
                    last.user = values.into_iter().next()
                }
            }
            "include" => {
                for spec in values {
                    let path = match spec.strip_prefix("~/") {
                        Some(tail) => home.join(tail),
                        None => home.join(".ssh").join(spec),
                    };
                    if let Some(spec) = path.to_str()
                        && let Ok(files) = glob::glob(spec)
                    {
                        for file in files.flatten() {
                            parse(&file, home, seen, blocks, depth + 1);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    word.push(next)
                }
            }
            '"' => quoted = !quoted,
            '#' if !quoted => break,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word))
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_follow_includes_relative_to_ssh_and_skip_git_and_patterns() -> std::io::Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path().join(".ssh");
        fs::create_dir_all(root.join("parts"))?;
        fs::write(root.join("config"), "Include parts/*.conf\nHost foo f?o !negative *.local\nHost origin github\n User=git\nHost lab\n")?;
        fs::write(root.join("parts/a.conf"), "host first second # comment\n Include \"nested config\"\n")?;
        fs::write(root.join("nested config"), "Include config\nHost git-host\n User git\nHost foo third\n")?;
        assert_eq!(hosts(home.path()), ["first", "foo", "lab", "second", "third"]);
        Ok(())
    }
}
