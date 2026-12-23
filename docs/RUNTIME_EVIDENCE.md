# Runtime Evidence & Execution Graph (`v0.7.0`)

`src/runtime.rs` ingests or collects runtime line and branch coverage into `VerificationReport.runtime_evidence` and builds a test-to-code `ExecutionGraph` without fabricating per-test attribution when only aggregate coverage exists.

## Automated Collection (`--collect-coverage`)

1. **Configured `[project].coverage_command`**: Executes the configured coverage generator under `ExecutionPolicy` and loads `[project].coverage_path` (or auto-discovers `coverage/lcov.info`, `coverage/coverage-final.json`, `lcov.info`, `coverage/`).
   Only a report that the command wrote is used (1.0.0-rc.5). Those that were there before, committed or left by the test run, are set aside while it runs, and put back if it writes none or is interrupted. They stay on disk in `.codeproof/aside/`, so that the next run can put back what a killed one left (1.0.0-rc.6). Two such runs in one directory would mix their reports: the second ends with an error. So the command must write its report itself: one that only converts the report of the test run does not find it, and the error says so.
2. **Native Node.js Per-Test `NODE_V8_COVERAGE` Collection**: When `[project].coverage_command` is omitted on a Node.js JS/TS project, CodeProof runs each active test individually with `node --test --test-name-pattern=^<test>$ <file>` and an isolated temporary `NODE_V8_COVERAGE` directory:
   - Emits genuine `CoverageAttribution::PerTest` (`runtime_per_test`) edges per `(requirement, test, target_file)` in `ExecutionGraph`.
   - Unions all raw V8 JSON spans through `parse_v8_coverage_json` for exact aggregate line and branch coverage (`source_format = "node_v8_per_test"`).
   - Enables two-stage fast-fail mutation testing without custom reporters or hand-authored per-test JSON files.

## Supported Pre-Generated Coverage Formats (`--coverage <PATH>`)

1. **Native Node.js V8 Coverage (`NODE_V8_COVERAGE` directory or `.json`)**: Parses V8 script ranges outermost-to-innermost so uncovered child blocks (`count == 0`) clear outer spans (`AggregateOnly`).
2. **LCOV (`*.info`)**: Parses `SF:`, `DA:`, `LF:`/`LH:`, `BRDA:`, and `BRF:`/`BRH:` (`AggregateOnly`).
3. **Istanbul / Vitest (`coverage-final.json`)**: Parses `statementMap`/`s`/`l` and `branchMap`/`b` (`AggregateOnly`).
4. **Explicit Per-Test JSON (`attribution: "per_test"`)**: Preserves `CoverageAttribution::PerTest` edges directly.

What a report counts for (1.0.0-rc.5):

- **Files inside the project only.** An absolute path outside the verified directory is ignored, so a report of a whole monorepo can be used for one package. A relative path is taken to be relative to the project: do not concatenate the reports of several packages.
- **Lines that exist.** A line beyond the end of its file that a report calls executed counts for nothing, with a warning: the report is about another version of the file. One it calls missed still counts as missed.
- **V8 offsets** count UTF-16 units, as V8 does, so text outside ASCII moves nothing.
- **A file that a loader rewrote** (1.0.0-rc.6): `tsx` and Node's `--experimental-transform-types` give V8 another text than the file's, and V8 counts in that one. Node keeps the lengths of its lines and its source map beside the coverage. Where the text differs, the counts are mapped back through the map, and without a usable map the report is an error. Lines within one token, as of a template string or a text in JSX, are not in a map: in code that did not run they count as missed. A loader that keeps no source map (`jiti`, `@swc-node`) is noticed by the length of the script that V8 measured, which is not that of the file, and is an error too (1.0.0-rc.7; before, the counts went to the wrong lines). For such a loader use a tool that instruments the source itself, such as `nyc` or Vitest's `istanbul` provider. An LCOV report from `c8` is no way out: `c8` reads the same V8 data and has the same wrong lines, and nothing in the report shows it.
- **A directory without a coverage document** (`coverage/` with an HTML report, say) is an error that asks for `coverage_path` (1.0.0-rc.6), not a measurement of 0 lines.
- **A line counts as executed when any code on it ran**, as in other coverage tools. Of `export const fee = (n) => n * 3;` the declaration runs when the file is loaded, also if `fee` is never called. A mutation run tells the two apart.

## Diff Invalidation Rule (`CP014`)

When `--diff <REF>` is passed, `collect_diff_invalidation_findings` cross-checks modified production files mapped to requirements:
- Emits `CP014` (`StaleRequirementEvidence`, High) if tests were not executed/failed/inconclusive, or if modified lines in a requirement's mapped file have 0 executed hits in runtime coverage (preventing stale `Verified` claims).

## Diff-scoped mutation (`--diff`, `v0.37.0`)

With `verify --mutate --diff REF` or `mutate --diff REF`, mutants are generated only on changed lines, and since 0.37 only in changed code that a test `impact` selects can reach. The rest are listed in the report's `out_of_scope` with a reason (`impact selects no test for this file`, or ``no test selected by impact reaches `name` ``). `--no-impact-scope` turns this off and mutates every changed line, as 0.36 did.

Reach is by name: a function is reached when its name appears in a selected test file, in the top level of a file those tests import (transitively), or in the body of a reached function. Because a skipped mutant is a check not run, scoping errs towards keeping code in scope:

- Always in scope: entry points (`main`, `init`), operator, formatting and protocol methods (Rust traits, Python dunders and protocol names, Ruby operator, setter and bang methods, `toString`/`equals`), decorated or annotated functions, every method in a Rust `impl Trait for T`, every Go method with a receiver, Kotlin `operator`/`override` and C# `override` functions, every method of a class that declares a supertype, methods of anonymous classes and JS object literals, and a JS `export default function`.
- A file that dispatches by a computed name (Python `getattr` with a non-literal name, Ruby `send`/`public_send`, JS `obj[expr]()`) is entirely in scope.
- When the index abstained on any import, a changed file that `impact` selects no test for stays in scope.

What it cannot see, and when to pass `--no-impact-scope`:

- Dynamic dispatch across files: `getattr(module, name)` on an imported module, plugins loaded with `importlib`, Ruby `send`/`method_missing`/`define_method` reaching methods defined elsewhere, JS `api[name]()` where `api` is an import.
- Reflection and naming conventions on classes with no supertype or annotation: serializer getters and setters (Jackson and similar), framework lifecycle methods without `extends`/`implements`, duck-typed library hooks whose names are not in the protocol lists, routes that name controller actions in strings.
- Rust identifiers built by macros (`paste!`, `concat_idents!`) and default methods of user traits.
- Code run only through a subprocess or a build step the tests do not import.

Matching by name over-includes (a name in a string or comment counts), which is safe. The unsound direction is any call path that never writes the function's name and is not covered above.
