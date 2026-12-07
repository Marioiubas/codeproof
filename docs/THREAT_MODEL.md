# CodeProof Threat Model & Execution Security (`v0.7.0`)

## 1. Execution Modes (`ExecutionPolicy`)

| Mode | Command Execution | Intended Use |
| --- | --- | --- |
| `static_only` | **Forbidden** (`ensure_can_execute()` fails closed) | Inspecting untrusted repositories via `codeproof scan` or `verify --skip-tests`. |
| `trusted_local` | Native execution via `sh -c` with sanitized env, 1 MiB/stream cap, and process-group `SIGKILL` timeout | Local developer repos and trusted CI runners. |
| `isolated` | Hardened Docker/Podman container (`--network none`, `--read-only`, `--cap-drop ALL`, `no-new-privileges:true`, `--pids-limit 256`, stripped host secrets/PATH); **fails closed** when image missing or daemon unreachable | Sandboxed test, coverage, and mutation execution without silent host fallback. |

## 2. Subprocess & Container Hardening

- **Environment Sanitization**: `cmd.env_clear()` clears inherited host variables and strips any variable containing `SECRET`, `TOKEN`, `KEY`, `PASS`, `CREDENTIAL`, `AUTH`, `AWS_`, `OPENAI_`, `ANTHROPIC_`, `GH_`, or `GITHUB_`. In `isolated` mode, host path variables (`PATH`, `HOME`, `CARGO_*`, `RUSTUP_HOME`, etc.) are also excluded and workspace-nested `extra_env` paths remap to `/workspace/...`.
- **Input Validation**: `ContainerIsolationConfig::validate` rejects empty values or whitespace / shell metacharacters in container image, network, memory/CPU limits, and mount paths.
- **Process-Group & Container Timeout Cleanup**: On Unix, child commands run in their own process group (`process_group(0)`). On timeout, `libc::kill(-pgid, SIGKILL)` terminates descendant processes and `isolated` mode runs `<docker|podman> rm -f <container_name>`.
- **Bounded Output & Secret Redaction**: `stdout` and `stderr` are capped at 1 MiB per stream (`output_truncated` flag) and `redact_secrets` masks high-confidence key/token patterns before persistence.

## 3. Behavioral Contracts & Artifact Attestation

- **HTTP Contracts**: Refuses non-loopback targets unless `--allow-remote-contracts` is explicitly passed; caps response reads at 1 MiB.
- **SQLite Contracts**: Rejects paths escaping the canonical workspace root and invokes `sqlite3 -readonly -json` with argument vectors (no shell).
- **Ed25519 Signing (`src/artifact.rs`)**: `codeproof keygen` writes private PEMs with `0600` permissions; `--verify-key` rejects modified or forged-rehash reports whose Ed25519 signature or `key_id` does not match.

## 4. MCP Server Containment (`codeproof mcp`)

- `--allow-root <DIR>` (defaults to CWD): `resolve_allowed_path` canonicalizes both `allow_root` and target paths, rejecting `..` traversal and symlink escapes.
- Read-only by default (since v0.7.2): `run_mutations`, `run_contracts`, and any tool call that would execute the repository's test command are refused unless the server was started with `--allow-exec`.

## 5. Remaining Trust Boundaries

- `trusted_local` executes build/test code under the OS user's permissions. Never run `verify` (without `--skip-tests`) or `mutate` on untrusted PRs in `trusted_local` mode or privileged `pull_request_target` workflows.
- `isolated` mode relies on host container daemon isolation (rootless Podman or Docker Engine); Ed25519 signing prevents post-hoc artifact tampering rather than defending against an already-compromised CI host during report generation.
