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
   assertions, and emits AST rules CP001–CP008 and CP015–CP017. Which
   syntax declares a test (tables, focus, skips, property runners) is decided
   once in `analyzer::decl`, for the analyzers and data-flow alike. What an
   assertion checks (equal, not equal, truthy, falsy) is read once in
   `dataflow::assertion`, whose single rule decides CP004 for every API and
   language, with constant folding. `analyzer` also
   contains per-file panics so one bad file cannot abort a run.
3. **Data-flow** (`dataflow`, one module per language): tracks where each
   asserted value comes from inside a test (production call, local constant,
   mock) for CP009, CP012 and CP013. Assertion helpers are resolved within
   the file and across its package (`dataflow::helpers::package_scope`:
   a Go package's test files, a Rust `tests/` tree, a crate's `src` tree,
   a Java package's test classes, a Python directory's test modules and
   `conftest.py`, a JavaScript/TypeScript test tree), and through other
   helpers (`FileHelpers::resolve`), indexed once per run by
   `analyzer::package_helpers`. The same pass records, for Java, Go and Rust,
   which functions are declared with no return value (or, in Java and
   Rust, return only their receiver) everywhere in the repository, so
   calling one is not a discarded return (CP012). It also records which Python methods a subclass
   overrides anywhere in the repository, so a base-class default with a
   placeholder body is not reported (CP001).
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
  `--allow-exec`. So is the JSON API (`codeproof api`).
- The deployment gate never reads its policy from the change under
  evaluation without a check: the pipeline pins the policy digest, and a
  change that touches protected paths or the policy needs an approval signed
  by a key the pipeline supplies, bound to that policy digest and that exact
  set of changed paths.

## Acceptance layer (`src/accept/`)

```
verification report ──evidence──▶ acceptance report (subject + checks)
                                         │
             release policy (pinned) ──gate──▶ decision record (signed)
                                         │                 │
                                 export intelos ──▶ evidence envelope v1
```

- `evidence`: the unified report. Every check states its evidence kind;
  kinds are not ranked against each other.
- `policy`: rule evaluation. Statistical rules decide on the interval;
  a check's own fail or inconclusive verdict is never overridden by its
  measurements.
- `gate`: protection, decision, digest and signature.
- `intelos`: Intelligence OS envelope export (bare SHA-256 digests,
  `binds`, never-fake-a-pass status mapping).
- `eval`: adapters that turn recorded artifacts into evidence: `model`
  (scores, Wilson intervals, paired regression), `agent` (trace
  contracts), `otel` (OpenTelemetry spans as agent traces), `serving`
  (OpenAI-compatible model-server adapter), `dataset`
  (provenance, integrity, n-gram and embedding contamination), `judge`
  (LLM-judge calibration against human labels, review queue),
  `adversarial` (deterministic perturbations of failures and near misses,
  promoted to a golden set only with a signed review).
- `import`: other tools' output as evidence (`aegisq`; `formal` for Kani,
  Prusti, Dafny, TLC and SMT results, the only source of `formal` evidence).
- `attest`: purpose-bound Ed25519 attestations over a file's bytes.
- `pack`: the evaluation marketplace: reproducible bundles, publisher
  attestations, catalogues, checked installs and pack verification.
- `manifests`: static checks of Kubernetes objects and Terraform plans.
- `remediation`: re-evaluation of a fix from two signed gate decisions
  (same policy, newer, accepting, independent of the proposer's keys).
- `monitor`: drift between a baseline and a current report (Newcombe
  intervals for proportions); confirmed regressions become incidents.
- `golden`: digest locks for reference datasets.
- `infra`: infrastructure health probes.
- `remote`: test execution on ComputeMesh workers via the `cmesh` CLI. The
  verdict comes from a wrapper result bound to CodeProof's own digest of
  the bundle; transport is pinned, but workers are not attested.
- `stats`: interval and test primitives used by the evaluation adapters.

## Interfaces

| Surface | Entry point |
| --- | --- |
| CLI | `src/main.rs` (clap) |
| GitHub Action | `action.yml` (composite; runs the CLI) |
| MCP server | `mcp::serve_stdio_with_config` |
| JSON API | `api::serve` (JSON Lines, API version 1) and `api_http::serve` (HTTP, same requests) |
| Intelligence OS | `codeproof export intelos` (evidence envelope v1) |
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
