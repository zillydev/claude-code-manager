use super::frontmatter;
use anyhow::{ensure, Context, Result};
use chrono::NaiveDate;
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use regex::Regex;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[derive(Deserialize)]
struct Domain {
    name: String,
    title: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
pub(super) struct Schema {
    domain: Vec<Domain>,
    #[serde(default, alias = "envs", alias = "allowed_envs")]
    env: Option<Vec<String>>,
}

pub(super) struct Book {
    pub schema: Schema,
    pub notes: Vec<Note>,
    pub errors: Vec<Problem>,
}

pub(super) struct Problem {
    pub path: String,
    link: Option<String>,
    message: String,
}

impl Problem {
    pub fn link_key(&self) -> Option<(&str, &str)> {
        self.link
            .as_deref()
            .map(|target| (self.path.as_str(), target))
    }

    pub fn note(path: &str, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            link: None,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

pub(super) struct Note {
    pub path: String,
    pub domain: String,
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub verified: Option<NaiveDate>,
    pub env: Option<String>,
    pub keywords: Vec<String>,
    pub body: String,
    pub lines: usize,
}

fn kebab(s: &str) -> bool {
    s.split('-').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

impl Schema {
    pub fn has_domain(&self, key: &str) -> bool {
        self.domain.iter().any(|d| d.name == key)
    }
    pub fn folders(&self) -> Vec<String> {
        self.domain.iter().map(|d| format!("{}/", d.name)).collect()
    }

    pub fn accepts_env(&self, value: &str) -> bool {
        self.env
            .as_ref()
            .is_none_or(|values| values.iter().any(|v| v == value))
    }

    fn contains(&self, path: &str) -> bool {
        path.split_once('/')
            .is_some_and(|(domain, _)| self.has_domain(domain))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let schema: Self =
            toml::from_str(text).context("invalid kb.toml, define [[domain]] tables")?;
        ensure!(
            !schema.domain.is_empty(),
            "kb.toml needs at least one domain"
        );
        let mut seen = BTreeSet::new();
        for d in &schema.domain {
            ensure!(
                kebab(&d.name) && seen.insert(&d.name),
                "kb.toml: duplicate or invalid domain {}",
                d.name
            );
            ensure!(
                !d.title.trim().is_empty() && !d.description.contains(['\r', '\n']),
                "kb.toml: invalid domain title or description for {}",
                d.name
            );
        }
        let mut envs = BTreeSet::new();
        for e in schema.env.iter().flatten() {
            ensure!(
                !e.trim().is_empty() && e.trim() == e && envs.insert(e),
                "kb.toml: invalid or duplicate env {e}"
            );
        }
        Ok(schema)
    }
}

#[derive(Default)]
struct Markdown {
    title: Option<String>,
    headings: BTreeSet<String>,
    links: Vec<String>,
    prose: String,
}

impl Markdown {
    fn read(body: &str) -> Self {
        let mut md = Self::default();
        let mut heading = String::new();
        let mut in_heading = None;
        let mut code = false;
        for event in Parser::new(body) {
            match event {
                Event::Start(Tag::CodeBlock(_)) => code = true,
                Event::End(TagEnd::CodeBlock) => code = false,
                Event::Start(Tag::Link { dest_url, .. }) => md.links.push(dest_url.to_string()),
                Event::Start(Tag::Heading { level, .. }) => {
                    in_heading = Some(level);
                    heading.clear();
                }
                Event::Text(s) if !code => {
                    if in_heading.is_some() {
                        heading.push_str(&s);
                    }
                    md.prose.push_str(&s);
                }
                Event::Code(s) if in_heading.is_some() => heading.push_str(&s),
                Event::End(TagEnd::Heading(_)) => {
                    let text = heading.trim();
                    if in_heading.take() == Some(HeadingLevel::H1)
                        && !text.is_empty()
                        && md.title.is_none()
                    {
                        md.title = Some(text.into());
                    }
                    let base: String = text
                        .to_lowercase()
                        .chars()
                        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
                        .collect();
                    let base = base.replace(' ', "-");
                    let mut anchor = base.clone();
                    let mut i = 0;
                    while !md.headings.insert(anchor) {
                        i += 1;
                        anchor = format!("{base}-{i}");
                    }
                    md.prose.push('\n');
                }
                Event::End(_) | Event::SoftBreak | Event::HardBreak => md.prose.push('\n'),
                _ => {}
            }
        }
        md
    }
}

fn resolve(source: &str, link: &str) -> Result<Option<(String, String)>> {
    if link.is_empty()
        || ["https://", "http://", "mailto:", "file://"]
            .iter()
            .any(|p| link.starts_with(p))
    {
        return Ok(None);
    }
    let (path, fragment) = link.split_once('#').unwrap_or((link, ""));
    ensure!(!path.starts_with('/'), "link {link} must be relative");
    if path.is_empty() {
        return Ok(Some((source.into(), fragment.into())));
    }
    let mut parts: Vec<_> = source.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                parts
                    .pop()
                    .with_context(|| format!("link {link} escapes the kb"))?;
            }
            _ => parts.push(part),
        }
    }
    Ok(Some((parts.join("/"), fragment.into())))
}

impl Book {
    pub fn inspect(schema: Schema, files: &BTreeMap<String, String>) -> Result<Self> {
        static MARKER: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
            Regex::new(
                r"⚠️?\s*unverified|(?i:needs a live check|not yet exercised)|\b(?:TODO|TBD)\b",
            )
        });
        let marker = MARKER.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut notes = vec![];
        let mut errors = vec![];
        let mut slugs = BTreeMap::<&str, Vec<&str>>::new();
        let mut markdown = BTreeMap::new();
        for (path, text) in files {
            let Some((domain, file)) = path.split_once('/').filter(|(d, _)| schema.has_domain(d))
            else {
                continue;
            };
            let Some(stem) = file.strip_suffix(".md") else {
                errors.push(Problem::note(path, "expected a markdown note"));
                continue;
            };
            let slug = stem.rsplit('/').next().unwrap_or(stem);
            let (fields, body, mut problems) = frontmatter::read(text, slug, &schema);
            let md = Markdown::read(body);
            if !kebab(stem) {
                problems.push("filename must be a kebab-case slug directly under a domain".into());
            }
            if md.title.is_none() {
                problems.push("the body needs an H1 title".into());
            }
            if let Some(m) = marker.find(&md.prose) {
                problems.push(format!("placeholder {} in prose", m.as_str()));
            }
            errors.extend(problems.into_iter().map(|msg| Problem::note(path, msg)));
            slugs.entry(slug).or_default().push(path);
            let title = md.title.clone().unwrap_or_else(|| slug.into());
            let summary = if fields.summary.is_empty() {
                title.clone()
            } else {
                fields.summary
            };
            notes.push(Note {
                path: path.clone(),
                domain: domain.into(),
                slug: slug.into(),
                title,
                summary,
                verified: fields.verified,
                env: fields.env,
                keywords: fields.keywords,
                body: body.trim().into(),
                lines: text.lines().count(),
            });
            markdown.insert(path, md);
        }
        // A new duplicate can sort before the old note. Attribute the conflict to both.
        for (slug, paths) in slugs.into_iter().filter(|(_, paths)| paths.len() > 1) {
            for path in paths {
                errors.push(Problem::note(path, format!("duplicate basename {slug}")));
            }
        }
        for (path, md) in &markdown {
            for link in &md.links {
                let result = (|| -> Result<()> {
                    if let Some((file, fragment)) = resolve(path, link)? {
                        if !schema.contains(&file) {
                            return Ok(());
                        }
                        ensure!(files.contains_key(&file), "broken link {link}");
                        if !fragment.is_empty() && file.ends_with(".md") {
                            ensure!(
                                markdown
                                    .get(&file)
                                    .is_some_and(|m| m.headings.contains(&fragment)),
                                "link {link} names no heading in {file}"
                            );
                        }
                    }
                    Ok(())
                })();
                if let Err(e) = result {
                    errors.push(Problem {
                        path: (*path).clone(),
                        link: Some(link.clone()),
                        message: format!("{e:#}"),
                    });
                }
            }
        }
        Ok(Self {
            schema,
            notes,
            errors,
        })
    }
}
