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
   once in `analyzer::decl`, for the analyzers and data-flow alike. The
   names that assert, skip or focus a test come from framework packs
   (`packs/*.toml` and `[[framework_pack]]` in `codeproof.toml`, read by
   `packs`); the structure around them (a conditional skip, TestNG's
   `enabled = false`, xUnit's `Skip = "…"`) stays in code. What an
   assertion checks (equal, not equal, truthy, falsy) is read once in
   `dataflow::assertion`, whose single rule decides CP004 for every API and
   language, with constant folding. Which test a tag is about is decided in
   `analyzer::tags`, by one rule for every language: a tag in a comment binds
   to the test its comment block touches. A blank line ends the block, and so
   does a test, or a row of its table, that is commented out. A remark that is
   nothing but a disclaimer (`Disabled: @req(X)`), or says that a test does
   not cover the requirement, binds to nothing; what a sentence says about the
   code does not matter. A list of requirements may go on over several lines
   of its comment; one that is never closed binds to nothing. A test takes at
   least the 200 nearest requirements that the comments about it name, and
   keeps the 100 innermost names around it, of 4000 bytes together, so that
   neither grows by the square. `scan` names a tag whose requirement no test
   of its file has, and lists it in `unbound_tags` of `--format json`;
   `verify` does so for a requirement without any test. Where other tests have
   the requirement, `verify` judges each tag on its own: one over a test that
   is commented out, or over a call with a title and a function that is not
   read as a test (`itIf(ci)("pays", () => …)`), keeps the evidence level at
   `traced`. A copy of a test that has the requirement, in a suite of the same
   title, and an example in a doc comment are no test that is commented out.
   For the call, a result can show
   that it passed: it has the title, and its suites where it names them, no
   result of that title is a skip or a failure, and nothing else can have the
   title: another call of the project (in the same suites, where the result
   names them), a test in another language, or a test in a loop of JavaScript
   whose titles can turn out so. A result that names another test file or a
   file in another language is none of the call. A suite, a step, a route
   (`app.get("/pays", …)`) and a method of `console`, `process`, `window` or
   `document` have no title of a test. Every other call has one, also that of
   an object which the file makes itself (`log.group("pays", …)`): what is
   behind it is not looked into.
   *Gaps.* A second call is not seen when its title is a variable that a
   wrapper is given (`now(T, () => …)`), when its loop stands in a function
   with a name, which looks like the wrapper itself (`const itDb = (n, f) =>
   it(n, f)`), or when the loop is in another language. If the call declared
   nothing and such a test passed under its title, it counts as passed.
   The same call with tests in its body is a suite of a wrapper
   (`describeIf(ci)("pay", () => { it(…) })`). A tag over one is a limitation,
   and keeps the level at `traced` where the results name tests and none of
   those in its body passed. Whether one did is asked of the same matching as
   for `describe`, with the wrapper read as one (`observed_match::reading`); a
   suite of RSpec is found by the titles around the test
   (`observed_match::ruby_tests_that_passed`). A suite whose tests a function
   declares has none that is seen, so its tag keeps the level at `traced`.
   Other tags that bind to no test (a title that is not written out, a call
   without a function, a hook, a helper) are only a limitation of the
   requirement. One at the head of a file or directly over a suite, whose
   tests have the requirement, is nothing.
   Which subtest a tag in a test's body is about is decided in
   `analyzer::subtests`, and what the results say of it in
   `observed_match::subtests`. `analyzer::subtest_checks` looks for a check in
   the body of a subtest and in the functions of the project that it calls, up
   to 200 of them.
   A body that is handed over (`t.Run("a", testA)`, a field
   of a table's row, a wrapper's argument) is read by `analyzer::subtest_bodies`
   and followed to its definition by `analyzer::subtest_judge`; one that is not
   found for certain is not held against the tag, and the report says so. The
   answer is one of three (`subtests::Checks`): a check was found, nothing can
   fail the subtest for certain, or it is not known, which carries what was not
   followed, so that no credit is given on it without the note. What is a
   check is read once for whole tests, bodies and helpers alike
   (`analyzer::reading`); a check in an object that the tests hand to the
   tested code (`analyzer::subtest_fakes`) leaves it unknown. So does every
   object of theirs of which it is not certain that it holds none:
   `analyzer::subtest_held` joins the names of a file that can stand for the
   same object and marks each use that it does not understand, and
   `analyzer::subtest_certain` follows that through helpers, classes and
   imports. What the tests change in the tested code is read by
   `analyzer::subtest_changes`. A
   requirement is refused on proof only: the runner names the subtest, or one
   around it, as skipped or names its siblings and not it,
   or all that its body calls is known and none of it can fail the test. What is not identified, a
   function from a library, a function past the 200th or a name that the source
   does not give, is not held against it. `observed_match::titles` and
   `observed_match::rows` read which titles a file can give its tests.
   `observed_match::node_spec` reads what node's `spec` reporter prints, for
   its skips only: its passes leave a requirement at `traced`, and
   `observed_match::reporters` does the same for the other runners whose
   output is no evidence that a test ran. What skips that are only counted
   mean is one rule for all of them, in `observed_match::skips`. `go_json` reads `go test -json` by
   its fields. `analyzer::table_rows` reads the row that a tag above a line of
   a table is about. Beside a
   runner that names its tests, it is not read, and node's tests are not
   credited. Nor is a test that a JUnit file of node has only as the suite of
   its subtests, or one whose innermost subtests were all skipped and that
   asserts nothing in its own body: node's TAP output, or a results file for
   each runner, is the way to credit the first two.
   A `codeproof:ignore` that suppressed nothing and was probably meant for a
   finding that is reported (in the head or body of its test, or just above) is
   named in the same way, and listed in `idle_suppressions`.
   Whether a set-up hook skips every test it applies to, in the file or one
   it inherits from, is decided in `analyzer::parked`. Only a name with one
   definition that is always reached proves anything there: whatever may stand
   for something else is left undecided, and not reported.
   Whether a failed assertion reaches the test is decided in
   `analyzer::inert`, with `analyzer::chains` (JavaScript promises) and
   `analyzer::chains_jvm` (futures, reactive and coroutine pipelines) for the
   chains nothing waits for, and `analyzer::flushed` for what an Angular zone
   or an AngularJS digest waits for. What becomes of one that is caught and
   kept is followed in `analyzer::inert::kept`, and what a call of an `async`
   function gives that nobody awaits is told in `analyzer::js_promises` and
   `analyzer::idle`. `analyzer::guards` tells which `throw` of
   an assertion's error in a helper is a check, and `dataflow::library_types`
   which variables hold a value of the platform's own. Whether the runner runs a test at all is decided
   in `analyzer::collected` (JUnit 5, pytest), with `analyzer::setup` for what
   the `test_command` and the configuration files say about it. The names a file imports for
   assertions are resolved in `dataflow::py_names` and `dataflow::js_names`.
   `analyzer` also contains per-file panics so one bad file cannot abort a run.
3. **Data-flow** (`dataflow`, one module per language): tracks where each
   asserted value comes from inside a test (production call, local constant,
   mock) for CP009, CP012 and CP013. A call of a helper is judged by the
   definition it names: `dataflow::defs` reads what each file defines and
   calls, by scope, and `dataflow::nearest` finds the nearest definition for
   each call; a path of Rust goes through the modules that
   `index::rust_mod::RustFiles` lists, once per run. What it cannot find is
   judged by name, within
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
   (CP014). Findings in other files are shown when the change causes them:
   the base is judged as it was, sources and configuration files alike
   (`earlier` lays its files over the working tree, keeps 16 MB of them and
   asks git again for the rest), and what it has too, by
   kind and symbol, was there before. Where the base cannot be judged, they
   are shown.
5. **Execution** (`exec` policy, then `runner`): runs the test command on the
   host or in a locked-down container. `observed` parses per-test results
   from libtest, pytest, `go test -v` and TAP output; `plain` takes the colours
   out first.
6. **Runtime evidence** (`runtime`): parses coverage for CP010/CP011 and
   per-requirement line/branch coverage.
7. **Contracts** (`contracts`): behavioural checks attached to requirements.
8. **Mutation** (`mutation`): AST-guided mutants in temporary copies, with a
   user-level result cache (`cache`).
9. **Decision** (`verifier`, matching through `matcher`): each requirement
   gets a status (`Verified`, `Weak`, `Failed`, `Inconclusive`, `NotTested`)
   and an evidence level (`traced`, `tested`, `confirmed`). Project thresholds
   then decide the verdict. Missing evidence is INCONCLUSIVE, never PASS.
   A test or a contract names its requirement in upper or lower case alike, so
   two requirements whose ids differ in nothing else are a configuration error.
10. **Output**: `artifact` hashes and optionally signs the report.
    `report`, `sarif` and `html` render it, and `render` re-renders a saved
    report.

## Scale (`analyzer::analyze_repo_with`, `analysis_cache`, `workspace`)

- **Workers.** Files are analysed on a bounded pool of scoped threads
  (`analyzer::par_map`, one per core by default, `--jobs N`), each with the
  large analysis stack. Results are collected by file index, and the first
  error in file order is the one reported, so output never depends on
  scheduling.
- **Package index.** `analyzer::PackageIndex` parses every file once on the
  workers for the helpers it shares, then merges in path order: one union
  per package scope, and repository-wide return types (typed languages) and
  overridden Python methods, narrowed per file to the identifiers it
  contains. What the functions of a scope come to is settled once
  (`dataflow::shared`), and each file is given the part that its own names
  lead to. In most languages thousands of files in one directory cost time in
  proportion to their number; in Go and Ruby, where every file of a package or
  suite sees all the others' names, the time grows with its square.
- **Cache.** `analysis_cache` stores each file's analysis under a SHA-256
  key over its path, language and content, the digest of what it sees from
  the package index (and, for TS/JS, the repository's helper exports), the
  CodeProof version, `RULESET_VERSION` and a fingerprint of the running
  executable (path, size, mtime, inode, first and last MiB). The package-index contribution of each file is cached by
  content alone. Entries are written atomically, checked against their key
  and path on read, and kept per build; only the three most recently used
  builds' directories are kept.
- **Workspaces.** A root `[workspace]` lists member directories (plain
  relative paths, validated) and `depends_on` edges. `verify` runs each
  member as its own project; `--affected <REF>` takes the changed paths
  (`git diff --name-only --no-renames` plus untracked files) and closes the
  set of affected members over dependents. A symbolic link that git tracks
  in one member and that leads into another, also through further links, is
  such an edge by itself (1.0.0-rc.7). One in no member that leads to a
  change reaches all, as any member can read it there; a link out of the
  workspace is not followed. Source files outside every
  member (with `--affected`, changed ones and the root config) make a
  passing workspace INCONCLUSIVE. Any other changed file outside the
  members, such as shared data, a lock file or a runner's settings, also
  one elsewhere in the repository, may be read by each of them: then all
  are verified (1.0.0-rc.6). Documentation is left out of that: a `*.md`,
  `*.rst` or `*.adoc` file at the top, below `docs/` or `.github/`, and
  `README`, `LICENSE`, `CHANGELOG` and the like anywhere. Another `*.md`
  file may be data, such as a prompt, and reaches all. Anything beside
  `[workspace]` but `[project] name` and `exclude` would apply to nothing
  and is an error. The API and the MCP server verify one
  project at a time and refuse the root of a workspace.
  The report of the workspace has, for each member, the reasons why it did
  not pass, how many of its requirements are verified, and its limitations
  (1.0.0-rc.11). A directory in a member that has a `codeproof.toml` of its
  own and is not listed is scanned as a part of that member; its settings
  are not read, and the report does not name it.

## Symbol index (`index`)

- **Extraction.** On the same workers and parse as the analysis, each
  Python, JS/TS, Java and Go file yields its definitions (with direct
  asserts and callees), imports (name, module, star or dynamic, with line)
  and package. This is cached with the file's package-index contribution.
- **Resolution.** `SymbolIndex::build` gives every file a module id and
  resolves each import to module ids, to External, or to an abstention
  with a reason (dynamic, relative outside the repo, ambiguous, unresolved
  local, path alias). Resolution runs on the workers and is merged in file
  order, so the index is the same at any `--jobs`.
- **Summaries.** Only test-support definitions can assert directly.
  Asserting is the least fixpoint over resolved callees; "does not assert"
  needs every callee resolved and quiet, so recursion and unresolved calls
  stay Unknown and never grant or remove credit.
  Callees are resolved as written (`h.check` only through a binding `h`),
  and a name bound more than once in its file (imports, definitions,
  parameters, locals, methods, overloads) is Unknown. Fixpoints run as
  worklists over reverse call edges, so each definition settles once.
- **Bindings.** Each file gets the import names that bind an asserting
  definition (`imported_asserting`) and, for Python and JS, those that bind
  a definition known not to assert (`shadowed`). `FileHelpers::is_asserting_call`
  checks these before the leaf-name fallback.
- **Impact.** `index::impact_report` maps changed files to test files
  through the reverse import closure, package scope and abstentions; a
  change it cannot trace (Rust, build or config files) selects every test.

## Trust boundaries

The repository being verified is untrusted input; see `docs/THREAT_MODEL.md`.

- `scan` and the static layers never execute repository code.
- All git invocations go through `git::hardened_git`, which disables hooks,
  filters, fsmonitor and external diff drivers.
- Running tests, contracts and mutants is opt-in and governed by
  `exec::ExecutionPolicy`. The MCP server is read-only unless started with
  `--allow-exec`. So is the JSON API (`codeproof api`).
- The analysis cache lives in the user's cache directory, never in the
  repository, so a checkout cannot pre-seed it; a replayed analysis must
  match the file's content, its package context and the exact executable.
  Entries carry no MAC: code running as the same user (including a test
  suite `verify` runs locally) can rewrite them, so gates that run
  untrusted tests should use `--no-cache`, a per-job cache directory or
  container execution.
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
  `binds`, never-fake-a-pass status mapping). `binds.files` holds digests
  of file bytes only: a report's canonical digest (`SourceRef::digest`)
  names it as evidence and is never written there.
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
- `monitor`: drift between a baseline and a current report (Newcombe's
  interval, made from the wider of a report's own one and Wilson's);
  confirmed regressions become incidents.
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
