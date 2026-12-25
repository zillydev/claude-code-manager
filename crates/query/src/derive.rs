//! Columns worked out from a call's text: the programs a shell command runs, a failed result's
//! grouping key, whether the user declined it, and the capped text that is stored.

use serde_json::Value;

/// The first `n` characters of `s`.
pub fn head(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// The last `n` characters of `s`.
pub fn tail(s: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    s.char_indices().rev().nth(n - 1).map_or(s, |(i, _)| &s[i..])
}

/// `v` with every string cut at `cap` characters, so the JSON stays valid.
pub fn cap_strings(v: &Value, cap: usize) -> Value {
    match v {
        Value::String(s) => Value::String(head(s, cap).to_string()),
        Value::Array(a) => Value::Array(a.iter().map(|x| cap_strings(x, cap)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), cap_strings(x, cap))).collect()),
        other => other.clone(),
    }
}

const FAILED_HEAD: usize = 1200;
const FAILED_TAIL: usize = 600;
const RESULT_HEAD: usize = 300;

/// What is kept of a result: a failed one's first 1,200 and last 600 characters, any other's first 300.
pub fn result_caps(text: &str, failed: bool) -> (String, Option<String>) {
    if !failed {
        return (head(text, RESULT_HEAD).to_string(), None);
    }
    if text.chars().count() <= FAILED_HEAD + FAILED_TAIL {
        return (text.to_string(), None);
    }
    (head(text, FAILED_HEAD).to_string(), Some(tail(text, FAILED_TAIL).to_string()))
}

pub use claude_code_manager_core::session::reader::stats::rejected;

const MULTIPLEXERS: &[&str] = &[
    "git", "cargo", "make", "npm", "pnpm", "yarn", "bun", "gh", "docker", "kubectl", "brew", "go", "uv", "gcloud",
    "aws", "ccm", "proj", "ui",
];
const WRAPPERS: &[&str] = &["sudo", "env", "time", "command", "exec", "nohup"];
const QUIET: &[&str] = &["cd", "echo", "printf", "export", "set", "source"];

/// Flags of a multiplexer that take the next word as their value, so that word is not the subcommand.
fn takes_value(tool: &str, flag: &str) -> bool {
    match tool {
        "git" => matches!(flag, "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace"),
        "make" => matches!(flag, "-C" | "-f" | "-I" | "-o" | "-W"),
        "cargo" => matches!(flag, "--manifest-path" | "--color" | "--config" | "-Z" | "-C"),
        "npm" | "pnpm" | "yarn" | "bun" => matches!(flag, "--prefix" | "-C" | "--dir" | "--cwd" | "--filter" | "-F"),
        "kubectl" => matches!(flag, "-n" | "--namespace" | "--context" | "--kubeconfig" | "--cluster" | "--user" | "-s"),
        "docker" => matches!(flag, "--context" | "-c" | "-H" | "--host" | "--config" | "-l" | "--log-level"),
        "gh" => matches!(flag, "-R" | "--repo"),
        "aws" => matches!(flag, "--profile" | "--region" | "--output" | "--endpoint-url"),
        "gcloud" => matches!(flag, "--project" | "--account" | "--configuration" | "--format"),
        "uv" => matches!(flag, "--directory" | "--project" | "--color"),
        "go" => flag == "-C",
        "ccm" => flag == "--root",
        _ => false,
    }
}

