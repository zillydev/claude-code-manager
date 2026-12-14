//! Fingerprints the sources, and the locked versions of the crates, that decide what a discovery cache row holds
//! (src/store/discover_cache), so a build that summarises sessions differently never serves another build's rows.
//! `discover_cache::tests` checks the list covers every module those sources import.

use std::path::Path;

/// Paths relative to the crate root. render.rs is left out on purpose: summary.rs takes only its `Heading` struct,
/// and it is the file edited most, so hashing it would cold-parse every session after most UI changes.
const SOURCES: &[&str] = &[
    "src/session/summary.rs",
    "src/session/event.rs",
    "src/session/event/provenance.rs",
    "src/session/usage.rs",
    "src/session/parse.rs",
    "src/session/display.rs",
    "src/session/status.rs",
    "src/session/tree.rs",
    "src/store/claude_discover.rs",
    "src/store/lineage.rs",
    "src/store/paths.rs",
    "src/store/discover_cache/codec.rs",
];
/// Crates whose version can change what a parse returns; their Cargo.lock entries are fingerprinted too.
const PARSE_CRATES: &[&str] = &["chrono", "serde", "serde_json", "uuid"];

fn main() {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            hash = (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for src in SOURCES {
        println!("cargo:rerun-if-changed={src}");
        let text = std::fs::read(src)
            .unwrap_or_else(|e| panic!("{src}: {e}; build.rs fingerprints it for the discovery cache, so update SOURCES"));
        eat(src.as_bytes());
        eat(&[0]);
        eat(&text);
        eat(&[0]);
    }
    // The workspace's lockfile; a published crate builds without one and fingerprints its sources alone.
    let lock = Path::new("../../Cargo.lock");
    if let Ok(text) = std::fs::read_to_string(lock) {
        println!("cargo:rerun-if-changed={}", lock.display());
        for entry in text.split("[[package]]") {
            let name = entry.lines().find_map(|l| l.strip_prefix("name = \"")?.strip_suffix('"'));
            if name.is_some_and(|n| PARSE_CRATES.contains(&n)) {
                eat(entry.as_bytes());
            }
        }
    }
    let out = Path::new(&std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("parser_fp.rs");
    std::fs::write(out, format!("\"{hash:016x}\"")).expect("write parser_fp.rs");
}
