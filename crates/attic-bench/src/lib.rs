//! Attic bench: deterministic synthetic corpus, retrieval/safety evaluation
//! and the merge gate.

pub mod corpus;
pub mod eval;
pub mod gate;
pub mod rng;
pub mod semantic;

use std::path::PathBuf;

use anyhow::{Context, Result};

pub use eval::Metrics;

/// `<workspace>/bench`, resolved at compile time so it works from any cwd.
pub fn bench_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench")
}

pub fn write_json(path: &std::path::Path, m: &Metrics) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(m)? + "\n")
        .with_context(|| format!("writing {}", path.display()))
}

pub fn read_json(path: &std::path::Path) -> Result<Metrics> {
    let s = std::fs::read_to_string(path)
        .with_context(|| format!("reading {} (run `attic-bench baseline` first)", path.display()))?;
    Ok(serde_json::from_str(&s)?)
}
