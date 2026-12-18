//! Schema and migrations. Version is tracked with `PRAGMA user_version`.
//! Frozen for v0.1: changes after day 2 need a proposal (see CONTRIBUTING).

pub const MIGRATIONS: &[&str] = &[
    // v1
    r#"
    CREATE TABLE conversations (
        id            INTEGER PRIMARY KEY,
        short_id      TEXT NOT NULL UNIQUE,
        source        TEXT NOT NULL,
        external_id   TEXT NOT NULL,
        title         TEXT NOT NULL,
        model         TEXT,
        created_at    INTEGER NOT NULL,
        updated_at    INTEGER NOT NULL,
        UNIQUE(source, external_id)
    );
    CREATE INDEX conversations_updated ON conversations(updated_at DESC);

    CREATE TABLE messages (
        id              INTEGER PRIMARY KEY,
        conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
        seq             INTEGER NOT NULL,
        role            TEXT NOT NULL,
        text            TEXT NOT NULL,
        created_at      INTEGER,
        hash            TEXT NOT NULL UNIQUE
    );
    CREATE INDEX messages_conv ON messages(conversation_id, seq);

    -- One row per conversation: title weighted separately from body text.
    CREATE VIRTUAL TABLE conv_fts USING fts5(
        title, body,
        tokenize = 'porter unicode61 remove_diacritics 2'
    );

    CREATE TABLE embeddings (
        conversation_id INTEGER PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
        model           TEXT NOT NULL,
        dim             INTEGER NOT NULL,
        vector          BLOB NOT NULL
    );

    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    // v2: where secrets were redacted, so `attic secrets` can say which keys to rotate.
    // Holds no secret: kind, a 12-hex fingerprint and a hint like `sk-proj-…Xa9f`.
    r#"
    CREATE TABLE secret_sightings (
        id              INTEGER PRIMARY KEY,
        conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
        seq             INTEGER NOT NULL,   -- message seq, or -1 for the title
        kind            TEXT NOT NULL,
        fingerprint     TEXT NOT NULL,
        hint            TEXT NOT NULL,
        seen_at         INTEGER,
        UNIQUE(conversation_id, seq, fingerprint)
    );
    CREATE INDEX secret_sightings_fp ON secret_sightings(fingerprint);
    "#,
];
