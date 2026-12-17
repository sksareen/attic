//! STUB: replaced by the Importers swarm.
use std::path::Path;

use attic_core::SourceError;

use crate::Detected;

pub(crate) fn detect(path: &Path) -> Result<Detected, SourceError> {
    Err(SourceError::Parse(format!("unrecognised: {}", path.display())))
}
