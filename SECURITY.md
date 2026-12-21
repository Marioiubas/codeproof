# Security Policy

## Execution Modes & Trust Boundaries

- **Static-only inspection (`codeproof scan`, `codeproof verify --skip-tests`)** parses source files with `tree-sitter` and never executes repository commands. Use this mode on untrusted third-party repositories when container isolation is not available.
- **Trusted local verification (`--exec-mode trusted-local`, default)** executes repository `test_command`, `coverage_command`, CLI contract commands, and mutation workers natively with sanitized environment variables, Unix process-group kill (`SIGKILL`) on timeout, 1 MiB per-stream bounded output capture, and secret redaction — still under the OS user's filesystem and network permissions. Do **not** run `trusted_local` execution on untrusted PRs inside privileged CI workflows such as `pull_request_target`.
- **Isolated container execution (`--exec-mode isolated --container-image <IMAGE>`)** runs repository commands inside Docker or Podman, on a private copy of the work tree (since 0.38), with `--network none`, `--read-only` rootfs (ephemeral `/tmp`), `--cap-drop ALL`, `no-new-privileges:true`, `--pids-limit 256`, stripped host secrets/PATH variables, shell-metacharacter validation, and container `rm -f` cleanup on timeout. If `--container-image` is omitted or no Docker/Podman daemon is reachable, execution fails closed and never falls back to `trusted-local`.

## Contract & Artifact Safeguards

- **HTTP contracts**: Restricted to loopback hosts by default (`--allow-remote-contracts` required for non-loopback targets) with 1 MiB bounded response reads.
- **SQLite contracts**: Canonicalizes `--db-path` inside the workspace root (rejecting `..` and symlink escapes) and executes `sqlite3 -safe -readonly -json` directly without shell interpolation.
- **Proof attestation**: Unsigned artifacts record `unsigned_sha256_integrity_only`; pass `--sign-key <PRIV.pem>` and `check-proof --verify-key <PUB.pem>` for OpenSSL Ed25519 authenticity verification. `codeproof keygen` creates the private key owner-only (`0600` on Unix) and never overwrites a key; on Unix a signing key that other users can write or replace (another owner, or a directory others can write) is refused. Release checksums, and `install.sh` with them, are signed keylessly; see [docs/RELEASE_VERIFICATION.md](docs/RELEASE_VERIFICATION.md).

## MCP Server Containment

When exposing `codeproof mcp` to an AI agent, pass `--allow-root <WORKSPACE>`. The server is read-only by default (since 0.7.2): it executes the repository's test suite, mutations or contracts only when started with `--allow-exec`. The same holds for `codeproof api`, where `--allow-exec` also requires a bearer token on every listener, loopback included (since 0.39).

## Threat Model, Review and Releases

- [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) states each security claim and the tests that check it.
- [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) is the package for external reviewers: scope, build and test instructions, and known limitations.
- [docs/RELEASE_VERIFICATION.md](docs/RELEASE_VERIFICATION.md) explains how to verify a downloaded release: checksums, the Sigstore signature, build provenance and the SBOM.

## Reporting Vulnerabilities

If you discover a path-traversal escape, container flag injection, secret-redaction bypass, or execution-policy bypass, please use GitHub's private security advisory reporting on this repository rather than opening a public issue with exploit details.
