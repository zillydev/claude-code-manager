//! The commands an output prints for the user to run next, written so `ccm` reads back the values it was given.

/// ` --name value`, or ` --name=value` where clap would read the value as a flag of its own.
pub(crate) fn flag(name: &str, value: &str) -> String {
    let joint = if value.starts_with('-') { '=' } else { ' ' };
    format!(" {name}{joint}{}", shell_word(value))
}

pub(super) fn shell_word(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:,=@".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// A command that takes more flags before it is printed.
pub(super) struct Command {
    line: String,
    /// ` -- <pattern>`, which nothing may follow.
    last: String,
}

impl Command {
    pub(super) fn new(line: String) -> Command {
        Command { line, last: String::new() }
    }

    /// `line` searching for `pattern`, which goes last behind `--` when clap would read it as a flag.
    pub(super) fn search(line: String, pattern: &str) -> Command {
        let word = shell_word(pattern);
        if pattern.starts_with('-') {
            Command { line, last: format!(" -- {word}") }
        } else {
            Command::new(format!("{line} {word}"))
        }
    }

    pub(super) fn push(&mut self, flags: &str) {
        self.line.push_str(flags);
    }

    pub(super) fn ends_in_pattern(&self) -> bool {
        !self.last.is_empty()
    }

    pub(super) fn with(&self, flags: &str) -> String {
        format!("{}{flags}{}", self.line, self.last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_value_is_quoted_when_the_shell_would_split_it_and_joined_when_clap_would_misread_it() {
        assert_eq!(flag("--grep", "force-push"), " --grep force-push");
        assert_eq!(flag("--grep", "it's|that"), " --grep 'it'\\''s|that'");
        assert_eq!(flag("--grep", ""), " --grep ''");
        assert_eq!(flag("--cache-dir", "-cache"), " --cache-dir=-cache");
        assert_eq!(flag("--repo", "-my app"), " --repo='-my app'");
    }

    #[test]
    fn a_pattern_that_reads_as_a_flag_goes_after_every_flag() {
        assert_eq!(Command::search("ccm sessions find".into(), "a b").with(" --limit 1"), "ccm sessions find 'a b' --limit 1");
        assert_eq!(Command::search("ccm sessions find".into(), "--tree").with(" --limit 1"), "ccm sessions find --limit 1 -- --tree");
    }
}