/// The pieces of a command line between `&&`, `||`, `;`, `|` and newlines, outside quotes,
/// `$(…)`, backticks, comments and heredoc bodies.
fn pieces(cmd: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut heredocs: Vec<(String, bool)> = Vec::new();
    let lines: Vec<&str> = cmd.split('\n').collect();
    let mut li = 0usize;
    // Quote and substitution state carries across lines: a quoted string may span several.
    let (mut single, mut double, mut backtick, mut depth) = (false, false, false, 0usize);
    while li < lines.len() {
        let line = lines[li];
        li += 1;
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        let mut comment = false;
        while i < chars.len() {
            let c = chars[i];
            let next = chars.get(i + 1).copied();
            if single {
                single = c != '\'';
                cur.push(c);
            } else if c == '\\' && next.is_some() {
                cur.push(c);
                cur.push(chars[i + 1]);
                i += 1;
            } else if double {
                double = c != '"';
                cur.push(c);
            } else if backtick {
                backtick = c != '`';
                cur.push(c);
            } else if c == '#' && (i == 0 || chars[i - 1].is_whitespace() || matches!(chars[i - 1], ';' | '|' | '&' | '(')) {
                // A comment runs to the end of its line: a quote or a trailing backslash in it means nothing.
                comment = true;
                break;
            } else if c == '\'' {
                single = true;
                cur.push(c);
            } else if c == '"' {
                double = true;
                cur.push(c);
            } else if c == '`' {
                backtick = true;
                cur.push(c);
            } else if c == '$' && next == Some('(') {
                depth += 1;
                cur.push_str("$(");
                i += 1;
            } else if c == '<' && next == Some('<') && chars.get(i + 2) != Some(&'<') && (i == 0 || chars[i - 1] != '<') {
                let mut j = i + 2;
                let strip = chars.get(j) == Some(&'-');
                if strip {
                    j += 1;
                }
                while chars.get(j).is_some_and(|c| *c == ' ') {
                    j += 1;
                }
                let start = j;
                while chars.get(j).is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '\'' | '"' | '\\')) {
                    j += 1;
                }
                let word: String = chars[start..j].iter().filter(|c| !matches!(c, '\'' | '"' | '\\')).collect();
                // Inside `$(…)` a `<<` can also be `$((x << y))`'s shift, whose operand is not written like a heredoc's word.
                let heredoc = depth == 0 || chars[start..j].iter().any(|c| matches!(c, '\'' | '"')) || word.starts_with(char::is_uppercase);
                if word.is_empty() || !heredoc {
                    cur.push_str("<<");
                    i += 2;
                } else {
                    heredocs.push((word, strip));
                    i = j;
                }
                continue;
            } else if depth > 0 {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                cur.push(c);
            } else if (c == '&' && next == Some('&')) || (c == '|' && next == Some('|')) {
                out.push(std::mem::take(&mut cur));
                i += 1;
            } else if c == ';' || c == '|' {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.push(c);
            }
            i += 1;
        }
        let continued = line.ends_with('\\') && !single && !comment;
        let open = single || double || backtick || continued;
        if !open {
            for (word, strip) in heredocs.drain(..) {
                while li < lines.len() {
                    let body = lines[li];
                    li += 1;
                    if (if strip { body.trim_start_matches('\t') } else { body }) == word {
                        break;
                    }
                }
            }
        }
        if open || depth > 0 {
            if continued {
                cur.pop();
            }
            cur.push(' ');
            continue;
        }
        out.push(std::mem::take(&mut cur));
    }
    out.push(cur);
    out.into_iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// The words of one piece, split on spaces outside quotes, with the quotes removed.
fn words(piece: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let (mut single, mut double, mut depth) = (false, false, 0usize);
    let mut chars = piece.chars().peekable();
    while let Some(c) = chars.next() {
        if single {
            if c == '\'' {
                single = false;
            } else {
                cur.push(c);
            }
        } else if double {
            if c == '"' {
                double = false;
            } else {
                cur.push(c);
            }
        } else if depth > 0 {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            cur.push(c);
        } else if c == '$' && chars.peek() == Some(&'(') {
            depth += 1;
            started = true;
            cur.push_str("$(");
            chars.next();
        } else if c == '\'' {
            single = true;
            started = true;
        } else if c == '"' {
            double = true;
            started = true;
        } else if c.is_whitespace() {
            if started {
                out.push(std::mem::take(&mut cur));
                started = false;
            }
        } else {
            started = true;
            cur.push(c);
        }
    }
    if started {
        out.push(cur);
    }
    out
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn base_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The name of the program one piece runs, or `None` for a loop header, a closing keyword or a bare assignment.
fn piece_program(piece: &str) -> Option<String> {
    let piece = piece.trim_start_matches(|c: char| matches!(c, '(' | '{' | '&') || c.is_whitespace());
    let all = words(piece);
    let mut w: &[String] = &all;
    loop {
        let first = w.first()?.as_str();
        match first {
            "for" | "while" | "until" | "done" | "fi" | "esac" | "}" | ")" | "select" | "case" => return None,
            "do" | "then" | "else" | "if" | "elif" | "!" => w = &w[1..],
            _ if is_assignment(first) => w = &w[1..],
            _ if WRAPPERS.contains(&base_name(first)) => {
                w = &w[1..];
                while w.first().is_some_and(|x| x.starts_with('-')) {
                    w = &w[1..];
                }
            }
            _ if matches!(base_name(first), "timeout" | "gtimeout") => {
                w = &w[1..];
                while w.first().is_some_and(|x| x.starts_with('-')) {
                    w = &w[if w[0].contains('=') || w.len() < 2 { 1 } else { 2 }..];
                }
                w = w.get(1..)?;
            }
            _ => break,
        }
    }
    let first = w.first()?.as_str();
    if first.starts_with(['>', '<']) {
        return None;
    }
    let base = base_name(first);
    if !MULTIPLEXERS.contains(&base) {
        return Some(base.to_string());
    }
    let mut rest = w[1..].iter();
    while let Some(arg) = rest.next() {
        if takes_value(base, arg) {
            rest.next();
        } else if !(arg.starts_with('-') || arg.starts_with('+') || (base == "make" && is_assignment(arg))) {
            return Some(format!("{base} {}", arg.trim_end_matches(')')));
        }
    }
    Some(base.to_string())
}

/// The programs a shell command runs, in order: `cd /repo && cargo test | tail -5` is
/// `["cd", "cargo test", "tail"]`. A multiplexer such as `git` or `cargo` carries its subcommand.
pub fn programs(cmd: &str) -> Vec<String> {
    pieces(cmd).iter().filter_map(|p| piece_program(p)).collect()
}

/// The program a command is about: the first that is not `cd`, `echo` or another setup word,
/// or the first of all when there is no other.
pub fn program(programs: &[String]) -> Option<&str> {
    programs.iter().find(|p| !QUIET.contains(&p.as_str())).or(programs.first()).map(String::as_str)
}

const SIGNATURE_LEN: usize = 120;

fn harness_line(line: &str) -> bool {
    let rest = line.strip_prefix("Exit code ");
    rest.is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()))
        || line.starts_with("[rerun:")
        || line.starts_with("Shell cwd was reset")
}

