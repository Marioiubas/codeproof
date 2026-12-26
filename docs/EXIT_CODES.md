# Exit codes

Every command follows one convention, and this table is a contract (frozen in
0.35; see [DEPRECATION.md](../DEPRECATION.md) for how it may change):

- `0`: success, or a verdict of pass/accept.
- `1`: the thing checked failed: a FAIL verdict, a blocking decision, a
  regression, a broken signature or log.
- `2`: the command could not do its job: a usage error (reported by the
  argument parser), an unreadable or invalid input, a refused artifact, an
  internal error (including a panic). Every command can exit `2`, so the table does not repeat it.
- `3`: the evidence was not enough to decide (INCONCLUSIVE, escalate). Treat it
  as a failure in CI unless you deliberately accept partial evidence.

A reader that stops reading (`codeproof verify | head`) changes no exit code
(1.0.0-rc.9). Output that cannot be written for another reason, such as a full
disk, is an error: `2`. Two exceptions: `api`, `lsp` and `mcp` answer a client,
and exit `2` when it has gone before its answer is written; `--help` and
`--version` always exit `0`. For `gate --log` and `audit append` see
[OPERATIONS.md](OPERATIONS.md#what-the-exit-code-says): a decision that was
logged before the error is named in the message.

No command uses any other code. The test suite reads the table below
(`tests/v350_contracts_tests.rs`). It checks that every command has a row and
exits `2` on a bad argument. It then runs a scenario for most of the listed
codes and checks that the code returned is one the row lists. The remaining
codes (long-running commands, or commands that need external evidence such
as `remote` and `monitor`) are tested in the release test that introduced
them.

| Command | Exit codes besides `2` |
|---|---|
| `verify` | `0` PASS · `1` FAIL · `3` INCONCLUSIVE |
| `scan` | `0` nothing at or above `--fail-on` · `1` a finding at or above `--fail-on` · `3` a file could not be analysed and nothing blocks |
| `mutate` | `0` the mutation run finished (survivors are reported, not failed) |
| `init` | `0` `codeproof.toml` written |
| `keygen` | `0` key pair written |
| `check-proof` | `0` digest, freshness, signature and required verdict all hold · `1` any of them fails |
| `render` | `0` PASS · `1` FAIL · `3` INCONCLUSIVE (the saved report's verdict) |
| `compare` | `0` no regression · `1` a regression |
| `discover` | `0` candidates listed |
| `watch` | `0` PASS · `1` FAIL · `3` INCONCLUSIVE (the last cycle's verdict) |
| `explain` | `0` rule explained |
| `rules` | `0` listed, or `--sync-docs --check` found the docs current · `1` `--check` found a generated file edited or stale |
| `schema` | `0` printed, or `--write --check` found the schemas current · `1` `--check` found a schema file stale or missing |
| `doctor` | `0` every check ready · `1` a check not ready |
| `bench` | `0` a measurement · `1` the run is not a measurement (or `--perf` analyses differed), the accuracy suite is below a minimum case count, or `--check` found the output file out of date · `3` the held-out suite (read from a directory) is INCONCLUSIVE: no cases, one-sided, or the labellers' Cohen's kappa undefined or below 0.6 |
| `index` | `0` index shown |
| `impact` | `0` selection shown |
| `evidence` | `0` acceptance report written |
| `gate` | `0` accept · `1` block · `3` escalate |
| `approve` | `0` approval written |
| `check-decision` | `0` intact, decision accept · `1` intact, decision block · `3` intact, decision escalate (a record that does not verify exits `2`) |
| `seal` | `0` report sealed |
| `api` | `0` input ended |
| `eval` | `0` pass · `1` fail · `3` inconclusive or info (the acceptance report's verdict; `sample-size`, `perturb` and `promote` exit `0`) |
| `remote` | `0` pass · `1` fail · `3` inconclusive (the remote check's verdict) |
| `monitor` | `0` no regression · `1` a confirmed regression (an incident) · `3` inconclusive |
| `golden` | `0` locked, or every file matches · `1` a file changed or is missing |
| `infra` | `0` pass · `1` fail · `3` inconclusive or info |
| `import` | `0` pass, an AegisQ inventory whose checks all only count (`info`), or converted traces (`otel`) · `1` fail · `3` inconclusive (the imported report's verdict) |
| `remediation` | `0` the fix is accepted · `1` it is not · `3` inconclusive |
| `pack` | `0` built, signed, indexed, searched, installed, or verified with every check passing · `1` `verify` found a failing check · `3` `verify` found an inconclusive check |
| `attest` | `0` signed, or the attestation verifies · `1` it does not verify |
| `export` | `0` envelope written |
| `audit` | `0` appended, checkpointed, exported, or the log verifies · `1` `verify-log` found the log altered, unsigned or inconsistent with its checkpoint |
| `policy` | `0` layers merged (`resolve`) |
| `fleet` | `0` report written |
| `lsp` | `0` the client sent `shutdown` before `exit` · `1` it exited without `shutdown` (the LSP convention) |
| `mcp` | `0` input ended |
