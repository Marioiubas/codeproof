# Contributing to CodeProof

Thank you for your interest in contributing to **CodeProof**!

## Architecture Overview

- `src/language.rs` — Supported languages (`Rust`, `TypeScript`, `Tsx`, `JavaScript`, `Python`, `Go`, `Java`) and test-file conventions.
- `src/analyzer/` — Tree-sitter AST integrity, secret, mocking, suppression, and test-quality detectors (`CP001`–`CP008`).
- `src/dataflow.rs` — Conservative intraprocedural reaching-definitions (`CP009`, `CP012`, `CP013`) across TS/JS, Rust, Python, Go, and Java, plus two-pass cross-file TS/JS helper provenance (`resolve_ts_helper_exports`).
- `src/runtime.rs` — LCOV, Istanbul/Vitest, native `NODE_V8_COVERAGE`, explicit `per_test` JSON, and automated `--collect-coverage` per-test Node V8 runner (`CP010`, `CP011`, `ExecutionGraph`).
- `src/contracts/` — Opt-in behavioral contract adapters (`http.rs`, `cli.rs`, `sqlite.rs`).
- `src/mutation/` — AST-guided mutant operators (`operators.rs`) and coverage-guided two-stage fast-fail runner (`mod.rs`).
- `src/exec.rs` & `src/runner.rs` — `ExecutionPolicy` (`StaticOnly`, `TrustedLocal`, `Isolated`), hardened Docker/Podman runner, sanitized env, process-group kill, bounded pipes, secret redaction.
- `src/cache.rs` — Content-addressed SHA-256 mutant cache invalidating on source, config, dependencies, and environment fingerprint.
- `src/bench.rs` — Three-tier CodeProof Bench (`regression`, `dev`, `heldout`, `all`) with per-language metrics and 95% Wilson CIs.
- `src/verifier.rs`, `src/artifact.rs`, `src/compare.rs` — 6-state requirement evaluation, `CP014` diff invalidation, OpenSSL Ed25519 signing/checking, baseline regression diffing.
- `src/report.rs`, `src/sarif.rs`, `src/html.rs`, `src/doctor.rs`, `src/discover.rs`, `src/metrics.rs`, `src/git_diff.rs` — Output renderers, complexity metrics, DX commands.
- `src/mcp.rs` — Contained stdio JSON-RPC 2.0 MCP server (9 tools).

## Adding a New Language Analyzer or Data-Flow Pass

1. Add the `tree-sitter-<lang>` crate to `Cargo.toml` (matching `tree-sitter-language 0.1`).
2. Register the extension and test-file pattern in `src/language.rs` and `detect_test_command` in `src/config.rs`.
3. Implement `src/analyzer/<lang>.rs` emitting `Finding`s and `TestCase`s, and add conservative data-flow in `src/dataflow.rs` if applicable.
4. Add mutant operators in `src/mutation/operators.rs`, complexity nodes in `src/metrics.rs`, and symbol extraction in `src/discover.rs`.
5. Add `@req(...)` tests in `tests/`, labeled cases in `src/bench.rs` (`dev`), and register requirements in `codeproof.toml`. Do not tune detectors against external held-out corpora.

## Contributing Held-out Cases

If you are not a CodeProof author, you can add to the external held-out
corpus in `fixtures/heldout`, the only accuracy measurement CodeProof's
authors do not build themselves.

1. Read [docs/HELDOUT_LABELLING.md](docs/HELDOUT_LABELLING.md). Pick a rule
   from [docs/RULES.md](docs/RULES.md) and find excerpts of public code that
   do, and that look like but do not, contain its defect. Do not run
   CodeProof on them.
2. Add each case under `fixtures/heldout/<RULE>/` in the format of
   `fixtures/bench` with `contributor`, two `labels`, and `adjudicated_by`
   if the labels disagree. Each labeller labels without seeing the other's
   label.
3. Open a pull request from your own account. Each labeller confirms their
   labels in a review comment from theirs.
4. Run `cargo run -- bench --suite heldout --format markdown --output docs/HELDOUT.md`
   and commit the regenerated file. Expect exit `3` (INCONCLUSIVE) until the
   corpus has both positives and negatives and the labellers' kappa reaches
   0.6.

Authors review these pull requests for format, licence and the identity
trail only; they never write or relabel held-out cases.

## Verification Before Opening a PR

CodeProof dogfoods itself in CI. Every PR must pass:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- bench --suite regression
cargo run -- bench --suite dev
cargo run -- verify .
cargo run -- check-proof .
```

## CI Time: Test Shards and the Suite-Growth Gate

CI runs the test suite in three shards per OS (`scripts/test-shards.sh`): the test targets (`unit`, `doc` and one per `tests/*.rs`) are sorted by name and dealt out in turn, and the `test-shards` job checks that on every OS each target ran in exactly one shard. A new `tests/*.rs` file joins a shard automatically. `scripts/test-shards.sh list K 3` shows what shard K runs; `scripts/test-shards.sh run K 3` runs it locally.

The `suite-growth` job fails when the number of tests (`cargo test --lib --bins --tests -- --list`) is more than 20% above the last release's, recorded in `.github/suite-baseline.json`, unless the changelog's top release section has a line starting `Test suite growth:` with the reason. Durations are reported (the self-verify step writes its test-run time to the job summary) but not gated: they vary too much on shared runners. After tagging a release, refresh the baseline:

```bash
cargo test --locked --lib --bins --tests -- --list > list.txt 2> list.err
cargo run --example suite_growth -- --write-baseline .github/suite-baseline.json \
  --list list.txt --binaries "$(grep -c 'Running ' list.err)" --release X.Y.Z
```
