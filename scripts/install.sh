#!/bin/sh
# CodeProof installer: downloads a prebuilt release archive, verifies its SHA-256
# checksum against the release's SHA256SUMS.txt, and installs the binary.
#
#   curl -fsSL https://github.com/Marioiubas/codeproof/releases/latest/download/install.sh | sh
#   sh install.sh v0.7.2            # specific version
#
# When cosign is on PATH, the installer also checks the keyless Sigstore
# signature of SHA256SUMS.txt (SHA256SUMS.txt.sigstore.json, published from
# v0.39.0 on) against this repository's release workflow for the tag; for
# v0.39.0 and later a missing signature is an error, not a skipped check.
# See docs/RELEASE_VERIFICATION.md for the full set of checks.
#
# Environment overrides:
#   CODEPROOF_INSTALL_DIR   install directory (default: $HOME/.local/bin)
#   CODEPROOF_DOWNLOAD_URL  base URL holding the archives + SHA256SUMS.txt
#                           (default: the GitHub release for the requested tag)
#   CODEPROOF_REQUIRE_SIGNATURE=1
#                           fail unless cosign is installed and the signature of
#                           SHA256SUMS.txt verifies
set -eu

REPO="Marioiubas/codeproof"
VERSION="${1:-latest}"
INSTALL_DIR="${CODEPROOF_INSTALL_DIR:-$HOME/.local/bin}"

say() { printf 'codeproof-install: %s\n' "$*" >&2; }
die() { say "error: $*"; exit 1; }

need() { command -v "$1" >/dev/null 2>&1 || die "required command not found: $1"; }
need uname
need tar
need mktemp

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL --proto '=https,http' -o "$2" "$1"; }
  resolve_latest() { curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q -O "$2" "$1"; }
  resolve_latest() { wget -q -S --spider "https://github.com/$REPO/releases/latest" 2>&1 | sed -n 's/^ *[Ll]ocation: *//p' | tail -1; }
else
  die "curl or wget is required"
fi

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | cut -d' ' -f1; }
elif command -v shasum >/dev/null 2>&1; then
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
else
  die "sha256sum or shasum is required to verify the download"
fi

os=$(uname -s)
arch=$(uname -m)
case "$os/$arch" in
  Linux/x86_64 | Linux/amd64) target="x86_64-unknown-linux-musl" ;;
  Linux/aarch64 | Linux/arm64) target="aarch64-unknown-linux-musl" ;;
  Darwin/arm64) target="aarch64-apple-darwin" ;;
  Darwin/x86_64) target="x86_64-apple-darwin" ;;
  *) die "no prebuilt binary for $os/$arch; install from source with: cargo install --locked --git https://github.com/$REPO" ;;
esac

if [ "$VERSION" = "latest" ]; then
  [ -z "${CODEPROOF_DOWNLOAD_URL:-}" ] || die "CODEPROOF_DOWNLOAD_URL requires an explicit version"
  VERSION=$(resolve_latest | sed 's#.*/tag/##')
  [ -n "$VERSION" ] || die "could not resolve the latest release"
fi
case "$VERSION" in v*) ;; *) VERSION="v$VERSION" ;; esac
case "$VERSION" in *[!A-Za-z0-9._-]*) die "invalid version: $VERSION" ;; esac

BASE="${CODEPROOF_DOWNLOAD_URL:-https://github.com/$REPO/releases/download/$VERSION}"
ARCHIVE="codeproof-$VERSION-$target.tar.gz"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

say "downloading $ARCHIVE"
fetch "$BASE/$ARCHIVE" "$tmp/$ARCHIVE" || die "download failed: $BASE/$ARCHIVE"
fetch "$BASE/SHA256SUMS.txt" "$tmp/SHA256SUMS.txt" || die "download failed: $BASE/SHA256SUMS.txt"

require_sig="${CODEPROOF_REQUIRE_SIGNATURE:-0}"
# Releases from v0.39.0 on are signed: a missing bundle there means the
# download was tampered with (or a mirror dropped it), not an old release.
signed_release() {
  v=${VERSION#v}
  major=${v%%.*}
  rest=${v#*.}
  minor=${rest%%.*}
  case "$major$minor" in *[!0-9]* | "") return 1 ;; esac
  [ "$major" -gt 0 ] || [ "$minor" -ge 39 ]
}
if command -v cosign >/dev/null 2>&1; then
  if fetch "$BASE/SHA256SUMS.txt.sigstore.json" "$tmp/SHA256SUMS.txt.sigstore.json" 2>/dev/null; then
    cosign verify-blob \
      --bundle "$tmp/SHA256SUMS.txt.sigstore.json" \
      --certificate-identity "https://github.com/$REPO/.github/workflows/release.yml@refs/tags/$VERSION" \
      --certificate-oidc-issuer "https://token.actions.githubusercontent.com" \
      "$tmp/SHA256SUMS.txt" >/dev/null 2>&1 \
      || die "the Sigstore signature of SHA256SUMS.txt does not verify for $REPO $VERSION"
    say "signature of SHA256SUMS.txt verified (cosign)"
  elif [ "$require_sig" = "1" ]; then
    die "no SHA256SUMS.txt.sigstore.json for $VERSION (signed releases start at v0.39.0)"
  elif signed_release; then
    die "no SHA256SUMS.txt.sigstore.json for $VERSION, which is a signed release; refusing to install it unverified"
  else
    say "note: no signature bundle for $VERSION; checked the SHA-256 only"
  fi
elif [ "$require_sig" = "1" ]; then
  die "CODEPROOF_REQUIRE_SIGNATURE=1 needs cosign on PATH"
fi

expected=$(awk -v f="$ARCHIVE" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS.txt")
[ -n "$expected" ] || die "$ARCHIVE is not listed in SHA256SUMS.txt"
actual=$(sha256 "$tmp/$ARCHIVE")
[ "$expected" = "$actual" ] || die "checksum mismatch for $ARCHIVE (expected $expected, got $actual)"
say "checksum verified ($actual)"

tar -xzf "$tmp/$ARCHIVE" -C "$tmp"
mkdir -p "$INSTALL_DIR"
install_bin="$INSTALL_DIR/codeproof"
# A name nobody can have put a link at.
staged=$(mktemp "$INSTALL_DIR/.codeproof.XXXXXX")
cp "$tmp/codeproof-$VERSION-$target/codeproof" "$staged"
chmod 755 "$staged"
mv -f "$staged" "$install_bin"

say "installed $("$install_bin" --version) to $install_bin"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) say "note: $INSTALL_DIR is not on your PATH" ;;
esac
