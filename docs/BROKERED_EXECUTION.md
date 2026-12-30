# Brokered Execution (`--exec-mode brokered`)

`ExecutionMode::Brokered` runs repository commands (tests, mutation runs,
behavioral CLI contracts) through the Sandbox broker's execution contract,
`broker.exec/v1`, instead of on the host or in a container. It is optional
and off by default; the other modes are unchanged. HTTP and SQLite contracts
run on the host, which the broker would not see, so this mode skips them, as
`isolated` does (since 1.0.0-rc.6).

```bash
codeproof verify . --exec-mode brokered
CODEPROOF_BROKER=/opt/broker/bin/broker CODEPROOF_BROKER_NETWORK=crates-io \
  codeproof verify . --exec-mode brokered
```

| Variable | Meaning |
|---|---|
| `CODEPROOF_BROKER` | The `broker` binary (default: `broker` on `PATH`). |
| `CODEPROOF_BROKER_NETWORK` | Comma-separated ids of `[[egress]]` entries in the host's `broker.toml` that commands may use. Default: none, so no network. |

## What happens per command

1. `broker capabilities --json` must report `broker.exec/v1`, the `broker`
   isolation tier, every required sandbox layer up, and a policy digest.
2. The project tree is copied to a fresh private directory, leaving out
   `.git` (hooks and git config never enter the writable root) and
   directories named `target` that git does not track. Tracked files below a
   `target` directory are copied (since 1.0.0-rc.4; before, a test there was
   silently missing from the run).
3. A request is written: `argv = ["sh", "-c", <command>]`, the copy as the
   workspace, the named egress ids and nothing else (no credentials, no MCP
   servers), `wall_secs` = the CodeProof timeout, the host's policy digest.
   The `sh` is the broker sandbox's own, so the request is the same
   whatever OS CodeProof runs on; trusted-local execution on Windows picks
   its shell differently (see [WINDOWS.md](WINDOWS.md)).
4. `broker exec --request --result` runs from the copy. Its stdout and
   stderr are the command's.
5. The result decides the outcome: `succeeded` passes, `timed_out`/`expired`
   time out, and `failed` fails with the exit code only when
   `failure.reason` says the command itself failed (`nonzero_exit`,
   `signalled`, `output_invalid`; Sandbox ADR-060). Everything else is an
   error, never a test result, and never a fallback to trusted-local
   execution:
   - `refused`, including `executable_missing`. The request's executable
     is `sh`, so this only catches a host without `sh`: a tool missing
     inside `<command>` still exits 127 and counts as the command failing;
   - `error` and `cancelled`;
   - `failed` for any other reason, such as `memory_limit`;
   - an unreadable result.
6. The broker's `evidence_digest`, when it gives one, is checked (a
   malformed one is an error). It binds the outcome to the executable,
   inputs, effective policy, end state and outputs, and the broker's
   hash-chained audit records the same digest. It is not yet written to
   the report: that needs a new `TestRunSummary` field, a breaking
   library-API change left for the next breaking release.

Every command is a broker session in the broker's hash-chained audit log
(`broker audit verify`, `broker evidence`).

## Limits

- The broker's sandbox shares the host kernel. It is not a boundary for
  hostile multi-tenant code, and it does not isolate GPUs.
- A command can misuse whatever the broker grants it (for example a named
  egress id); the broker records that use, it does not prevent it.
- Changes a command makes stay in the copy. Per-test Node.js coverage
  (`NODE_V8_COVERAGE`, which needs a host directory) is refused in this
  mode; use `[project].coverage_command` output in another mode or
  `--coverage <file>` ingestion.
- The command runs in a copy of the project. In its output and its results
  files, paths of that copy are read, and shown in the report, as those of the
  project (1.0.0-rc.13; the same for the directory where a container has the
  project). A path anywhere else stays as it is, and so does one with a longer
  name (`/workspace2`, `/workspace@2`, `/data:/workspace`). A space ends a path
  there: of `/workspace old` the first part is replaced, which does not make it a
  path of the project. In a results file only what says where a test is (its
  file, class and suites) is read so.
- A command sees no `.git`, so a test that asks git about its repository
  fails or skips.
- Give `CODEPROOF_BROKER` an absolute path: the broker is started from the
  copy.
- Copying the tree costs time on large repositories, and a Rust project
  rebuilds without `target` (it also needs a registry egress grant or a
  vendored tree).

## Verification

`src/broker_exec/tests.rs` covers capability checks, request building,
result handling and staging without a broker. `tests/brokered_exec_tests.rs`
runs against a real broker when `CODEPROOF_BROKER` (and its `BROKER_HOME`)
are set: a command sees the copy without `.git` and reports its exit code,
writes to the original tree and to `$HOME` do not land, and host-path
coverage is refused.
