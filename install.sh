#!/bin/sh
# Attic installer.
#   curl -fsSL https://raw.githubusercontent.com/sksareen/attic/main/install.sh | sh
#
# Environment:
#   ATTIC_VERSION        release tag to install (default: latest), e.g. v0.1.0
#   ATTIC_INSTALL_DIR    where to put the binary (default: $HOME/.local/bin)
#   ATTIC_DOWNLOAD_BASE  override the download base URL (for testing)
set -eu

REPO="sksareen/attic"
FALLBACK="cargo install --git https://github.com/${REPO} attic-cli"

say() { printf '%s\n' "$*"; }
err() { printf 'attic install: %s\n' "$*" >&2; }
die() { err "$*"; exit 1; }

unsupported() {
  err "$1"
  err "You can build from source instead:"
  err "  $FALLBACK"
  exit 1
}

# --- platform ---------------------------------------------------------------
os=$(uname -s)
arch=$(uname -m)
case "$os" in
  Darwin) os_part="apple-darwin" ;;
  Linux)  os_part="unknown-linux-gnu" ;;
  *) unsupported "no prebuilt binary for $os." ;;
esac
case "$arch" in
  x86_64|amd64)  arch_part="x86_64" ;;
  arm64|aarch64) arch_part="aarch64" ;;
  *) unsupported "no prebuilt binary for $arch." ;;
esac
target="${arch_part}-${os_part}"
if [ "$target" = "x86_64-apple-darwin" ]; then
  err "Attic needs an Apple silicon Mac (M1 or later)."
  err "ONNX Runtime, which Attic uses for local search by meaning, has no build for Intel Macs."
  exit 1
fi
case "$target" in
  aarch64-apple-darwin|x86_64-unknown-linux-gnu|aarch64-unknown-linux-gnu) ;;
  *) unsupported "no prebuilt binary for $target." ;;
esac

# --- tools ------------------------------------------------------------------
if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q "$1" -O "$2"; }
else
  die "need curl or wget."
fi
if command -v sha256sum >/dev/null 2>&1; then
  sha_of() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum >/dev/null 2>&1; then
  sha_of() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
  die "need sha256sum or shasum to verify the download."
fi
command -v tar >/dev/null 2>&1 || die "need tar."

# --- url --------------------------------------------------------------------
if [ -n "${ATTIC_DOWNLOAD_BASE:-}" ]; then
  base="${ATTIC_DOWNLOAD_BASE%/}"
elif [ -n "${ATTIC_VERSION:-}" ]; then
  base="https://github.com/${REPO}/releases/download/${ATTIC_VERSION}"
else
  base="https://github.com/${REPO}/releases/latest/download"
fi
asset="attic-${target}.tar.gz"
install_dir="${ATTIC_INSTALL_DIR:-$HOME/.local/bin}"

tmp=$(mktemp -d 2>/dev/null || mktemp -d -t attic)
trap 'rm -rf "$tmp"' EXIT INT HUP TERM

say "Installing Attic for ${target}"
say "  downloading ${asset}"
fetch "${base}/${asset}" "$tmp/$asset" \
  || die "download failed: ${base}/${asset}"
fetch "${base}/${asset}.sha256" "$tmp/$asset.sha256" \
  || die "download failed: ${base}/${asset}.sha256"

say "  verifying checksum"
expected=$(cut -d ' ' -f 1 "$tmp/$asset.sha256" | head -n 1)
actual=$(sha_of "$tmp/$asset")
if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
  die "checksum mismatch (expected ${expected:-none}, got $actual). Nothing was installed."
fi

say "  unpacking"
mkdir "$tmp/x"
tar -xzf "$tmp/$asset" -C "$tmp/x"
bin=$(find "$tmp/x" -type f -name attic | head -n 1)
[ -n "$bin" ] || die "the archive did not contain an attic binary."

mkdir -p "$install_dir"
cp "$bin" "$install_dir/attic.new"
chmod 755 "$install_dir/attic.new"
mv -f "$install_dir/attic.new" "$install_dir/attic"

say "  installed to ${install_dir}/attic"
say ""

case ":${PATH}:" in
  *":${install_dir}:"*) ;;
  *)
    say "Note: ${install_dir} is not on your PATH. Add it with:"
    say ""
    say "  export PATH=\"${install_dir}:\$PATH\""
    say ""
    say "Put that line in ~/.zshrc or ~/.bashrc to keep it."
    say ""
    ;;
esac

say "Attic is ready. Next steps:"
say "  attic import          bring in your chat history"
say "  attic search \"...\"    find something you talked about"
say "  attic --help          see everything else"
