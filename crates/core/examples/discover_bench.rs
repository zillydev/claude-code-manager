//! Times `store::discover` on the real session roots. It only reads them; with `--cache DIR` it writes
//! `DIR/discover-cache.db`.
//!
//! `cargo run --example discover_bench -p claude-code-manager-core -- [iterations] [all|claude|agy] [--cache DIR]
//! [--cold-check]`
//!
//! Iteration 1 starts from whatever DIR holds (nothing in memory); later ones hit the in-process cache. The hash
//! covers the serialized sessions, tool counts and warnings, so runs with different caches or profiles can be
//! compared for byte-identical output. `--cold-check` then discovers once more on a fresh in-memory cache and fails
//! unless its hash equals the last iteration's: a check against the live corpus that a cached run matches a cold one.

use std::time::Instant;

use claude_code_manager_core::store::{self, paths::Roots, DiscoverCache, Discovery};

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

fn hash(found: &Discovery) -> anyhow::Result<u64> {
    Ok(fnv1a(serde_json::to_string(&(&found.sessions, &found.tool_counts, &found.warnings))?.as_bytes()))
}

fn main() -> anyhow::Result<()> {
    let mut positional = Vec::new();
    let mut cache_dir = None;
    let mut cold_check = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cache" => cache_dir = Some(args.next().ok_or_else(|| anyhow::anyhow!("--cache needs a directory"))?),
            "--cold-check" => cold_check = true,
            _ => positional.push(arg),
        }
    }
    let iterations: usize = positional.first().map(|a| a.parse()).transpose()?.unwrap_or(2);
    let mode = positional.get(1).cloned().unwrap_or_else(|| "all".into());
    let env = Roots::from_env()?;
    let roots = match mode.as_str() {
        "all" => env,
        "claude" => Roots { claude: env.claude, ..Roots::default() },
        "agy" => Roots { agy: env.agy, ..Roots::default() },
        other => anyhow::bail!("unknown mode {other:?}: expected all, claude or agy"),
    };
    let cache = DiscoverCache::from_dir(cache_dir.map(Into::into));

    let mut last = None;
    for i in 1..=iterations {
        let start = Instant::now();
        let found = store::discover(&roots, &cache)?;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let h = hash(&found)?;
        println!(
            "mode={mode} iter={i} ms={ms:.1} sessions={} warnings={} hash={h:016x} cache={:?}",
            found.sessions.len(),
            found.warnings.len(),
            cache.take_stats()
        );
        last = Some(h);
    }
    if cold_check {
        let start = Instant::now();
        let cold = hash(&store::discover(&roots, &DiscoverCache::in_memory())?)?;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        println!("mode={mode} cold-check ms={ms:.1} hash={cold:016x}");
        if Some(cold) != last {
            anyhow::bail!("a cold parse hashes {cold:016x}, the cached run {:016x}", last.unwrap_or_default());
        }
    }
    Ok(())
}
