#!/bin/sh
# Rebuilds docs/demo/demo.gif from a made-up vault. Needs python3 + Pillow and
# the JetBrains Mono font. Run from the repo root.
set -eu
out=$(mktemp -d)
export ATTIC_HOME="$out/home" COLUMNS=86
mkdir -p "$ATTIC_HOME"
cargo build -q --release -p attic-cli
cargo run -q --release -p attic-store --example demo_vault -- "$ATTIC_HOME/vault.db"
./target/release/attic model pull >/dev/null
B=./target/release/attic
script -qec "$B search sqlite wal" /dev/null > "$out/s1.ans"
script -qec "$B search '~my app feels slow' --limit 2" /dev/null > "$out/s2.ans"
script -qec "$B secrets" /dev/null > "$out/s3.ans"
python3 -I docs/demo/render.py "$out" docs/demo/demo.gif
rm -f docs/demo/demo-secrets.png
