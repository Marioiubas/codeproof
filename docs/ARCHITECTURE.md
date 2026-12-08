# Architecture

CodeProof answers one question per requirement: *is there evidence that this
requirement's code works, from tests that would notice if it did not?* The
pipeline gathers evidence in layers, from cheapest and safest (static
analysis, never runs repository code) to most expensive (mutation testing in
isolated workspaces). The verdict comes only from that evidence. The
heuristic `trust_score` is advisory.

## Pipeline (`verifier::verify_project`)

```
codeproof.toml ──► config ──┐
                            ▼
source tree ──► analyzer ──► dataflow ──► findings + test cases
                                              │
                git_diff (--diff) ────────────┤  scope + CP014
                                              ▼
            runner (test_command) ──► observed (per-test results)
            runtime (LCOV/Istanbul/V8 coverage)
            contracts (cli / http / sqlite)
            mutation (--mutate, isolated copies)
                                              │
                                              ▼
            verifier: per-requirement status + evidence level,
                      thresholds, verdict (PASS / FAIL / INCONCLUSIVE)
                                              │
                                              ▼
            artifact (SHA-256 proof, optional Ed25519 signature)
            report / sarif / html (renderers)
```

1. **Configuration** (`config`): loads `codeproof.toml`, or detects a test
   command when there is none.
2. **Static analysis** (`analyzer`, one module per language over
   tree-sitter): discovers test cases and their `@req(ID)` tags, counts real
   assertions, and emits AST rules CP001–CP008 and CP015. `analyzer` also
   contains per-file panics so one bad file cannot abort a run.
3. **Data-flow** (`dataflow`, one module per language): tracks where each
   asserted value comes from inside a test (production call, local constant,
   mock) for CP009, CP012 and CP013.
4. **Diff scope** (`git_diff`, through the hardened `git` helper): limits
   analysis to changed files and invalidates stale requirement evidence
   (CP014).
5. **Execution** (`exec` policy, then `runner`): runs the test command on the
   host or in a locked-down container. `observed` parses per-test results
   from libtest, pytest, `go test -v` and TAP output.
6. **Runtime evidence** (`runtime`): parses coverage for CP010/CP011 and
   per-requirement line/branch coverage.
7. **Contracts** (`contracts`): behavioural checks attached to requirements.
8. **Mutation** (`mutation`): AST-guided mutants in temporary copies, with a
   user-level result cache (`cache`).
9. **Decision** (`verifier`, matching through `matcher`): each requirement
   gets a status (`Verified`, `Weak`, `Failed`, `Inconclusive`, `NotTested`)
   and an evidence level (`traced`, `tested`, `confirmed`). Project thresholds
   then decide the verdict. Missing evidence is INCONCLUSIVE, never PASS.
10. **Output**: `artifact` hashes and optionally signs the report.
    `report`, `sarif` and `html` render it, and `render` re-renders a saved
    report.

## Trust boundaries

The repository being verified is untrusted input; see `docs/THREAT_MODEL.md`.

- `scan` and the static layers never execute repository code.
- All git invocations go through `git::hardened_git`, which disables hooks,
  filters, fsmonitor and external diff drivers.
- Running tests, contracts and mutants is opt-in and governed by
  `exec::ExecutionPolicy`. The MCP server is read-only unless started with
  `--allow-exec`.

## Interfaces

| Surface | Entry point |
| --- | --- |
| CLI | `src/main.rs` (clap) |
| GitHub Action | `action.yml` (composite; runs the CLI) |
| MCP server | `mcp::serve_stdio_with_config` |
| Library | `verifier::verify_project` (see the crate docs for the supported API) |

## Quality gates on this repository

- Unit and integration tests, including the `tests/v0*_*.rs` regression
  suites tagged with `@req(CP-NN)`.
- `codeproof verify .`: CodeProof verifies itself against `codeproof.toml`.
- `bench`: rule conformance on author-written fixtures.
- `scripts/corpus.sh`: crash-freedom and finding-count drift on six pinned
  real repositories.
- `cargo deny`, `actionlint`, `shellcheck`, gitleaks over the full history,
  and the live container-isolation probe.
