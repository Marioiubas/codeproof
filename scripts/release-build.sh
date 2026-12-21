#!/bin/sh
# Build the codeproof release binary the way the release workflow does, so that
# anyone can rebuild a published binary and compare its SHA-256.
#
#   sh scripts/release-build.sh x86_64-unknown-linux-musl
#
# The binary lands in ${CARGO_TARGET_DIR:-target}/<target>/release/codeproof and
# its SHA-256 is printed on the last line. Builder-specific absolute paths (the
# checkout, CARGO_HOME, HOME and the target directory) are remapped to fixed
# names so they do not end up in the binary. Use the same Rust toolchain as the
# release (see docs/RELEASE_VERIFICATION.md) to get identical bytes.
set -eu

TARGET="${1:?usage: release-build.sh <target-triple>}"
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$ROOT"

CARGO_HOME_DIR="${CARGO_HOME:-$HOME/.cargo}"

# When several prefixes match a path, rustc and GCC both apply the one given
# last, so the general prefix (HOME) comes first and the specific ones after it.
RUST_MAPS="--remap-path-prefix=${HOME}=/home --remap-path-prefix=${CARGO_HOME_DIR}=/cargo-home --remap-path-prefix=${ROOT}=/codeproof"
C_MAPS="-ffile-prefix-map=${HOME}=/home -ffile-prefix-map=${CARGO_HOME_DIR}=/cargo-home -ffile-prefix-map=${ROOT}=/codeproof"
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  mkdir -p "$CARGO_TARGET_DIR"
  TARGET_DIR=$(cd "$CARGO_TARGET_DIR" && pwd -P)
  RUST_MAPS="$RUST_MAPS --remap-path-prefix=${TARGET_DIR}=/target"
  C_MAPS="$C_MAPS -ffile-prefix-map=${TARGET_DIR}=/target"
else
  TARGET_DIR="$ROOT/target"
fi
export RUSTFLAGS="$RUST_MAPS"
export CFLAGS="$C_MAPS"

# Build scripts that stamp a date read this instead of the clock.
if [ -z "${SOURCE_DATE_EPOCH:-}" ] && command -v git >/dev/null 2>&1 \
  && git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1; then
  SOURCE_DATE_EPOCH=$(git -C "$ROOT" log -1 --format=%ct)
  export SOURCE_DATE_EPOCH
fi

# Static Linux builds compile the tree-sitter C sources with musl-gcc.
case "$TARGET" in
  *-linux-musl)
    CC_VAR="CC_$(echo "$TARGET" | tr '-' '_')"
    if eval "[ -z \"\${$CC_VAR:-}\" ]" && command -v musl-gcc >/dev/null 2>&1; then
      export "$CC_VAR=musl-gcc"
    fi
    ;;
esac

cargo build --release --locked --target "$TARGET"

BIN="$TARGET_DIR/$TARGET/release/codeproof"
if command -v sha256sum >/dev/null 2>&1; then
  sha256sum "$BIN"
else
  shasum -a 256 "$BIN"
fi
