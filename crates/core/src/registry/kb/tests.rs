use super::notes::{Book, Schema};
use anyhow::{Context, Result};
use std::collections::BTreeMap;

const SCHEMA: &str =
    "env=['a','b']\n[[domain]]\nname='one'\ntitle='First'\n[[domain]]\nname='two'\ntitle='Second'";
const VALID:&str="---\nsummary: A sample\nverified: 2024-02-29\nkeywords: [\"one, two\", 'three']\nenv: a\n---\n# Title here\n";

fn files() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("kb.toml".into(), SCHEMA.into()),
        ("one/demo.md".into(), VALID.into()),
    ])
}

fn inspect_files(f: &BTreeMap<String, String>) -> Result<Book> {
    let schema = Schema::parse(f.get("kb.toml").context("missing kb.toml")?)?;
    Book::inspect(schema, f)
}

#[test]
fn domain_and_environment_lists_are_validated() {
    let mut f = files();
    f.remove("kb.toml");
    assert!(inspect_files(&f).is_err());
    for invalid in [
        "",
        "[[",
        "domain=[]",
        "[[domain]]\nname='Bad_Name'\ntitle='Test'",
        "[[domain]]\nname='a'\ntitle=''",
        "[[domain]]\nname='a'\ntitle='A'\ndescription=9",
        &SCHEMA.replace("two", "one"),
        &SCHEMA.replace("'b'", "'a'"),
    ] {
        f.insert("kb.toml".into(), invalid.into());
        assert!(inspect_files(&f).is_err(), "{invalid}");
    }
}

#[test]
fn notes_need_one_unique_kebab_slug_directly_under_a_domain() {
    for path in [
        "one/deep/note.md",
        "one/demo.txt",
        "one/Bad-Name.md",
        "one/a--b.md",
        "one/.md",
        "two/demo.md",
    ] {
        let mut f = files();
        f.insert(path.into(), VALID.into());
        assert!(!inspect_files(&f).unwrap().errors.is_empty(), "{path}");
    }
}

fn inspect(text: &str) -> Book {
    let mut f = files();
    f.insert("one/demo.md".into(), text.into());
    inspect_files(&f).unwrap()
}

#[test]
fn strict_frontmatter_and_verified_prose() {
    for (from, to) in [
        ("---\n", ""),
        ("summary: A sample", ""),
        ("A sample", ""),
        ("A sample", "'missing"),
        ("A sample", "ends\\"),
        ("A sample", "more\nsummary: again"),
        ("A sample", "more\nextra: no"),
        ("verified: 2024-02-29", ""),
        ("2024-02-29", "2025-02-29"),
        ("2024-02-29", "2024-2-9"),
        ("env: a", "env: other"),
        ("env: a", "env: "),
        ("# Title here", "## Not a title"),
        ("# Title here", "```md\n# Example\n```"),
        ("# Title here", "# Title\nTODO"),
        ("# Title here", "# Title\nneeds a live check"),
    ] {
        let report = inspect(&VALID.replace(from, to));
        assert!(!report.errors.is_empty(), "accepted {from} -> {to}");
    }
    let kw = "[\"one, two\", 'three']";
    for invalid in ["[]", "a", "['']", "[demo]", "[x,,y]", "[\"missing]"] {
        assert!(
            !inspect(&VALID.replace(kw, invalid)).errors.is_empty(),
            "{invalid}"
        );
    }
    let report = inspect(VALID);
    assert_eq!(report.notes[0].keywords, ["one, two", "three"]);
    let block = inspect(&VALID.replace(kw, "\n  - first\n  - second"));
    assert_eq!(block.notes[0].keywords, ["first", "second"]);
    for (length, valid) in [(110, true), (111, false)] {
        assert_eq!(
            inspect(&VALID.replace("A sample", &"é".repeat(length)))
                .errors
                .is_empty(),
            valid
        );
    }
}

#[test]
fn repeated_headings_code_examples_and_relative_links() {
    let mut f = files();
    f.insert(
        "two/other.md".into(),
        format!("{VALID}## A: heading!\n## A: heading!\n"),
    );
    for (link, valid) in [
        ("../two/other.md#a-heading-1", true),
        ("../two/other.md#missing", false),
        ("#title-here", true),
        ("../../one/demo.md", false),
        ("absent.md", false),
        ("/one/demo.md", false),
        ("https://example.org", true),
    ] {
        f.insert("one/demo.md".into(), format!("{VALID}[see]({link})\n"));
        assert_eq!(
            inspect_files(&f).unwrap().errors.is_empty(),
            valid,
            "{link}"
        );
    }
    assert!(inspect(&format!(
        "{VALID}`TODO [literal](no.md)`\n~~~md\n[example](gone.md)\nTBD\n~~~\n"
    ))
    .errors
    .is_empty());
}

#[test]
fn omitted_env_accepts_free_text_and_an_empty_allowlist_accepts_none() {
    let mut f = files();
    for (env, expected) in [
        ("", true),
        ("env=[]", false),
        ("env=['a']", true),
        ("env=['x']", false),
    ] {
        f.insert(
            "kb.toml".into(),
            format!("{env}\n[[domain]]\nname='one'\ntitle='First'"),
        );
        let book = inspect_files(&f).unwrap();
        assert_eq!(book.errors.is_empty(), expected, "{env}");
        assert_eq!(book.search("sample", None, Some("a"), 10).is_ok(), expected);
    }
}

#[test]
fn duplicate_slug_reports_both_the_existing_and_new_paths() {
    let mut f = files();
    f.insert("two/demo.md".into(), VALID.into());
    let book = inspect_files(&f).unwrap();
    assert_eq!(
        book.errors
            .iter()
            .map(|e| e.path.as_str())
            .collect::<Vec<_>>(),
        ["one/demo.md", "two/demo.md"]
    );
}
