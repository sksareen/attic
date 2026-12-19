# Contributing to Attic

Thanks for looking at Attic. It is pre-alpha, so expect things to move.

By taking part you agree to the [Code of Conduct](CODE_OF_CONDUCT.md). Report
security problems privately, as described in [SECURITY.md](SECURITY.md).

## Build and test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI runs these on Linux and macOS for every push and pull request.

## Merge gate

Every PR runs `attic-bench gate`. A PR that regresses a headline metric beyond its
noise band is blocked.

- Do not update the baseline as a side effect of a change.
- If a baseline update is intended, run `attic-bench baseline` in a PR of its own
  (or clearly separated in the PR) and explain in the PR description why the new
  numbers are expected.

## Frozen schema

The schema in `crates/attic-store/src/schema.rs` and the traits in `attic-core` are
frozen for v0.1.

- Changes to the schema or the traits need a short written proposal in the PR
  description.
- New migrations are appended. Existing migrations are never edited.

## Privacy rules

Attic keeps your data on your machine. Contributions must follow these rules:

- No network calls in product code, except an explicit, user-initiated model download.
- Redaction runs before anything is written to the vault.

## Changelog

Add a line under *Unreleased* in [CHANGELOG.md](CHANGELOG.md) for anything a user
would notice.

## Releasing

1. Move *Unreleased* in `CHANGELOG.md` to the new version with today's date.
2. Bump `version` in `Cargo.toml` and `extension/manifest.json`.
3. Tag `vX.Y.Z` on `main` and push the tag. The release workflow builds macOS and
   Linux binaries with SHA-256 checksums.