/// `lines` without a brace-delimited dump at their end: a debug print of the error names its fields last, the message first.
fn before_dump<'a, 'b>(lines: &'b [&'a str]) -> &'b [&'a str] {
    let mut end = lines.len();
    loop {
        let Some(last) = lines[..end].iter().rposition(|l| !l.is_empty()) else { return &lines[..end] };
        if lines[last].chars().any(char::is_alphanumeric) || !lines[last].contains(['}', ')', ']']) {
            return &lines[..last + 1];
        }
        // Walk up to the line that opens what this one closes.
        let mut depth = 0i64;
        let mut opener = None;
        for i in (0..=last).rev() {
            let mut quoted = false;
            for c in lines[i].chars() {
                match c {
                    '"' => quoted = !quoted,
                    '}' | ')' | ']' if !quoted => depth += 1,
                    '{' | '(' | '[' if !quoted => depth -= 1,
                    _ => {}
                }
            }
            if depth <= 0 {
                opener = Some(i);
                break;
            }
        }
        match opener {
            Some(i) => end = i,
            None => return lines,
        }
    }
}

fn last_said<'a>(lines: &[&'a str]) -> Option<&'a str> {
    lines.iter().rfind(|l| l.chars().any(char::is_alphabetic)).copied()
}

/// A grouping key for a failed result: its last line that says something, with numbers, quoted
/// strings, absolute paths and hex ids blanked. It groups; it does not diagnose.
pub fn signature(result: &str) -> Option<String> {
    let text = result.replace("<tool_use_error>", "").replace("</tool_use_error>", "");
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !harness_line(l)).collect();
    let line = last_said(before_dump(&lines)).or_else(|| last_said(&lines))?;
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    let alnum = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
    while i < chars.len() {
        let c = chars[i];
        let prev = i.checked_sub(1).map(|p| chars[p]);
        // A quoted string; an apostrophe inside a word does not open one.
        if c == '"' || (c == '\'' && !prev.is_some_and(char::is_alphanumeric)) {
            let close = (i + 1..chars.len()).find(|j| chars[*j] == c && (c == '"' || !alnum(chars.get(j + 1))));
            if let Some(j) = close {
                out.push_str("\"…\"");
                i = j + 1;
                continue;
            }
        }
        let opens_path = prev.is_none_or(|p| p.is_whitespace() || matches!(p, '=' | ':' | '(' | '[' | ','));
        if c == '/' && opens_path && chars.get(i + 1).is_some_and(|n| n.is_alphanumeric() || matches!(n, '.' | '_' | '~')) {
            let mut j = i + 1;
            while j < chars.len() && !chars[j].is_whitespace() && !matches!(chars[j], ':' | ',' | ';' | ')' | ']' | '\'' | '"') {
                j += 1;
            }
            out.push_str("/…");
            i = j;
            continue;
        }
        if c.is_ascii_hexdigit() && !prev.is_some_and(|p| p.is_alphanumeric()) {
            let mut j = i;
            while j < chars.len() && (chars[j].is_ascii_hexdigit() || (chars[j] == '-' && alnum(chars.get(j + 1)))) {
                j += 1;
            }
            let run = &chars[i..j];
            let hex = run.iter().filter(|c| **c != '-').count();
            let lower = run.iter().all(|c| !c.is_ascii_uppercase());
            if hex >= 8 && lower && !alnum(chars.get(j)) && run.iter().any(char::is_ascii_digit) && run.iter().any(char::is_ascii_alphabetic) {
                out.push('…');
                i = j;
                continue;
            }
        }
        if c.is_ascii_digit() {
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            out.push('N');
            continue;
        }
        out.push(c);
        i += 1;
    }
    Some(head(&out, SIGNATURE_LEN).to_string())
}

