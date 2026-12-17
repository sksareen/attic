//! Core types shared by every Attic crate.
//!
//! The data model is deliberately small: a [`Conversation`] holds ordered
//! [`Message`]s and comes from exactly one [`SourceKind`]. Every message has a
//! content hash, which is what makes re-imports and overlapping sources
//! (an export plus live sync of the same chat) deduplicate for free.

pub mod model;
pub mod redact;
pub mod source;

pub use model::{Conversation, Message, Role, SourceKind};
pub use redact::{redact, Redaction};
pub use source::{FixtureSource, Source, SourceError};
