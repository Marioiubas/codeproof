#!/usr/bin/env bash
# Scans pinned real repositories with `codeproof scan` and compares per-rule
# finding counts with corpus/baseline.json.
#
# Fails when CodeProof crashes or errors on real code (any exit other than
# 0 or 1), or when the numbers move on code that did not change:
#   - a rule's count rises above the baseline (a new false-positive source
#     until shown otherwise);
#   - a rule's count drops by more than 10% and more than 2 findings, or to
#     zero, in a repository or across the corpus (a detector that silently
#     stopped firing);
#   - files scanned or tests found drop by more than 2% (the scanner
#     stopped seeing code);
#   - a baseline repository produced no result, or a scanned repository
#     has no baseline (the comparison would be one-sided);
#   - the report differs between one worker without the cache, N workers
#     filling the cache, and N workers replaying it (analysis must not
#     depend on the worker count or on the cache).
# Run with --update to rewrite the baseline after an intended change.
#
# Usage: scripts/corpus.sh <codeproof-binary> <work-dir> [--update]
set -euo pipefail

bin=$1
work=$2
update=${3:-}
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$work"

status=0
while read -r repo sha; do
  case "$repo" in '' | '#'*) continue ;; esac
  name=${repo##*/}
  dir="$work/$name"
  if [ ! -d "$dir/.git" ]; then
    git init -q "$dir"
    git -C "$dir" fetch -q --depth 1 "https://github.com/$repo.git" "$sha"
    git -C "$dir" checkout -q FETCH_HEAD
  fi
  set +e
  "$bin" --color never scan "$dir" --format json --output "$work/$name.json" 2>"$work/$name.err"
  code=$?
  set -e
  if [ "$code" -ne 0 ] && [ "$code" -ne 1 ]; then
    echo "::error::codeproof scan exited $code on $repo@$sha"
    cat "$work/$name.err"
    status=1
  fi
  # Determinism: one worker without the cache, then N workers filling and
  # replaying a fresh cache, must all write the same bytes.
  cache="$work/.analysis-cache-$name"
  rm -rf "$cache"
  set +e
  "$bin" --color never scan "$dir" --format json --jobs 1 --no-cache --output "$work/$name.jobs1" 2>/dev/null
  CODEPROOF_CACHE_DIR="$cache" "$bin" --color never scan "$dir" --format json --output "$work/$name.fill" 2>/dev/null
  CODEPROOF_CACHE_DIR="$cache" "$bin" --color never scan "$dir" --format json --output "$work/$name.warm" 2>/dev/null
  set -e
  for variant in jobs1 fill warm; do
    if ! cmp -s "$work/$name.json" "$work/$name.$variant"; then
      echo "::error::$repo: the $variant report differs from the default scan"
      status=1
    fi
  done
  rm -rf "$cache"
done < "$root/corpus/repos.txt"

python3 - "$work" "$root/corpus/baseline.json" "$update" <<'PY' || status=1
import collections, json, os, sys

work, baseline_path, update = sys.argv[1], sys.argv[2], sys.argv[3] == "--update"
current = {}
for name in sorted(os.listdir(work)):
    if not name.endswith(".json"):
        continue
    with open(os.path.join(work, name)) as fh:
        data = json.load(fh)
    counts = collections.Counter(f["kind"] for f in data["findings"])
    current[name[:-5]] = {
        "files": data["files_scanned"],
        "tests": data["test_cases_found"],
        "findings": dict(sorted(counts.items())),
    }

if update:
    with open(baseline_path, "w") as fh:
        json.dump(current, fh, indent=2, sort_keys=True)
        fh.write("\n")
    print(f"baseline updated: {baseline_path}")
    sys.exit(0)

baseline = json.load(open(baseline_path)) if os.path.exists(baseline_path) else {}
rules = sorted({r for v in list(current.values()) + list(baseline.values()) for r in v["findings"]})
lines = ["## CodeProof corpus scan", "",
         "Finding counts on pinned real repositories (baseline → now). These are raw counts, not verified defects.", "",
         "| Repository | Files | Tests | " + " | ".join(rules) + " |",
         "| --- | ---: | ---: | " + " | ".join("---:" for _ in rules) + " |"]
rises = []
problems = []
for repo in sorted(set(baseline) - set(current)):
    problems.append(f"{repo}: in the baseline but produced no scan result")
for repo in sorted(set(current) - set(baseline)):
    problems.append(f"{repo}: scanned but has no baseline; run with --update")
def dropped(b, c, rel, absolute=0):
    return b > 0 and (b - c) > absolute and (b - c) / b > rel
for repo, cur in sorted(current.items()):
    base = baseline.get(repo, {"findings": {}})
    cells = []
    for r in rules:
        b, c = base["findings"].get(r, 0), cur["findings"].get(r, 0)
        cells.append(str(c) if b == c else f"{b} → **{c}**")
        if c > b:
            rises.append(f"{repo}: {r} {b} → {c}")
        elif repo in baseline and (dropped(b, c, 0.10, 2) or (b > 0 and c == 0)):
            problems.append(f"{repo}: {r} dropped {b} → {c}")
    if repo in baseline:
        for field in ("files", "tests"):
            b, c = base.get(field, 0), cur[field]
            if dropped(b, c, 0.02):
                problems.append(f"{repo}: {field} dropped {b} → {c}")
    lines.append(f"| {repo} | {cur['files']} | {cur['tests']} | " + " | ".join(cells) + " |")
# A detector can die across the corpus while every per-repository count
# stays within tolerance; compare the totals over repositories in both.
common = sorted(set(baseline) & set(current))
for r in rules:
    b = sum(baseline[x]["findings"].get(r, 0) for x in common)
    c = sum(current[x]["findings"].get(r, 0) for x in common)
    if dropped(b, c, 0.10, 2) or (b > 0 and c == 0):
        problems.append(f"corpus total: {r} dropped {b} → {c}")
report = "\n".join(lines) + "\n"
print(report)
summary = os.environ.get("GITHUB_STEP_SUMMARY")
if summary:
    with open(summary, "a") as fh:
        fh.write(report)
for r in rises:
    print(f"::error::finding count rose on unchanged code: {r}")
for p in problems:
    print(f"::error::corpus regression: {p}")
if rises or problems:
    print("If the change is intended, run scripts/corpus.sh <bin> <dir> --update and commit corpus/baseline.json.")
    sys.exit(1)
PY
exit "$status"
