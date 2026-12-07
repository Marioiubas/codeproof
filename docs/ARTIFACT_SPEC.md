# CodeProof Artifact & Cache Specification (v0.4.0)

## 1. `.codeproof/report.json` (`schema_version = "0.4.0"`)

Each `verify` run (unless `--no-artifact`) atomically writes `.codeproof/report.json` via `NamedTempFile::new_in` + `persist`.

### Manifest Fields (`manifest: ArtifactManifest`)
- `source_tree_hash`: SHA-256 over sorted `(rel_path \0 source_bytes \0)` for all scanned files.
- `config_digest`: SHA-256 of the active `codeproof.toml` (or SHA-256 of `"default"`).
- `dependency_digest`: SHA-256 over sorted dependency manifests and lockfiles present in the root (`Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `pyproject.toml`, `poetry.lock`, `requirements.txt`, `go.mod`, `go.sum`, `pom.xml`, `build.gradle`, `build.gradle.kts`).
- `git_commit`: Full 40-character `git rev-parse HEAD` (if inside a git repository).
- `git_dirty`: `Option<bool>` from `git status --porcelain`.
- `authenticity`: `"unsigned_sha256_integrity_only"`.
- `environment`: OS, architecture, `tool_version`, `rustc --version`, `execution_mode`, and deterministic `fingerprint` SHA-256.

### Integrity vs Authenticity
`proof_hash` is a canonical **unsigned SHA-256 digest** computed over the serialized `VerificationReport` with `proof_hash` cleared. `codeproof check-proof` verifies:
1. `proof_hash_valid` — the report JSON was not modified after generation.
2. `source_tree_fresh` — no scanned source/test files changed since generation.
3. `config_fresh` — `codeproof.toml` has not changed.
4. `dependencies_fresh` — dependency manifests/lockfiles have not changed.

> **Important:** An unsigned digest detects accidental edits and stale reports, **not** adversarial forgery by someone with write access to `.codeproof/report.json`. Cryptographic signing (e.g. Sigstore/DSSE) is planned for a later release.

## 2. Mutant cache (`schema_version = "0.4.0"`)

Since v0.7.2 the cache lives outside the repository, at `$XDG_CACHE_HOME/codeproof/<sha256(project path)[..16]>/mutants.json` (falling back to `~/.cache`). A cache inside the repository could be pre-seeded by the repository itself to fake mutation results.

Cache keys hash:
`SHA-256(mutant.id \0 mutant.original \0 mutant.replacement \0 source_tree_hash \0 config_digest \0 dependency_digest \0 env_fingerprint \0 test_command)`.

Only conclusive outcomes (`Killed`, `Survived`) are persisted; `Timeout`, `CompileError`, and `InfraError` are never cached.
