use crate::model::{Conversation, SourceKind};

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("parse: {0}")]
    Parse(String),
}

/// Anything that yields conversations: an export importer, a coding-agent
/// history watcher, the browser extension bridge, or a test fixture.
///
/// Sources only produce data. Dedupe, redaction and indexing happen in the
/// store, so a new source never has to think about them.
pub trait Source {
    fn kind(&self) -> SourceKind;
    /// Every conversation this source can currently see. Sources that can be
    /// large should stream; the default store ingests one at a time.
    fn conversations(&mut self)
        -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_>;
}

/// A source backed by an in-memory list. Used by tests, the bench and the
/// end-to-end smoke test in CI.
pub struct FixtureSource {
    kind: SourceKind,
    items: Vec<Conversation>,
}

impl FixtureSource {
    pub fn new(kind: SourceKind, items: Vec<Conversation>) -> Self {
        FixtureSource { kind, items }
    }
}

impl Source for FixtureSource {
    fn kind(&self) -> SourceKind {
        self.kind
    }
    fn conversations(
        &mut self,
    ) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        Box::new(self.items.iter().cloned().map(Ok))
    }
}
