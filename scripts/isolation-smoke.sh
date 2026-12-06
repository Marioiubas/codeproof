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
# Decoy credentials that must never reach the container.
export CODEPROOF_SMOKE_SECRET=decoy AWS_SECRET_ACCESS_KEY=decoy GITHUB_TOKEN_DECOY=decoy
"$BIN" verify "$WORK/probe" --exec-mode isolated --container-image "$IMAGE" --no-artifact --format json \
  > "$WORK/report.json" || true
cat "$WORK/probe/probe-results.txt"
python3 - "$WORK/report.json" <<'PY'
import json, sys
report = json.load(open(sys.argv[1]))
run = report.get("test_run") or {}
assert run.get("passed") is True, f"probe suite did not pass inside the container: {run}"
assert report["manifest"]["environment"]["container_image"], "container image not recorded in manifest"
PY
grep -q '^probe failures: 0$' "$WORK/probe/probe-results.txt"
test "$(stat -c %u "$WORK/probe/probe-results.txt" 2>/dev/null || stat -f %u "$WORK/probe/probe-results.txt")" = "$(id -u)" \
  || { echo "workspace file not owned by invoking user"; exit 1; }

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
