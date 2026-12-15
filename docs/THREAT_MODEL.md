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
- **SQLite Contracts**: Rejects paths escaping the canonical workspace root and invokes `sqlite3 -safe -readonly -batch -bail -init /dev/null -json` with argument vectors (no shell). Queries containing sqlite3 dot-commands (`.shell`, `.system`, `.output`, ...) are rejected; `-safe` additionally blocks `ATTACH`, `load_extension` and file I/O functions. Before v0.7.2, `-readonly` alone did **not** prevent `.shell`, so a repository-supplied query could run host commands.
- **Host-side contracts in isolated mode**: SQLite and HTTP contracts run on the host, not in the container, so they are skipped in `isolated` mode. CLI contracts run through the container like tests.
- **Remote HTTP targets**: allowed only when the operator passes `--allow-remote-contracts` **and** the repository sets `allow_remote = true`.
- **Ed25519 Signing (`src/artifact.rs`)**: `codeproof keygen` writes private PEMs with `0600` permissions; `--verify-key` rejects modified or forged-rehash reports whose Ed25519 signature or `key_id` does not match.

## 4. MCP Server Containment (`codeproof mcp`)

- `--allow-root <DIR>` (defaults to CWD): `resolve_allowed_path` canonicalizes both `allow_root` and target paths, rejecting `..` traversal and symlink escapes.
- Read-only by default (since v0.7.2): `run_mutations`, `run_contracts`, and any tool call that would execute the repository's test command are refused unless the server was started with `--allow-exec`.

## 5. Remaining Trust Boundaries

- `trusted_local` executes build/test code under the OS user's permissions. Never run `verify` (without `--skip-tests`) or `mutate` on untrusted PRs in `trusted_local` mode or privileged `pull_request_target` workflows.
- `isolated` mode relies on host container daemon isolation (rootless Podman or Docker Engine); Ed25519 signing prevents post-hoc artifact tampering rather than defending against an already-compromised CI host during report generation.

## 5. Untrusted Repository Metadata (since v0.7.2)

- **Git**: every git call (`rev-parse`, `status`, `diff`) goes through `git::hardened_git`, which disables `core.fsmonitor`, hooks, external diff, textconv, pager and lazy fetch, and neutralises every configured clean/smudge/process filter driver. A repository's `.git/config` or `.gitattributes` cannot make CodeProof run commands on the host.
- **Git refs**: `--diff` / MCP `diff_ref` values are resolved with `git rev-parse --verify --end-of-options` and refused if they could be read as an option.
- **Mutant cache**: stored in the user's cache directory, outside the repository, so a repository cannot pre-seed fake mutation results.
- **Analysis cache (since v0.28.0)**: also in the user's cache directory, so a checkout cannot pre-seed it.
  - Entries are bound to the file's content, its package context and the executable, but carry no MAC.
  - Code that runs as the user can rewrite them, and a key stored locally would not stop it. That includes a test suite `verify` runs in local execution mode.
  - Gates that run untrusted tests should therefore pass `--no-cache`, give each job a fresh `CODEPROOF_CACHE_DIR`, or use container execution.
  - Only regular files of at most 64 MiB are read, and pruning never follows a symlinked cache directory.
- **Mutation workspace copy**: symlinks are never dereferenced; links that resolve outside the project are dropped.
- **Residual risk**: in `trusted_local` mode the repository's `test_command` still runs with your privileges. That is the mode's documented contract; use `isolated` for untrusted code.

## 6. Hostile Repository Content (since v0.25.0)

CodeProof is run against untrusted pull requests. Repository content must not abort, hang, escape or inject:

- **Deep nesting.** A file whose parse tree is more than 8,000 levels deep (from brackets, indentation or operator chains) is not walked. Tree-sitter parses iteratively, and the depth is measured with a cursor, not by recursion. The file is reported as unanalysed, never silently clean: a per-file INCONCLUSIVE gate in `verify`, exit 3 and a `CP100` SARIF error from `scan`, an `unanalyzed` list in the API and MCP, and a failed action job by default. Every command, and every HTTP connection, runs on a 256 MB stack, so depths up to the cap cannot overflow it.
- **Configuration.** A repository's `codeproof.toml` must be a regular file, not a symlink. Parse errors name the line without quoting it, and names and titles have control characters escaped when loaded.
- **Symlinks.** Source discovery never follows links, and skips any file whose canonical path leaves the project root. Sandbox copies recreate only relative links that resolve inside the project, and re-check each one against the sandbox root. Mutants are written only to regular files under the workspace root, opened with `O_NOFOLLOW`.
- **Processes.** The whole process group of a test command is killed when it exits, not only on timeout. Output readers wait only until the deadline (plus a 2 s grace): a background child that holds the pipes open turns the run into a timeout, never a pass. *Residual:* a descendant that calls `setsid` leaves the group. Double-forked or `setsid` descendants that close their output also survive. Use Isolated mode for untrusted code.
- **Isolated mode.** The work tree is bind-mounted read-write so tests can build, but `.git` is mounted read-only over it. *Residual:* the container can still modify tracked files in the mounted tree. Run `verify` on a disposable checkout (as CI does) when the code is hostile.
- **Terminal output.** Every control character (C0, C1, DEL) and bidirectional override coming from repository content is shown as a visible `\u{..}` escape, whatever the colour policy. Only CodeProof's own SGR colour sequences reach the terminal, so a file cannot set the window title, write OSC 8 links, move the cursor or reach the clipboard.
- **HTTP API.** Each connection has an absolute 30 s deadline to deliver its request, however slowly it trickles bytes. Connections are served concurrently (at most 32; beyond that, 503), so a slow client cannot hold up `/v1/version`.
- **SQLite contracts.** Output is drained while the query runs, capped at 16 MiB. A large result is an error, not a false timeout.
