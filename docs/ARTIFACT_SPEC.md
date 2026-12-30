# CodeProof Artifact & Cache Specification (v0.4.0)

## 1. `.codeproof/report.json` (`schema_version = "0.4.0"`)

Each `verify` run (unless `--no-artifact`) atomically writes `.codeproof/report.json` via `NamedTempFile::new_in` + `persist`.

### Manifest Fields (`manifest: ArtifactManifest`)
- `source_tree_hash`: SHA-256 over sorted `(rel_path \0 source_bytes \0)` for all scanned files.
- `config_digest`: SHA-256 of the active `codeproof.toml` (or SHA-256 of `"default"`).
- `dependency_digest`: SHA-256 over sorted dependency manifests and lockfiles present in the root (`Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `pyproject.toml`, `poetry.lock`, `requirements.txt`, `go.mod`, `go.sum`, `pom.xml`, `build.gradle`, `build.gradle.kts`).
- `uncommitted` (since 1.0.0-rc.6, optional): what of the scanned work tree is not in `git_commit`: tracked files that were edited, and source files that git does not track and no exclude names (those of submodules and of repositories in the tree included); at most 20, relative to the top of the work tree. Since 1.0.0-rc.14 also what was edited before the tests ran and is not any more, and, when the run left another commit checked out than it started at, every file that differs between the two (`git_commit` is the later one, and a limitation says so). Not among them is a file that the run only wrote: it was read as test results of this run in a known format, was as in the commit before it, and is no source file. That a pattern of `[project] results` matches a file is not enough. Absent when git could not say. `git_dirty` also counts every other untracked file.
- `uncommitted_digest` (since 1.0.0-rc.6, optional): SHA-256 over the paths and contents of all of those files, also beyond the first 20 (of one that the run restored, the content before the run). Absent when there are none, when one could not be read, or when files are named because another commit was checked out.
- `input_tree_digest` (since v0.23, optional): SHA-256 over every file under the root that git tracks or does not ignore, taken before the tests run (without the files of test results that the run only wrote, as in `uncommitted`; until 1.0.0-rc.13 without every file that `[project] results` matches and that changed since): relative path (its bytes, when it is not UTF-8) plus content digest, or link target for a symlink. `.git/` and `.codeproof/` are skipped. The other default excludes (`target/`, `node_modules/`, `dist/`, `build/`, `.venv/`, `__pycache__/` and tool caches such as `.pytest_cache/`) apply only to files git does not track. It covers test data, fixtures and build configuration that `source_tree_hash` does not. See [EVIDENCE_INTEGRITY.md](EVIDENCE_INTEGRITY.md).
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
5. `inputs_fresh` (since v0.23) — no non-ignored file changed (`None` for reports without `input_tree_digest`). `check-proof` exits 1 when it is `false`.

> **Important:** An unsigned digest detects accidental edits and stale reports, **not** adversarial forgery by someone with write access to `.codeproof/report.json`. Cryptographic signing (e.g. Sigstore/DSSE) is planned for a later release.

## 2. Mutant cache (`schema_version = "0.4.0"`)

Since v0.7.2 the cache lives outside the repository, at `$XDG_CACHE_HOME/codeproof/<sha256(project path)[..16]>/mutants.json` (falling back to `~/.cache`). A cache inside the repository could be pre-seeded by the repository itself to fake mutation results.

Cache keys hash:
`SHA-256(mutant.id \0 mutant.original \0 mutant.replacement \0 source_tree_hash:input_tree_digest \0 config_digest \0 dependency_digest \0 env_fingerprint \0 test_command)`. The input tree digest (since v0.22.1) covers every file copied into the sandbox, so changing a test oracle invalidates cached outcomes. An output file written into the tree and not ignored (for example `mutate -o out.json` at the root) is an input to the next run and causes a cache miss: write outputs under `.codeproof/`, outside the tree, or add them to `.gitignore`.

Only conclusive outcomes (`Killed`, `Survived`) are persisted; `Timeout`, `CompileError`, and `InfraError` are never cached.
