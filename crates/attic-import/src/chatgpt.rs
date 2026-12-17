//! STUB: replaced by the Importers swarm.
use std::path::Path;

use attic_core::{Conversation, Source, SourceError, SourceKind};

pub struct ChatgptExport;

impl ChatgptExport {
    pub fn open(_path: &Path) -> Result<Self, SourceError> {
        Err(SourceError::Parse("not implemented yet".into()))
    }
}

impl Source for ChatgptExport {
    fn kind(&self) -> SourceKind {
        SourceKind::Chatgpt
    }
    fn conversations(&mut self) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        Box::new(std::iter::empty())
    }
}
