# Attic

Attic keeps a local, searchable vault of your AI chats. Your conversations stay on
your machine, and an MCP server lets your own agents search them.

> **Status: pre-alpha, under active development.** Interfaces and file formats will
> change. Do not rely on it for your only copy of anything yet.

## What works today

- A data model for conversations, messages and sources.
- A SQLite vault with keyword search (FTS5) and hybrid search. The embedding
  step sits behind an `Embedder` trait, so models can be swapped.
- Secret redaction, applied before anything is written.
- Search by meaning with a small local model (`attic model pull`, 34 MB, runs on
  your machine). See [docs/embeddings.md](docs/embeddings.md).
- A benchmark tool (`attic-bench`) and a merge gate that blocks regressions in
  headline metrics.

## What is coming

- Importers for ChatGPT, Claude and Gemini exports.
- Importers for Claude Code, Codex and Cursor history.
- A browser extension for live sync (first version in [`extension/`](extension/README.md)).
- The `attic` command line tool.
- An MCP server so agents can query your vault.
- A desktop app built with Tauri.

## Privacy

Nothing leaves your machine. Attic makes no network calls, except an explicit model
download that you start yourself. Secrets are redacted before data is written to disk.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for how to build, test and submit changes.

## License

MIT. See [LICENSE](LICENSE).
