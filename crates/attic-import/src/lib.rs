//! Importers. Each format is a [`attic_core::Source`]. [`open`] looks at a
//! path (an export zip, an extracted folder, a JSON file, or a coding-agent
//! history folder) and returns the right one.
//!
//! Contract for every importer (checked by tests and the bench):
//! - Never drop a user or assistant message that has text. System and hidden
//!   tool plumbing may be skipped; say so in the module docs.
//! - `external_id` is the source's own stable id, so re-imports dedupe.
//! - Timestamps are Unix milliseconds. Missing per-message times are `None`.
//! - Unknown fields are ignored; a missing required field is a `SourceError::Parse`
//!   naming the file and the field.
//! - No network access, ever.

use std::path::{Path, PathBuf};

use attic_core::{Source, SourceError, SourceKind};

pub mod chatgpt;
pub mod claude;
pub mod claude_code;
pub mod codex;
pub mod gemini;
mod util;

/// What [`detect`] found at a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    pub kind: SourceKind,
    pub path: PathBuf,
}

/// Work out which importer handles `path`, without importing.
pub fn detect(path: &Path) -> Result<Detected, SourceError> {
    util::detect(path)
}

/// Open the importer for `path`.
pub fn open(path: &Path) -> Result<Box<dyn Source>, SourceError> {
    let d = detect(path)?;
    Ok(match d.kind {
        SourceKind::Chatgpt => Box::new(chatgpt::ChatgptExport::open(&d.path)?),
        SourceKind::Claude => Box::new(claude::ClaudeExport::open(&d.path)?),
        SourceKind::Gemini => Box::new(gemini::GeminiTakeout::open(&d.path)?),
        SourceKind::ClaudeCode => Box::new(claude_code::ClaudeCodeHistory::open(&d.path)?),
        SourceKind::Codex => Box::new(codex::CodexHistory::open(&d.path)?),
        other => return Err(SourceError::Parse(format!("no importer for {}", other.as_str()))),
    })
}

/// Default on-disk history folders for coding agents, if they exist on this machine.
pub fn default_agent_dirs() -> Vec<Detected> {
    let mut out = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for (kind, rel) in [
            (SourceKind::ClaudeCode, ".claude/projects"),
            (SourceKind::Codex, ".codex/sessions"),
        ] {
            let p = home.join(rel);
            if p.is_dir() {
                out.push(Detected { kind, path: p });
            }
        }
    }
    out
}
