#!/usr/bin/env bash
# Live end-to-end check of `codeproof verify --exec-mode isolated` against a real
# Docker/Podman daemon. Usage: scripts/isolation-smoke.sh [path/to/codeproof] [image]
set -euo pipefail

BIN=${1:-target/debug/codeproof}
IMAGE=${2:-mirror.gcr.io/library/alpine:3.20}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

cp -R "$ROOT/fixtures/isolation-probe" "$WORK/probe"
git -C "$WORK/probe" init -q
git -C "$WORK/probe" add -A
git -C "$WORK/probe" -c user.name=ci -c user.email=ci@codeproof.invalid commit -qm probe

echo "==> 1. Hostile probe suite inside the isolation container"
# Every path and byte of the host tree, .git included: the container works on
# a private copy, so nothing it writes may show up here.
tree_hash() {
  (cd "$1" && find . \( -type f -o -type l \) -print | LC_ALL=C sort | while IFS= read -r f; do
    if [ -L "$f" ]; then printf 'L %s -> %s\n' "$f" "$(readlink "$f")"; else printf 'F %s %s\n' "$f" "$(cksum < "$f")"; fi
  done; find . -type d -print | LC_ALL=C sort) | cksum
}
BEFORE=$(tree_hash "$WORK/probe")
# Decoy credentials that must never reach the container.
export CODEPROOF_SMOKE_SECRET=decoy AWS_SECRET_ACCESS_KEY=decoy GITHUB_TOKEN_DECOY=decoy
# A private TMPDIR, to see that the workspace copy is removed after the run.
mkdir "$WORK/tmp"
TMPDIR="$WORK/tmp" "$BIN" verify "$WORK/probe" --exec-mode isolated --container-image "$IMAGE" --no-artifact \
  --format json > "$WORK/report.json" || true
python3 - "$WORK/report.json" <<'PY'
import json, os, sys
report = json.load(open(sys.argv[1]))
run = report.get("test_run") or {}
print(run.get("stdout_tail", ""))
assert run.get("passed") is True, f"probe suite did not pass inside the container: {run}"
assert "probe failures: 0" in run.get("stdout_tail", ""), "probe summary missing from the output"
assert "PASS workspace-writable" in run["stdout_tail"], "the copy was not writable"
assert "PASS git-readonly" in run["stdout_tail"], ".git was writable"
assert f"PASS uid={os.getuid()}" in run["stdout_tail"], "the container did not run as the invoking user"
assert report["manifest"]["environment"]["container_image"], "container image not recorded in manifest"
PY

echo "==> 1b. Writes inside the container never reach the host tree"
AFTER=$(tree_hash "$WORK/probe")
test "$BEFORE" = "$AFTER" || { echo "the host tree changed during the isolated run"; git -C "$WORK/probe" status --short; exit 1; }
for f in probe-results.txt escape-marker .git/hooks/pre-commit; do
  test ! -e "$WORK/probe/$f" || { echo "container write reached the host tree: $f"; exit 1; }
done
grep -q '^pub fn f() -> i32 { 1 }$' "$WORK/probe/src/lib.rs" || { echo "host src/lib.rs was modified"; exit 1; }
test -z "$(git -C "$WORK/probe" status --porcelain --ignored)" || { echo "host tree is not clean"; exit 1; }
test -z "$(ls -A "$WORK/tmp")" || { echo "the workspace copy was not removed:"; ls -la "$WORK/tmp"; exit 1; }

echo "==> 2. Repository-controlled flag injection is refused"
sed -i.bak 's/^test_command.*/&\ncontainer_image = "--privileged"/' "$WORK/probe/codeproof.toml"
if out=$("$BIN" verify "$WORK/probe" --exec-mode isolated --no-artifact 2>&1); then
  echo "injected image was accepted:"; echo "$out"; exit 1
fi
grep -q "option injection" <<<"$out" || { echo "unexpected failure: $out"; exit 1; }

echo "==> 3. Missing image fails closed (no silent trusted-local fallback)"
sed -i.bak '/^container_image/d' "$WORK/probe/codeproof.toml"
if "$BIN" verify "$WORK/probe" --exec-mode isolated --no-artifact >/dev/null 2>&1; then
  echo "isolated mode ran without a container image"; exit 1
fi

echo "==> 4. No orphan containers"
RT=$(command -v docker || command -v podman)
test -z "$("$RT" ps -aq --filter name=codeproof-)"

echo "isolation smoke: OK"
