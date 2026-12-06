# Runtime Evidence & Execution Graph (`v0.7.0`)

`src/runtime.rs` ingests or collects runtime line and branch coverage into `VerificationReport.runtime_evidence` and builds a test-to-code `ExecutionGraph` without fabricating per-test attribution when only aggregate coverage exists.

## Automated Collection (`--collect-coverage`)

1. **Configured `[project].coverage_command`**: Executes the configured coverage generator under `ExecutionPolicy` and loads `[project].coverage_path` (or auto-discovers `coverage/lcov.info`, `coverage/coverage-final.json`, `lcov.info`, `coverage/`).
2. **Native Node.js Per-Test `NODE_V8_COVERAGE` Collection**: When `[project].coverage_command` is omitted on a Node.js JS/TS project, CodeProof runs each active test individually with `node --test --test-name-pattern=^<test>$ <file>` and an isolated temporary `NODE_V8_COVERAGE` directory:
   - Emits genuine `CoverageAttribution::PerTest` (`runtime_per_test`) edges per `(requirement, test, target_file)` in `ExecutionGraph`.
   - Unions all raw V8 JSON spans through `parse_v8_coverage_json` for exact aggregate line and branch coverage (`source_format = "node_v8_per_test"`).
   - Enables two-stage fast-fail mutation testing without custom reporters or hand-authored per-test JSON files.

## Supported Pre-Generated Coverage Formats (`--coverage <PATH>`)

1. **Native Node.js V8 Coverage (`NODE_V8_COVERAGE` directory or `.json`)**: Parses V8 script ranges outermost-to-innermost so uncovered child blocks (`count == 0`) clear outer spans (`AggregateOnly`).
2. **LCOV (`*.info`)**: Parses `SF:`, `DA:`, `LF:`/`LH:`, `BRDA:`, and `BRF:`/`BRH:` (`AggregateOnly`).
3. **Istanbul / Vitest (`coverage-final.json`)**: Parses `statementMap`/`s`/`l` and `branchMap`/`b` (`AggregateOnly`).
4. **Explicit Per-Test JSON (`attribution: "per_test"`)**: Preserves `CoverageAttribution::PerTest` edges directly.

## Diff Invalidation Rule (`CP014`)

When `--diff <REF>` is passed, `collect_diff_invalidation_findings` cross-checks modified production files mapped to requirements:
- Emits `CP014` (`StaleRequirementEvidence`, High) if tests were not executed/failed/inconclusive, or if modified lines in a requirement's mapped file have 0 executed hits in runtime coverage (preventing stale `Verified` claims).
