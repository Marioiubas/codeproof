#!/usr/bin/env bash
# Deterministic test sharding for CI (v0.38). The suite's test targets are
# split across N shards so each CI job runs a part of them:
#
#   scripts/test-shards.sh targets          every test target, one per line
#   scripts/test-shards.sh list K N         the targets of shard K of N
#   scripts/test-shards.sh run K N [FILE]   run shard K of N with `cargo test`,
#                                           and record the targets it ran in FILE
#   scripts/test-shards.sh check N DIR      DIR holds shard-1.txt .. shard-N.txt,
#                                           as `run` recorded them: fail unless
#                                           every target is in exactly one
#   scripts/test-shards.sh check-os N DIR OS...
#                                           DIR holds the CI artifacts
#                                           test-shard-OS-K/shard-K.txt: run
#                                           `check` for every OS named, and
#                                           fail if one is missing (an OS
#                                           whose jobs all failed to upload)
#                                           or DIR holds an OS not named
#
# Targets: `unit` (the library's and binaries' unit tests), `doc` (doc tests)
# and `test:NAME` for each integration test (tests/NAME.rs or
# tests/NAME/main.rs, as Cargo discovers them). They are sorted and dealt out
# in turn, so the split depends only on the names, and adding a test file
# moves few others.
set -euo pipefail
cd "$(dirname "$0")/.."

targets() {
  # The list mirrors Cargo's automatic discovery: refuse to guess if the
  # manifest declares test targets by hand.
  if grep -Eq '^[[:space:]]*(\[\[test\]\]|autotests[[:space:]]*=[[:space:]]*false)' Cargo.toml; then
    echo "Cargo.toml declares test targets explicitly; teach scripts/test-shards.sh about them" >&2
    exit 2
  fi
  {
    echo unit
    echo doc
    for f in tests/*.rs; do
      if [ -e "$f" ]; then echo "test:$(basename "$f" .rs)"; fi
    done
    for f in tests/*/main.rs; do
      if [ -e "$f" ]; then echo "test:$(basename "$(dirname "$f")")"; fi
    done
  } | LC_ALL=C sort
}

shard_list() {
  local k=$1 n=$2
  [[ $n =~ ^[1-9][0-9]*$ && $k =~ ^[1-9][0-9]*$ && $k -le $n ]] || {
    echo "shard $k of $n is not valid" >&2
    exit 2
  }
  targets | awk -v k="$k" -v n="$n" '(NR - 1) % n == k - 1'
}

cmd=${1:-}
case "$cmd" in
  targets)
    targets
    ;;
  list)
    shard_list "${2:?K}" "${3:?N}"
    ;;
  run)
    k=${2:?K}
    n=${3:?N}
    out=${4:-}
    list=$(shard_list "$k" "$n")
    args=()
    doc=0
    while IFS= read -r t; do
      case "$t" in
        unit) args+=(--lib --bins) ;;
        doc) doc=1 ;;
        test:*) args+=(--test "${t#test:}") ;;
      esac
    done <<<"$list"
    echo "shard $k/$n: $(tr '\n' ' ' <<<"$list")"
    status=0
    if [ ${#args[@]} -gt 0 ]; then
      cargo test --locked --no-fail-fast "${args[@]}" || status=$?
    fi
    # Doc tests cannot be selected together with other targets.
    if [ "$doc" -eq 1 ]; then
      cargo test --locked --no-fail-fast --doc || status=$?
    fi
    if [ -n "$out" ]; then
      printf '%s\n' "$list" >"$out"
    fi
    exit "$status"
    ;;
  check)
    n=${2:?N}
    dir=${3:?DIR}
    ran=$(mktemp)
    trap 'rm -f "$ran"' EXIT
    for k in $(seq 1 "$n"); do
      f="$dir/shard-$k.txt"
      [ -f "$f" ] || { echo "shard $k of $n did not run (no $f)" >&2; exit 1; }
      grep -v '^$' "$f" >>"$ran" || true
    done
    dup=$(LC_ALL=C sort "$ran" | uniq -d)
    [ -z "$dup" ] || { echo "targets run by more than one shard: $dup" >&2; exit 1; }
    missing=$(LC_ALL=C comm -23 <(targets) <(LC_ALL=C sort "$ran"))
    [ -z "$missing" ] || { echo "targets run by no shard: $missing" >&2; exit 1; }
    extra=$(LC_ALL=C comm -13 <(targets) <(LC_ALL=C sort "$ran"))
    [ -z "$extra" ] || { echo "shards ran unknown targets: $extra" >&2; exit 1; }
    echo "$(wc -l <"$ran" | tr -d ' ') targets, each in exactly one of $n shards"
    ;;
  check-os)
    n=${2:?N}
    dir=${3:?DIR}
    shift 3
    [ "$#" -gt 0 ] || { echo "check-os: name the expected OSes" >&2; exit 2; }
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    status=0
    found=$(find "$dir" -mindepth 1 -maxdepth 1 -type d -name 'test-shard-*' |
      sed -E 's|^.*/test-shard-(.*)-[0-9]+$|\1|' | LC_ALL=C sort -u)
    for os in $found; do
      case " $* " in
        *" $os "*) ;;
        *) echo "$os: shard lists from an OS that is not expected (update EXPECTED_OS)" >&2; status=1 ;;
      esac
    done
    for os in "$@"; do
      mkdir -p "$work/$os"
      for k in $(seq 1 "$n"); do
        f="$dir/test-shard-$os-$k/shard-$k.txt"
        if [ -f "$f" ]; then cp "$f" "$work/$os/"; fi
      done
      echo "$os:"
      "$0" check "$n" "$work/$os" || status=1
    done
    exit "$status"
    ;;
  *)
    echo "usage: $0 targets | list K N | run K N [FILE] | check N DIR | check-os N DIR OS..." >&2
    exit 2
    ;;
esac
