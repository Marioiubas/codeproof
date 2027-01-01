#!/usr/bin/env bash
# Builds the pinned CodeProof commit and steps.c into OUT, and writes down what was built.
#   build.sh OUT [CARGO_TARGET_DIR]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
pin=$(sed -n 's/^PIN = "\(.*\)"$/\1/p' "$here/harness.py")
mkdir -p "$1"
out=$(cd "$1" && pwd)
source="$out/source"
if [ ! -d "$source" ]; then
  git -C "$here" cat-file -e "$pin^{commit}" 2>/dev/null || git -C "$here" fetch --depth 1 origin "$pin"
  git -C "$here" worktree add --detach "$source" "$pin"
fi
[ "$(git -C "$source" rev-parse HEAD)" = "$pin" ]
[ -z "$(git -C "$source" status --porcelain)" ]
export CARGO_TARGET_DIR="${2:-$out/target}"
(cd "$source" && cargo build --release --locked)
cp "$CARGO_TARGET_DIR/release/codeproof" "$out/codeproof"
gcc -std=gnu11 -Wall -Wextra -Werror -O2 -shared -fPIC -o "$out/steps.so" "$here/steps.c" -ldl
sum() { sha256sum "$1" | cut -d' ' -f1; }
# No release was downloaded: the binary comes from the commit's files, so their tar stands for the archive.
archive=$(git -C "$source" archive --format=tar "$pin" | sha256sum | cut -d' ' -f1)
cat > "$out/build.json" <<JSON
{
  "revision": "$pin",
  "archive_sha256": "$archive",
  "binary_sha256": "$(sum "$out/codeproof")",
  "steps_sha256": "$(sum "$out/steps.so")",
  "rustc": "$(rustc --version)"
}
JSON
cat "$out/build.json"
