//! Batch reads and citation checks share the single-document address resolver.

use super::*;
use crate::{view, Detail, LineFilter, Target};
use std::collections::BTreeSet;
use std::fs;

#[derive(Args, Debug)]
pub struct Check {
    /// JSONL with addr and quote fields.
    #[arg(required_unless_present = "dir", conflicts_with = "dir")]
    file: Option<PathBuf>,
    /// Check every regular .jsonl reader file directly in this directory.
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Correct unique nearby addresses in place and mark unresolved quotes.
    #[arg(long)]
    fix: bool,
    /// Print a JSON summary with coverage per file.
    #[arg(long)]
    json: bool,
    /// Create a new file containing exact matches and uniquely corrected quotes.
    #[arg(long, value_name = "FILE")]
    verified: Option<PathBuf>,
}

impl Check {
    fn inputs(&self) -> Result<Vec<PathBuf>> {
        if let Some(file) = &self.file {
            return Ok(vec![file.clone()]);
        }
        let dir = self.dir.as_ref().context("provide FILE or --dir")?;
        let mut files = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() && entry.path().extension().is_some_and(|e| e == "jsonl") {
                files.push(entry.path());
            }
        }
        files.sort();
        if files.is_empty() {
            bail!("no .jsonl files in {}", dir.display());
        }
        Ok(files)
    }

    pub(super) fn run(&self, roots: &Roots, cache: Option<&Path>) -> Result<()> {
        use check::Status;
        use std::io::Write;
        let inputs = self.inputs()?;
        let s = Sessions::open(roots, &cache_dir(cache)?, Scope { copies: true, ..Scope::default() })?;
        let mut sources = check::Sources::new(s.conn(), roots);
        let mut verified = String::new();
        let mut sessions = BTreeSet::new();
        let mut files = Vec::new();
        let mut total = 0;
        let mut selected = 0;
        let mut edits = Vec::new();
        for file in &inputs {
            let text = fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
            let checked = check::check(&mut sources, &text)?;
            let mut counts = [0usize; 5];
            let mut contributing = BTreeSet::new();
            for ((_, status), line) in checked.results.iter().zip(checked.fixed.lines().filter(|s| !s.trim().is_empty())) {
                let index = match status {
                    Status::Ok => 0,
                    Status::Moved(_) => 1,
                    Status::Ambiguous => 2,
                    Status::Missing => 3,
                    Status::Invalid(_) => 4,
                };
                counts[index] += 1;
                if index < 2 {
                    let mut row: serde_json::Value = serde_json::from_str(line)?;
                    if let Some(id) = row["addr"].as_str().and_then(|a| a.split_whitespace().next()) {
                        contributing.insert(id.to_owned());
                    }
                    if let Some(obj) = row.as_object_mut() {
                        obj.remove("check");
                    }
                    verified.push_str(&format!("{row}\n"));
                }
            }
            let [ok, moved, ambiguous, missing, invalid] = counts;
            total += checked.results.len();
            selected += ok + moved;
            sessions.extend(contributing.iter().cloned());
            files.push(json!({"file":file,"ok":ok,"moved":moved,"ambiguous":ambiguous,"missing":missing,
                "invalid":invalid,"documents":contributing}));
            if !self.json {
                if self.dir.is_some() {
                    println!("{}", file.display());
                }
                print!("{}", checked.report);
            }
            if self.fix && checked.fixed != text {
                edits.push((file, checked.fixed));
            }
        }
        if let Some(path) = &self.verified {
            fs::File::create_new(path).with_context(|| format!("creating {}", path.display()))?.write_all(verified.as_bytes())?;
        }
        for (file, text) in edits {
            fs::write(file, &text).with_context(|| format!("writing {}", file.display()))?;
            if !self.json {
                println!("rewrote {} · {}", file.display(), fmt_tok(text.chars().count()));
            }
        }
        if self.json {
            println!("{}", json!({"files":files,"quotes":total,"verified":selected,"documents":sessions}));
        } else if self.dir.is_some() || self.verified.is_some() {
            println!(
                "{} · {selected}/{total} verified · {}",
                plural(inputs.len(), "file", "files"),
                plural(sessions.len(), "document", "documents")
            );
        }
        Ok(())
    }
}

#[derive(Args, Debug)]
pub struct Show {
    /// Quoted addresses, e.g. '59a0dc6a 654b9adc.1' '59a0dc6a 12'.
    #[arg(required = true)]
    addresses: Vec<String>,
    #[command(flatten)]
    out: OutArgs,
    /// Emit one complete record per address.
    #[arg(long)]
    jsonl: bool,
}

impl Show {
    pub(super) fn run(&self, roots: &Roots, commands: &Commands) -> Result<()> {
        let mut text = String::new();
        let mut current: Option<(&str, Target)> = None;
        let mut remaining = budget(&self.out)?;
        for (i, address) in self.addresses.iter().enumerate() {
            let mut parts = address.split_whitespace();
            let (Some(sid), Some(id), None) = (parts.next(), parts.next(), parts.next()) else {
                bail!("expected 'SESSION TURN[.CALL]', got {address:?}");
            };
            if current.as_ref().is_none_or(|(key, _)| *key != sid) {
                current = Some((sid, Target::open(roots, sid, None)?.marked()));
            }
            let target = &current.as_ref().context("missing session")?.1;
            let mut opts = target.opts(Detail::Calls, view::DEFAULT_CAP, None)?;
            opts.cmd.clone_from(&commands.session);
            opts.budget = if self.jsonl { None } else { remaining.map(|r| (r / (self.addresses.len() - i)).max(1)) };
            let addr = target.doc.resolve(id.trim_start_matches('#'))?;
            let rendered = view::show(&target.doc, addr, &LineFilter::default(), &opts)?;
            if self.jsonl {
                text.push_str(&format!("{}\n", json!({"at":address, "text":rendered})));
            } else {
                text.push_str(&format!("══ {address}\n{rendered}"));
                remaining = remaining.map(|r| r.saturating_sub(rendered.chars().count().div_ceil(4)));
            }
        }
        deliver(&text, &self.out)
    }
}
