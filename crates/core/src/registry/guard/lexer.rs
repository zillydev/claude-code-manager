//! Tokenize command positions without expanding variables or executing shell text.
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Part {
    pub words: Vec<String>,
    pub writes: Vec<String>,
    pub stdin: Vec<String>,
    pub nested: Vec<Vec<Part>>,
    pub op: String,
}

struct Lexer {
    input: Vec<char>,
    pos: usize,
    incomplete: bool,
}

pub(super) fn scan(text: &str) -> Option<(Vec<Part>, bool)> {
    let mut lexer = Lexer {
        input: text.chars().collect(),
        pos: 0,
        incomplete: false,
    };
    let parts = lexer.list(None, 0)?;
    Some((parts, lexer.incomplete))
}

impl Lexer {
    fn at(&self) -> Option<char> {
        self.input.get(self.pos).copied()
    }
    fn take(&mut self, c: char) -> bool {
        if self.at() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn word(
        &mut self,
        part: &mut Part,
        level: usize,
        delimiter: bool,
        closer: Option<char>,
    ) -> Option<(String, bool)> {
        let mut word = String::new();
        let mut quote = None;
        let mut quoted = false;
        while let Some(c) = self.at() {
            if quote.is_none() && (c.is_whitespace() || ";&|()<>".contains(c) || Some(c) == closer)
            {
                break;
            }
            self.pos += 1;
            if Some(c) == quote {
                quote = None;
            } else if quote == Some('\'') {
                word.push(c);
            } else if c == '\\' {
                let Some(next) = self.at() else {
                    self.incomplete = true;
                    break;
                };
                if quote == Some('"') && !"\\$`\"\n".contains(next) {
                    word.push(c);
                }
                if next != '\n' {
                    word.push(next);
                }
                self.pos += 1;
                quoted = true;
            } else if quote.is_none() && matches!(c, '\'' | '"') {
                quote = Some(c);
                quoted = true;
            } else if !delimiter && (c == '`' || (c == '$' && self.take('('))) {
                let end = if c == '`' { '`' } else { ')' };
                part.nested.push(self.list(Some(end), level + 1)?);
                word.push_str("$()");
            } else {
                word.push(c);
            }
        }
        if quote.is_some() {
            self.incomplete = true;
        }
        Some((word, quoted))
    }

    fn list(&mut self, closer: Option<char>, level: usize) -> Option<Vec<Part>> {
        if level > 48 {
            return None;
        }
        let mut out = Vec::new();
        let mut part = Part::default();
        let mut docs = VecDeque::new();
        while let Some(c) = self.at() {
            if c != '\n' && c.is_whitespace() {
                self.pos += 1;
                continue;
            }
            if c == '\\' && self.input.get(self.pos + 1) == Some(&'\n') {
                self.pos += 2;
                continue;
            }
            if c == '#' {
                while self.at().is_some_and(|x| x != '\n') {
                    self.pos += 1;
                }
                continue;
            }
            if Some(c) == closer {
                self.pos += 1;
                out.push(part);
                return Some(out);
            }
            if c == '(' {
                self.pos += 1;
                part.nested.push(self.list(Some(')'), level + 1)?);
                continue;
            }
            if c == '<' || c == '>' || (c == '&' && self.input.get(self.pos + 1) == Some(&'>')) {
                if c == '&' {
                    self.pos += 1;
                }
                let input = self.take('<');
                if !input {
                    self.take('>');
                }
                let doc = input && self.take('<');
                let here = doc && self.take('<');
                let tabs = doc && !here && self.take('-');
                if !input {
                    self.take('>');
                    self.take('|');
                }
                let fd = self.take('&');
                while matches!(self.at(), Some(' ' | '\t')) {
                    self.pos += 1
                }
                if self.at() == Some('(') {
                    continue;
                }
                let (value, quoted) = self.word(&mut part, level, doc && !here, closer)?;
                if here {
                    part.stdin.push(value);
                } else if doc && !value.is_empty() {
                    docs.push_back((out.len(), value, quoted, tabs));
                } else if !input && !fd && !value.is_empty() {
                    part.writes.push(value);
                }
                continue;
            }
            if ";&|)\n".contains(c) {
                self.pos += 1;
                part.op.push(c);
                if matches!(c, '&' | '|') && self.take(c) {
                    part.op.push(c);
                } else if c == '|' {
                    self.take('&');
                }
                out.push(std::mem::take(&mut part));
                if c == '\n' {
                    while let Some((index, end, quoted, tabs)) = docs.pop_front() {
                        let mut body = String::new();
                        while self.at().is_some() {
                            let start = self.pos;
                            while self.at().is_some_and(|ch| ch != '\n') {
                                self.pos += 1;
                            }
                            let line: String = self.input[start..self.pos].iter().collect();
                            self.take('\n');
                            let line = if tabs {
                                line.trim_start_matches('\t')
                            } else {
                                &line
                            };
                            if line == end {
                                break;
                            }
                            body.push_str(line);
                            body.push('\n');
                        }
                        if !quoted {
                            let mut inner = Self {
                                input: body.chars().collect(),
                                pos: 0,
                                incomplete: false,
                            };
                            while let Some(ch) = inner.at() {
                                inner.pos += 1;
                                if ch == '\\' {
                                    inner.pos += 1;
                                } else if ch == '`' || (ch == '$' && inner.take('(')) {
                                    out[index].nested.push(inner.list(
                                        Some(if ch == '`' { '`' } else { ')' }),
                                        level + 1,
                                    )?);
                                }
                            }
                        }
                        out[index].stdin.push(body);
                    }
                }
                continue;
            }
            let (word, quoted) = self.word(&mut part, level, false, closer)?;
            if !quoted
                && word.bytes().all(|c| c.is_ascii_digit())
                && matches!(self.at(), Some('<' | '>'))
            {
                continue;
            }
            part.words.push(word);
        }
        if closer.is_some() {
            self.incomplete = true;
        }
        out.push(part);
        Some(out)
    }
}
