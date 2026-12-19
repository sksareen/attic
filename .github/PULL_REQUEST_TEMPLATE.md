## What this changes

## How I tested it

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] Merge gate (`cargo run --release -p attic-bench -- gate`) passes, or the PR explains a baseline change

## Checklist

- [ ] No new network calls in product code
- [ ] No schema or `attic-core` trait change, or a short proposal is included above
- [ ] CHANGELOG.md updated under *Unreleased* for user-facing changes
