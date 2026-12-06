# CodeProof Roadmap (`v0.8+`)

With `v0.7.0` delivering the hardened `ExecutionMode::Isolated` Docker/Podman backend, automated native Node.js per-test `NODE_V8_COVERAGE` collection (`--collect-coverage`), Go & Java assertion data-flow (`CP009`, `CP012`), cross-file TS/JS test-helper provenance, and diff-based stale requirement invalidation (`CP014`), remaining priorities for `v0.8+` are:

1. **Automated Per-Test Instrumentation for Rust & Vitest (`v0.8`)**:
   - Single-command per-test coverage capture via `cargo-llvm-cov` and native Vitest custom reporter hooks without pre-generated coverage files.
2. **Keyless CI OIDC & Rekor Transparency Log Integration (`v0.8+`)**:
   - Complement local Ed25519 keys with ephemeral GitHub Actions OIDC / Sigstore Cosign bundle verification.
3. **Full Cross-Module Call-Graph Summaries Across All 7 Languages (`v0.8+`)**:
   - Extend cross-file helper summarization beyond TS/JS modules to Rust crates, Python packages, Go packages, and Java classes.