/// A turn's content key: the same in a session and in every fork or resume that copied the turn.
pub fn content_key(ts_nanos: i64, kind: &str, text: &str, tool_ids: &[&str]) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes.iter().chain(&[0xff]) {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    eat(&ts_nanos.to_le_bytes());
    eat(kind.as_bytes());
    eat(text.as_bytes());
    for id in tool_ids {
        eat(id.as_bytes());
    }
    h as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progs(cmd: &str) -> (Vec<String>, String) {
        let p = programs(cmd);
        let main = program(&p).unwrap_or_default().to_string();
        (p, main)
    }

    #[test]
    fn real_command_lines_give_their_programs() {
        let cases: &[(&str, &[&str], &str)] = &[
            ("cd /repo && cargo test 2>&1 | tail -5", &["cd", "cargo test", "tail"], "cargo test"),
            ("echo \"== status\"; git -C /repo status --short", &["echo", "git status"], "git status"),
            ("for i in $(seq 1 40); do kubectl get pods; sleep 2; done", &["kubectl get", "sleep"], "kubectl get"),
            ("python3 - <<'EOF'\nimport json; print(1 | 2)\nfoo && bar\nEOF", &["python3"], "python3"),
            ("timeout 110 git log origin/main", &["git log"], "git log"),
            ("cd /repo", &["cd"], "cd"),
            ("FOO=1 BAR=\"a b\" sudo -n env X=1 /usr/local/bin/kubectl -n prod get pods", &["kubectl get"], "kubectl get"),
            ("make -C /abs/checkout PORT=3000 test", &["make test"], "make test"),
            ("cargo +nightly --color always clippy --workspace", &["cargo clippy"], "cargo clippy"),
            ("grep -c 'a && b | c' file; echo \"x; y\"", &["grep", "echo"], "grep"),
            ("X=$(git rev-parse HEAD | cut -c1-8) && echo $X", &["echo"], "echo"),
            ("(cd sub && npm --prefix web run build) || exit 1", &["cd", "npm run", "exit"], "npm run"),
            ("cat <<EOF | jq .\n{\"a\": 1}\nEOF\nls -la", &["cat", "jq", "ls"], "cat"),
            ("scripts/ui --guided shot /tmp/a.png", &["ui shot"], "ui shot"),
            ("if grep -q x f; then echo yes; else echo no; fi", &["grep", "echo", "echo"], "grep"),
            ("# just a comment\nls \\\n  -la", &["ls"], "ls"),
            ("# Let's run the tests\ncargo test", &["cargo test"], "cargo test"),
            ("cd app # it's \"here\" \\\nmake test", &["cd", "make test"], "make test"),
            ("X=$(\n  # don't count this )\n  git rev-parse HEAD\n)\nmake lint", &["make lint"], "make lint"),
            ("M=$(cat <<'EOF'\nfix (#12), it's\nEOF\n)\ngit commit -m \"$M\"", &["git commit"], "git commit"),
            ("N=$((1 << 3)); cat <<< word; ls\npwd", &["cat", "ls", "pwd"], "cat"),
            ("echo \"# isn't a comment\"; curl x.dev/#it; echo ${#A}; ls", &["echo", "curl", "echo", "ls"], "curl"),
            ("while ! curl -sf localhost; do sleep 1; done", &["sleep"], "sleep"),
            ("git", &["git"], "git"),
            ("nohup timeout -k 5 30 ./run.sh > out.log 2>&1 &", &["run.sh"], "run.sh"),
            ("", &[], ""),
        ];
        for (cmd, want, main) in cases {
            let (got, got_main) = progs(cmd);
            assert_eq!(got, want.iter().map(|s| s.to_string()).collect::<Vec<_>>(), "{cmd}");
            assert_eq!(&got_main, main, "{cmd}");
        }
    }

    #[test]
    fn failed_results_give_their_signature() {
        let cases: &[(&str, &str)] = &[
            (
                "MCP error -32000: ERROR: column \"job_id\" does not exist",
                "MCP error -N: ERROR: column \"…\" does not exist",
            ),
            ("Exit code 127\n(eval):1: command not found: timeout", "(eval):N: command not found: timeout"),
            (
                "Exit code 1\nTraceback (most recent call last):\n  File \"<stdin>\", line 1\njson.decoder.JSONDecodeError: Expecting value: line 1 column 1 (char 0)\n[rerun: b12]",
                "json.decoder.JSONDecodeError: Expecting value: line N column N (char N)",
            ),
            (
                "<tool_use_error>File has not been read yet. Read it first before writing to it.</tool_use_error>",
                "File has not been read yet. Read it first before writing to it.",
            ),
            (
                "error: could not open /Users/me/dev/app/src/main.rs:12:5: no such file\nShell cwd was reset to /Users/me/dev/app",
                "error: could not open /…:N:N: no such file",
            ),
            ("commit 9f8e7d6c5b4a not found in session 59a0dc6a-1111-2222-3333-444455556666", "commit … not found in session …"),
            ("it doesn't exist: 'foo bar' isn't there\n----\n   12   ", "it doesn't exist: \"…\" isn't there"),
            ("defaced the facade, added 12345678 rows", "defaced the facade, added N rows"),
            (
                "ERROR: column \"kind\" does not exist\n\nError {\n    kind: Db,\n    cause: Some(\n        DbError {\n            message: \"a ) b\",\n            line: Some(\n                3732,\n            ),\n        },\n    ),\n}",
                "ERROR: column \"…\" does not exist",
            ),
            ("error: unexpected token\n  )", "error: unexpected token"),
            ("values (1,\n  2)\n}", "values (N,"),
        ];
        for (result, want) in cases {
            assert_eq!(signature(result).as_deref(), Some(*want), "{result}");
        }
        assert_eq!(signature("Exit code 1\n\n  1234 \n"), None);
        assert_eq!(signature(&format!("error: {}", "é".repeat(300))).unwrap().chars().count(), 120);
    }

    #[test]
    fn a_declined_or_interrupted_call_is_rejected() {
        assert!(rejected("The user doesn't want to proceed with this tool use. The tool use was rejected."));
        assert!(rejected("[Request interrupted by user for tool use]"));
        assert!(!rejected("Exit code 1\nThe user doesn't want to proceed with this tool use"));
        assert!(!rejected("ok"));
    }

    #[test]
    fn caps_cut_on_character_boundaries() {
        let text = "é".repeat(2000);
        let (head_kept, tail_kept) = result_caps(&text, true);
        assert_eq!((head_kept.chars().count(), tail_kept.unwrap().chars().count()), (1200, 600));
        assert_eq!(result_caps(&text, false), ("é".repeat(300), None));
        assert_eq!(result_caps(&"é".repeat(1800), true), ("é".repeat(1800), None));
        assert_eq!(tail("añb", 2), "ñb");

        let input = serde_json::json!({ "command": "ü".repeat(600), "n": 3, "list": ["—".repeat(501), "short"] });
        let capped = cap_strings(&input, 500);
        assert_eq!(capped["command"].as_str().unwrap().chars().count(), 500);
        assert_eq!(capped["list"][0].as_str().unwrap().chars().count(), 500);
        assert_eq!((capped["n"].clone(), capped["list"][1].clone()), (serde_json::json!(3), serde_json::json!("short")));
        serde_json::from_str::<Value>(&capped.to_string()).unwrap();
    }

    #[test]
    fn a_content_key_separates_its_fields() {
        let a = content_key(1, "user", "ab", &["c"]);
        assert_eq!(a, content_key(1, "user", "ab", &["c"]));
        assert_ne!(a, content_key(1, "user", "a", &["bc"]));
        assert_ne!(a, content_key(2, "user", "ab", &["c"]));
        assert_ne!(a, content_key(1, "command", "ab", &["c"]));
    }
}
