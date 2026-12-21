# CodeProof Threat Model & Execution Security (`v0.7.0`)

## 1. Execution Modes (`ExecutionPolicy`)

| Mode | Command Execution | Intended Use |
| --- | --- | --- |
| `static_only` | **Forbidden** (`ensure_can_execute()` fails closed) | Inspecting untrusted repositories via `codeproof scan` or `verify --skip-tests`. |
| `trusted_local` | Native execution via `sh -c` with sanitized env, 1 MiB/stream cap, and process-group `SIGKILL` timeout (on Windows: Git for Windows' `sh -c`, else `cmd.exe /c`, and a job object; see [WINDOWS.md](WINDOWS.md)) | Local developer repos and trusted CI runners. |
| `isolated` | Hardened Docker/Podman container (`--network none`, `--read-only`, `--cap-drop ALL`, `no-new-privileges:true`, `--pids-limit 256`, stripped host secrets/PATH); **fails closed** when image missing or daemon unreachable | Sandboxed test, coverage, and mutation execution without silent host fallback. |

## 2. Subprocess & Container Hardening

- **Environment Sanitization**: `cmd.env_clear()` clears inherited host variables and strips any variable containing `SECRET`, `TOKEN`, `KEY`, `PASS`, `CREDENTIAL`, `AUTH`, `AWS_`, `OPENAI_`, `ANTHROPIC_`, `GH_`, or `GITHUB_`. In `isolated` mode, host path variables (`PATH`, `HOME`, `CARGO_*`, `RUSTUP_HOME`, etc.) are also excluded and workspace-nested `extra_env` paths remap to `/workspace/...`.
- **Input Validation**: `ContainerIsolationConfig::validate` rejects empty values or whitespace / shell metacharacters in container image, network, memory/CPU limits, and mount paths.
- **Process-Group & Container Timeout Cleanup**: On Unix, child commands run in their own process group (`process_group(0)`); on Windows they run in a job object that is terminated after the command exits or times out. On timeout, `libc::kill(-pgid, SIGKILL)` terminates descendant processes and `isolated` mode runs `<docker|podman> rm -f <container_name>`.
- **Interruption (since v0.38)**: on SIGINT/SIGTERM the `codeproof` binary kills the running command's process group, removes its container and workspace copy (or `mutate`'s sandbox), and exits with the signal. An isolated container also ends by itself when its `docker run` client dies (a stdin watchdog), so a SIGKILLed CodeProof leaves no running container; the next isolated run sweeps any labelled leftover whose CodeProof process is gone. *Residual:* after SIGKILL, a trusted-local command keeps running until it exits, and the workspace copy or mutation sandbox stays in the temporary directory (see [ISOLATED_EXECUTION.md](ISOLATED_EXECUTION.md#interruption)).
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

- **Deep nesting.** A file whose parse tree is more than 100,000 levels deep (from brackets, indentation or operator chains) is not walked. Tree-sitter parses iteratively, and the depth is measured with a cursor, not by recursion. The file is reported as unanalysed, never silently clean: a per-file INCONCLUSIVE gate in `verify`, exit 3 and a `CP100` SARIF error from `scan`, an `unanalyzed` list in the API and MCP, and a failed action job by default. Since 0.38 no walker recurses in proportion to tree depth: the analyzers, data-flow rules, index, metrics and mutation engine use a tree cursor or a heap stack, and the few evaluators that still recurse stop at a fixed depth (200 expressions) and abstain for that test. Analysis threads use an ordinary 8 MB stack, and a 50,000-level file is analysed on it (`tests/v380_walkers_tests.rs`). The cap now bounds work, not stack. HTTP connection threads only parse the request and never walk a tree. Time grows in proportion to the file as well: walkers read parent and sibling links built once per file rather than tree-sitter's `parent()` and sibling lookups (which walk down from the root), memoize what nodes inherit from their ancestors, and work out per file or per scope what used to be worked out per test (`tests/v380_complexity_tests.rs` checks deep and wide shapes in every language for linear growth). *Residual:* Ruby examples at every level of a deeply nested `describe` still re-read the `let`s of every enclosing group, which is quadratic in that nesting.
- **Grammar scanner limits.** Two grammars' external scanners abort the whole process (a failed C `assert` in tree-sitter) when their saved state outgrows a 1 KB buffer: tree-sitter-python past about 384 indentation levels, and tree-sitter-ruby with heredoc delimiters (plus nested string literals) totalling about 1 KB. Before parsing, a Python file whose indentation could open more than 256 levels (CPython allows 100), or a Ruby file whose heredoc delimiters on one line and string-interpolation nesting could reach 900 bytes of scanner state, is reported unanalysed with the reason, like an over-deep file; the rest of the run goes on.
- **Configuration.** A repository's `codeproof.toml` must be a regular file, not a symlink. Parse errors name the line without quoting it, and names and titles have control characters escaped when loaded.
- **Symlinks.** Source discovery never follows links, and skips any file whose canonical path leaves the project root. Sandbox copies recreate only relative links that resolve inside the project, and re-check each one against the sandbox root. Mutants are written only to regular files under the workspace root, opened with `O_NOFOLLOW`.
- **Processes.** The whole process group of a test command is killed when it exits, not only on timeout. Output readers wait only until the deadline (plus a 2 s grace): a background child that holds the pipes open turns the run into a timeout, never a pass. *Residual:* a descendant that calls `setsid` leaves the group. Double-forked or `setsid` descendants that close their output also survive. Use Isolated mode for untrusted code.
- **Isolated mode.** Since 0.38 the container works on a private copy of the work tree, made for each run in a fresh temporary directory (mode `0700`, so other host users cannot read it) and deleted afterwards: it can build and write there, but nothing it writes, deletes or plants reaches the original tree. The original `.git` is mounted read-only over the copy (no hooks, config or refs can be written); a symlinked `.git` is not mounted. A link cannot pull host files into CodeProof, in either direction:
  - *Copying in.* The copy never follows a symlink. On Unix it walks directory descriptors with `O_NOFOLLOW`, so a directory swapped for a link during the copy is not followed either.
  - *Reading back.* Coverage and results files are read from the copy (or a mounted output directory) without following a link at any component, only if they are regular files, and up to a size cap (512 MiB coverage, 64 MiB results): a planted `lcov.info -> /etc/shadow` or `-> /dev/zero` is refused as an error.
  - *Residual:* copying costs time and disk in proportion to the tree, build directories included; a test process can still read whatever the container can see (the copy and the read-only `.git`); on Windows the copy is made by path, so a directory swapped for a link mid-copy can still be read through.
- **Terminal output.** Every control character (C0, C1, DEL) and bidirectional override coming from repository content is shown as a visible `\u{..}` escape, whatever the colour policy. Only CodeProof's own SGR colour sequences reach the terminal, so a file cannot set the window title, write OSC 8 links, move the cursor or reach the clipboard.
- **HTTP API.** Each connection has an absolute 30 s deadline to deliver its request, however slowly it trickles bytes. Connections are read concurrently, so a slow client cannot hold up `/v1/version`. Since 0.32 the number of connections is capped (256 by default, 64 per client address) and analysis runs on a fixed worker pool behind a bounded queue; see section 7.
- **SQLite contracts.** Output is drained while the query runs, capped at 16 MiB. A large result is an error, not a false timeout.

## 7. Shared Service and Audit Trail (since v0.32.0)

The HTTP server can run as an organisation-wide service. See [OPERATIONS.md](OPERATIONS.md).

- **Exhaustion.**
  - Connections are capped in total and per client address.
  - Analysis runs on a fixed number of workers behind a bounded queue. A full queue is answered 503 at once.
  - Per tenant, a token bucket bounds the request rate and an in-flight cap bounds queued work.
  - *Residual:* the per-address cap sees the balancer's address behind a load balancer, so set limits there too.
  - *Residual:* the queue is shared first-come-first-served, so one tenant can delay others by up to its in-flight cap.
- **Authentication.**
  - Tokens come from the environment, never the tenants file, and must be at least 16 characters.
  - A presented token is compared in constant time against every tenant's token.
  - Probes (`/healthz`, `/readyz`) need no token and return no repository data.
  - `/metrics` needs a token and labels requests with the tenant only after the token has been checked.
  - *Not built in:* TLS, mTLS and OIDC. Run the server behind a proxy that terminates them. A non-loopback listener still requires a token, `--root` and `--allow-remote`.
- **Policy layers.**
  - A base layer is used only with a valid `policy-layer` attestation from the configured key.
  - A layer that loosens a rule it inherits (by id) is refused.
  - Inherited `[policy]` settings combine strictest-wins, so leaving a field out cannot reset it.
  - *Residual:* whoever holds the layer key can sign a looser base layer. The decision records each layer's digest and key id, so this shows up in review.
- **Transparency log.**
  - Every entry hashes the previous one, so edits, deletions, insertions and reordering are detected.
  - Truncation of the tail, and wholesale replacement, are detected only against a signed checkpoint kept outside the writer's reach.
  - Appends verify the chain first and are serialised with a lock file on one host.
  - *Residual:* the log is not a public transparency log (no gossip). Since 0.33, witnesses countersign checkpoints after checking their own copies; a writer that controls every stored checkpoint and every witness can still rewrite history.
  - *Residual:* integrity holds only up to the last checkpoint stored out of the writer's reach. Entries after it can be rewritten, with the chain recomputed, without detection.
- **Revocation.**
  - The gate refuses a run in which any configured key (evidence, approver, layer, signing) is revoked.
  - `check-decision` and `audit verify-log` reject signatures by revoked keys.
  - *Residual:* a revocation *list* (`--revoked`) is all-or-nothing, because signatures carry no trusted time. Revocation entries in the log (0.33) are anchored by position instead: entries before them keep their standing.

## 8. Keys and Trust Anchors (since v0.33.0)

- **Signers.** `command:` and `pkcs11:` references come only from the command line. Their output is bounded (60 s, 64 KiB) and each signature is verified against the signer's reported public key before use. *Residual:* the operator trusts the program or HSM it names; a `command:` program runs with CodeProof's privileges.
- **Roles and windows.** A keyring limits each key to its roles (a team key cannot act as `layer:org`) and to a validity window. *Residual:* the window is checked against the time a record states, which its signer chose; it bounds honest use, not a compromised key.
- **Rollback.** A layer's serial must not fall below the highest the log has recorded for that layer name and key (from decisions the gate's own key signed), or a pinned floor. Named keys and floors must match a layer, and layer names are unique. *Residual:* without `--log` or `--min-layer-version`, an older validly signed layer is accepted; the first layer the log sees sets the floor; a gate that does not sign trusts every logged decision for floors; without `--log-checkpoint`, a deleted or truncated log forgets revocations and floors.
- **Witnesses.** A witness signs only a checkpoint its own copy of the log holds, extending the one it signed before. Witnesses are counted by distinct key material, never including the log key. *Residual:* witnesses that share one copy of the log add no independence; `cosign` does not check the log key's signature on the checkpoint (`verify-log` does).
- **Lock takeover.** Only a lock from this host and PID namespace whose process has exited is removed. *Residual:* a pid reused by an unrelated process keeps the lock until removed by hand (fails closed); two writers taking over the same stale lock at the same instant can both proceed (not reproduced in 300 trials); hosts must not share the log over a network filesystem.
- **Annotations and the language server.**
  - GitHub workflow commands are escaped (`%`, CR, LF; `:` and `,` in properties), so repository text cannot inject `::add-mask::` or other commands.
  - The language server caps a message at 16 MiB and answers unknown requests with an error.
  - The language server scans the workspace root the editor names, with the same containment as `scan`.
