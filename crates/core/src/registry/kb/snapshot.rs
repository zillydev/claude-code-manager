use super::super::git::{cat_blobs, git};
use super::notes::{Book, Problem, Schema};
use anyhow::{ensure, Context, Result};
use std::{collections::BTreeMap, path::Path};

struct Tree {
    schema: Schema,
    notes: BTreeMap<String, String>,
    errors: Vec<Problem>,
}

fn tree(main: &Path, rev: &str, local_only: bool) -> Result<Tree> {
    let read = |args: &[&str]| {
        let mut options = Vec::new();
        if local_only {
            options.push("--no-lazy-fetch");
        }
        options.extend_from_slice(args);
        git(main, &options)
    };
    let config =
        read(&["cat-file", "blob", &format!("{rev}:kb.toml")]).context("reading kb.toml")?;
    let schema = Schema::parse(&config)?;
    let mut notes = BTreeMap::new();
    let mut errors = vec![];
    let folders = schema.folders();
    let mut args = vec!["ls-tree", "-rz", rev, "--"];
    args.extend(folders.iter().map(String::as_str));
    let index = read(&args)?;
    for line in index.split_terminator('\0') {
        let (meta, name) = line.split_once('\t').context("malformed git tree")?;
        if !meta.starts_with("100") {
            errors.push(Problem::note(name, "expected a regular file"));
        } else if !name.ends_with(".md") {
            errors.push(Problem::note(name, "unexpected non-markdown file"));
        } else {
            let oid = meta.split_whitespace().last().context("missing blob id")?;
            notes.insert(name.into(), oid.into());
        }
    }
    Ok(Tree {
        schema,
        notes,
        errors,
    })
}

pub(super) fn show(main: &Path, rev: &str, note: &str) -> Result<String> {
    let name = note.strip_suffix(".md").unwrap_or(note);
    let tree = tree(main, rev, false)?;
    let mut hits = tree.notes.iter().filter(|(rel, _)| {
        rel.strip_suffix(".md").is_some_and(|path| {
            path == name || path.rsplit_once('/').is_some_and(|(_, slug)| slug == name)
        })
    });
    let (_, oid) = hits
        .next()
        .with_context(|| format!("unknown kb note {note}"))?;
    ensure!(
        hits.next().is_none(),
        "ambiguous note {note}, use domain/slug"
    );
    git(main, &["cat-file", "blob", oid])
}

pub(super) fn read(main: &Path, rev: &str, local_only: bool) -> Result<Book> {
    let Tree {
        schema,
        notes,
        mut errors,
    } = tree(main, rev, local_only)?;
    let oids = notes.values().map(String::as_str).collect::<Vec<_>>();
    let raw = cat_blobs(main, &oids, local_only)?;
    let mut rest = raw.as_slice();
    let mut files = BTreeMap::new();
    for (name, oid) in notes {
        let end = rest
            .iter()
            .position(|b| *b == b'\n')
            .context("missing blob header")?;
        let header = std::str::from_utf8(&rest[..end])?;
        let size: usize = header
            .strip_prefix(&format!("{oid} blob "))
            .with_context(|| format!("missing blob for {name}"))?
            .parse()?;
        rest = &rest[end + 1..];
        ensure!(rest.get(size) == Some(&b'\n'), "truncated blob for {name}");
        let text = String::from_utf8_lossy(&rest[..size]);
        if matches!(text, std::borrow::Cow::Owned(_)) {
            errors.push(Problem::note(&name, "invalid UTF-8"));
        }
        files.insert(name, text.replace("\r\n", "\n"));
        rest = &rest[size + 1..];
    }
    let mut book = Book::inspect(schema, &files)?;
    book.errors.extend(errors);
    Ok(book)
}
