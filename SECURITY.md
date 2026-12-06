# Security Policy

## Execution Modes & Trust Boundaries

- **Static-only inspection (`codeproof scan`, `codeproof verify --skip-tests`)** parses source files with `tree-sitter` and never executes repository commands. Use this mode on untrusted third-party repositories when container isolation is not available.
- **Trusted local verification (`--exec-mode trusted-local`, default)** executes repository `test_command`, `coverage_command`, CLI contract commands, and mutation workers natively with sanitized environment variables, Unix process-group kill (`SIGKILL`) on timeout, 1 MiB per-stream bounded output capture, and secret redaction — still under the OS user's filesystem and network permissions. Do **not** run `trusted_local` execution on untrusted PRs inside privileged CI workflows such as `pull_request_target`.
- **Isolated container execution (`--exec-mode isolated --container-image <IMAGE>`)** runs repository commands inside Docker or Podman with `--network none`, `--read-only` rootfs (ephemeral `/tmp`), `--cap-drop ALL`, `no-new-privileges:true`, `--pids-limit 256`, stripped host secrets/PATH variables, shell-metacharacter validation, and container `rm -f` cleanup on timeout. If `--container-image` is omitted or no Docker/Podman daemon is reachable, execution fails closed and never falls back to `trusted-local`.

## Contract & Artifact Safeguards

- **HTTP contracts**: Restricted to loopback hosts by default (`--allow-remote-contracts` required for non-loopback targets) with 1 MiB bounded response reads.
- **SQLite contracts**: Canonicalizes `--db-path` inside the workspace root (rejecting `..` and symlink escapes) and executes `sqlite3 -readonly -json` directly without shell interpolation.
- **Proof attestation**: Unsigned artifacts record `unsigned_sha256_integrity_only`; pass `--sign-key <PRIV.pem>` and `check-proof --verify-key <PUB.pem>` for OpenSSL Ed25519 authenticity verification (`0600` private key permissions).

## MCP Server Containment

When exposing `codeproof mcp` to an AI agent, pass `--allow-root <WORKSPACE>` and `--read-only` unless you explicitly intend to let the agent execute local test suites within that workspace.

## Reporting Vulnerabilities

If you discover a path-traversal escape, container flag injection, secret-redaction bypass, or execution-policy bypass, please use GitHub's private security advisory reporting on this repository rather than opening a public issue with exploit details.
