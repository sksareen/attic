//! The vault: one SQLite file holding every conversation, with FTS5 keyword
//! search and pluggable embeddings for search by meaning.

mod embed;
mod query;
mod schema;
mod store;

pub use embed::{cosine, normalize, Embedder, HashEmbedder};
pub use query::{Query, SourceFilter};
pub use store::{
    Hit, IngestStats, MatchKind, SecretChat, SecretReport, Store, StoreError, StoredConversation, VaultStats,
    HIT_END, HIT_START,
};
