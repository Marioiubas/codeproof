# CodeProof Scaling Roadmap: v0.22.1 → v1.0.0

Part I (v0.22.1–v0.32.0) is shipped; each version below records its deviations. [Part II](#part-ii-v033--v100) plans v0.33 to v1.0.0.

**Starting point (0.22.0).** 7 tree-sitter languages across 5 families. Rules CP001–CP015. The acceptance layer covers gate, policy, approvals, evals, monitor, remediation, import, pack and IntelligenceOS export, plus the JSONL/HTTP API and an MCP server. Benches: regression 30/30, dev 41 TP / 0 FP. The corpus has 6 pinned repos (`corpus/baseline.json`). `tests/` holds 25 suites and about 180 integration `#[test]`s.

**Performance baseline I measured.** `scan .` on this repo (97 files, about 45k LOC) takes 0.70 s wall time on 4 cores. Static analysis is single-threaded; only mutation uses `std::thread::scope`, at mutation/mod.rs:359. There is no per-file analysis cache, and walkers recurse once per AST node.

**Governing rule, unchanged.** Every check states its evidence kind. Only `formal` evidence may say "proven". Statistical results are estimates with n, an interval and a method, and are INCONCLUSIVE when any of these is missing or degenerate. Missing evidence is never PASS.

---

## 0. Audit fixes: finding → version

Severity is the verifier's rating. The two policy-typo findings (acceptance/policy.rs and surfaces/policy.rs) are merged into one entry.

| # | Finding (short) | Sev | Ships in |
|---|---|---|---|
| G1 | Gate ACCEPTs a tampered verification report (seal and signature never checked on load) | high | 0.22.1 (fail closed on seal mismatch) + 0.23.0 (`require_signed_evidence`) |
| G2 | Approvals replay against later changes; `approved_by` is unsigned | high | 0.23.0 (approval v2) |
| G3/S8 | Policy `[policy]`/`[protect]`/top-level typos silently ignored | high | 0.22.1 |
| G4 | Judge calibration gives κ=1.0 PASS from 1 human label | high | 0.22.1 (κ undefined → INCONCLUSIVE) + 0.24.0 (min n, pass_rate as Estimate) |
| G5 | `eval compare` PASSes with zero-width interval (n=1) and with missing baseline | high | 0.24.0 |
| G6 | `monitor` PASSes a 1.0→0.1 drop for non-Wilson estimates | high | 0.22.1 (non-comparable → INCONCLUSIVE) + 0.24.0 (real comparison) |
| S1 | Non-ASCII protected path bypasses `[protect]` (git C-quoting) | high | 0.22.1 |
| S3 | Mutant cache replays stale KILLED after the test oracle changes | high | 0.22.1 (key includes full-tree digest) + 0.23.0 (content-addressed inputs) |
| O1 | `--diff` on a subdirectory project drops all findings and passes | high | 0.22.1 |
| A2 | Java `Credit.java`/`Audit.java`/`Latest.java` classified as tests (rules disabled) | high | 0.22.1 |
| A4 | `test.each`, `@ParameterizedTest`, `#[rstest]` etc. invisible | high | 0.26.0 |
| G7 | `remediation` accepts a fresh ACCEPT that skipped the protected-path check | med | 0.23.0 |
| G8 | `export intelos`/`evidence` trust the stored verdict over the checks | med | 0.22.1 |
| G9 | Kani UNREACHABLE/UNSATISFIABLE promoted to "proven within scope" | med | 0.24.0 |
| G10 | Agent `argument_scope` prefix match (`/workspace-other`) | med | 0.22.1 |
| S2 | Mutation sandbox writes through a symlink into the real repo | med | 0.25.0 |
| S4 | Timeout not enforced after the shell exits (backgrounded child) | med | 0.25.0 |
| S5 | HTTP API slowloris blocks the single-threaded server | med | 0.25.0 (deadline) + 0.32.0 (worker pool) |
| S6 | Scan/verify follow symlinks out of the MCP/HTTP root | med | 0.25.0 |
| S7 | `codeproof.toml` typos silently drop gates; `doctor` says valid | med | 0.22.1 (warn + doctor error) → 0.23.0 (hard error) |
| S9 | SQLite contract deadlocks above about 64 KiB output | med | 0.25.0 |
| S10 | `--diff` silently drops non-ASCII file names from scope | med | 0.22.1 |
| S11 | `isolated` mode mounts the live repo RW (incl. `.git/hooks`) | med | 0.25.0 |
| O2 | `check-proof` reports "fresh" after non-source test inputs change | med | 0.23.0 |
| O3 | `compare` says NO REGRESSIONS when a requirement is deleted | med | 0.23.0 |
| O4 | Bench reports 100% P/R/F1 on an empty corpus | med | 0.24.0 |
| O5 | Bench ignores wrong-rule detections on defective cases | med | 0.24.0 |
| O6 | OSC escape injection from scanned source to the terminal | med | 0.25.0 |
| O7 | SARIF URIs not repo-relative and not percent-encoded | med | 0.25.0 |
| A1 | Deep nesting → uncatchable stack overflow (exit 134), kills api/mcp | med | 0.25.0 (depth cap + big-stack worker) + 0.28.0 (iterative walkers) |
| A3 | Rust `cfg` substring match (`not(test)`, `feature="latest"`) | med | 0.22.1 |
| A5 | Helper lookup by leaf name (`ReactDOM.render` = asserting `render`) | med | 0.27.0 (stopgap) + 0.29.0 (resolved symbols) |
| A6 | Python `assert not False` defeats every rule | med | 0.27.0 |
| A7 | Focused tests (`.only`/`fit`/`fdescribe`) not flagged | med | 0.26.0 |
| A8 | CP004 tautology detection inconsistent across languages and APIs | med | 0.27.0 |
| A9 | FPs: JS yoda `assert(true === …)`, Vitest options arg, Go `tt *testing.T` | med | 0.26.0 |
| A10 | `discover --write` emits names the matcher reads as paths | med | 0.26.0 |
| A11 | `assert.New(t)` and unawaited `.resolves` counted as assertions | low | 0.26.0 |
| A12 | Benches lack adversarial fixtures; CP003 n=0 in dev | low | 0.24.0 (reporting) + every analysis release (fixtures) |
| O8 | README says `scan` exits 1 on any issue; Medium exits 0 | low | 0.25.0 (`--fail-on`) |
| O9 | `corpus.sh` fails only on rising counts, not on coverage collapse | low | 0.24.0 |
| O10 | Help/README say CP001–CP014; bench scope note wrong for heldout | low | 0.22.1 |

**Unconfirmed auditor side notes.** These are scheduled as investigations, not fixes:
- `.mts`/`.cts` files skipped silently → 0.26.0.
- `subprocess` missing from the Python stdlib list (CP012 FP) → 0.27.0.
- `#[cfg_attr(…, ignore)]` not CP002 → 0.26.0.
- `assert_eq!(add(1,2), add(1,2))` / weak oracle missing in a multi-test file → 0.27.0.
- Rule with a metric but no min/max is always satisfied; `z_for_confidence` clamping; duplicate human labels → 0.24.0.

---

## v0.22.1: Fail-closed patch (security/correctness hotfix)

**Theme.** Small, local changes that turn every confirmed silent-ACCEPT or silent-PASS path into BLOCK, INCONCLUSIVE or an error. No new features.

**Why now.** Eight of the eleven high findings have one-function fixes. Shipping them in a patch closes the gate bypasses before larger redesigns land.

**Deliverables**
- `src/git.rs`: add `-c core.quotePath=false` to `BASE_OVERRIDES`.
- `src/accept/gate.rs` `changed_paths_since`: use `-z`, and fail closed on any line starting with `"` (S1).
- `src/git_diff.rs`:
  - run `git diff --relative` with cwd=root, so paths are root-relative (O1);
  - unquote C-quoted `+++` paths (S10);
  - a non-empty diff that intersects zero scanned files → warning plus INCONCLUSIVE limitation.
- `src/accept/policy.rs`: `#[serde(deny_unknown_fields)]` on `Policy`, `PolicyMeta`, `Protect`. Also warn when `[protect].paths` is empty and `--diff`/`--changed-files` is given (G3/S8).
- `src/config.rs`: collect unknown keys (serde_ignored). Print a warning in verify/scan; `doctor` reports them as errors (S7, hard error in 0.23).
- `src/language.rs` `is_test_file` for Java: case-sensitive `*Test.java|*Tests.java|*IT.java|Test*.java` on the original name, plus `src/test/java` (A2).
- One shared `cfg_is_test(attr)` helper that parses cfg predicates, used by `analyzer/rust.rs`, `dataflow/rust.rs` and `discover.rs` (A3).
- `src/accept/evidence.rs` `load_any_report`:
  - recompute `proof_hash` for VerificationReports; on mismatch every check is INCONCLUSIVE, with a reason (G1 part 1);
  - call `refresh_verdict()` on acceptance reports, or reject a mismatch (G8).
- `src/accept/stats.rs` `cohen_kappa`: return `None` when 1−pe≈0. `judge.rs` maps `None` to INCONCLUSIVE (G4 part 1).
- `src/accept/monitor.rs`: non-comparable estimates or methods → INCONCLUSIVE; `(Info, Info)` with no numeric comparison → INCONCLUSIVE (G6 part 1).
- `src/accept/eval/agent.rs`: compare paths by components (G10).
- `src/cache.rs`: add a digest of every file copied into the mutation workspace to the mutant key (S3 stopgap).
- `src/main.rs`/README: CP001–CP015; bench scope note chosen per suite (O10).

**Acceptance criteria**
- One regression test for each repro in the audit table rows marked 0.22.1 (≥14 new tests in `tests/v221_fail_closed_tests.rs`). Each uses the auditor's fixture shape and asserts the new BLOCK/INCONCLUSIVE/error.
- Regression 30/30 and dev 41/0 unchanged. Corpus counts change only for gson (Java classification) and ripgrep (cfg); every delta is listed finding by finding in CHANGELOG.
- `cargo-semver-checks` passes. Policy files that were valid in 0.22.0 still parse; only misspelt keys fail.

**Risks**
- `deny_unknown_fields` breaks users with stray keys. Mitigation: the error names the closest valid key.
- The Java rename may *raise* corpus counts (real files now analysed). That is expected and documented.

---

## v0.23.0: Bound evidence (content-addressed inputs and gate provenance)

**Status: shipped.** Deviations: approvals bind content rather than base/head commits (a rebase with unchanged protected content stays approved), and carry no nonce (expiry bounds replay; content binding makes a replay approve only the approved bytes). Integrity grades are recorded in a new `Decision.evidence` list rather than inside `Decision.sources`.

**Theme.** Everything the gate, `check-proof`, `compare`, `remediation` and the caches trust is bound to content by digest and, where it matters, by signature.

**Why now.** This is the foundation for scaling. Incremental analysis (0.28) and fleet-wide gates (0.32) are unsafe while freshness and caches only see scanned source files and evidence can be edited in place.

**Deliverables**
- `src/artifact.rs`: a new `input_tree_digest` over every tracked and untracked non-ignored file under root, using the same walker as `copy_project_to_workspace`. `source_tree_hash` is kept as a separate field. `check-proof` prints both, labelled by coverage (O2). ARTIFACT_SPEC bumps its minor version.
- `src/cache.rs`: the mutant key uses `input_tree_digest`; each cache entry stores the sandbox digest and checks it on lookup (S3 final).
- `src/accept/gate.rs`, `policy.rs`, `evidence.rs`:
  - `gate --evidence-key <pub>` and policy `require_signed_evidence = true`;
  - per-source integrity status (`sealed`, `signed`, `unverified`) recorded in `Decision.sources` (G1 final).
- `src/accept/gate.rs` approvals: `codeproof-approval:v2` signs:
  - the policy digest;
  - the per-path post-change blob SHA;
  - the base and head commit;
  - `approved_by`;
  - an expiry and a nonce.

  v1 is rejected unless `accept_v1_approvals = true` (G2).
- `src/accept/remediation.rs`: require `changed_paths_checked`/`policy_digest_pinned` in the fresh decision when the original had them. Require a changed subject digest. Record the source digests of both decisions (G7).
- `src/compare.rs`: iterate the union of requirement IDs and add `removed_requirements`. Removals, verdict downgrades and `config_digest` changes count as regressions unless covered by a signed allow-list (O3).
- `src/config.rs`: unknown keys become a hard error (S7 final).
- New `docs/EVIDENCE_INTEGRITY.md`: what each digest covers and what it does not.

**Acceptance criteria**
- Each of the G1, G2, G7, O2, O3 and S3 repros flips to BLOCK, INCONCLUSIVE or "stale".
- Tests:
  - a property test: any single-byte change to any non-ignored file changes `input_tree_digest`;
  - a fuzz test: a mutated approval field fails verification.
- Digest cost: ≤10% overhead on `verify` for this repo; `input_tree_digest` of a 100k-file synthetic tree in <3 s (4 cores).
- Benches and corpus unchanged.

**Risks**
- Hashing large binary assets in monorepos. Mitigation: hash git blob ids from `git ls-files -s` when the tree is clean, and use content hashes only for dirty files.
- Approval v2 breaks pipelines. Mitigation: a migration note and a one-release opt-in for v1.

---

## v0.24.0: Statistics are estimates, never proof

**Theme.** Every statistical and judgment path enforces minimum n, non-degenerate intervals and coverage. The bench measures itself honestly.

**Status: shipped.** Deviations:
- Too few discordant pairs is not an `Estimate` defect. `eval compare` switches to an exact conservative interval (Bonferroni-combined one-sided Clopper–Pearson bounds on the two discordant rates), which is never zero-width, so identical models on a large set can still pass a tolerance the set can resolve. (Since 1.0.0-rc.11 one exact method serves every number of discordant pairs, and this one is there on request: `--min-discordant`.)
- `Estimate::defects` stays independent of policy. The policy's `min_n` was already enforced in rule evaluation.
- `monitor` compares non-Wilson rate estimates through the standard errors their intervals imply, not by rebuilding counts from `value × n`. Rebuilding counts would discard the clustering a trials-based interval accounts for. (Since 1.0.0-rc.13 the wider of both, for Wilson estimates too: near 100% either alone was too narrow.)
- Prusti output carries no vacuity signal, so Prusti results are unchanged.
- The bench JSON keeps the headline numbers when it suppresses them in text, and adds a `headline_suppressed` reason.

**Why now.** G4, G5 and G6 each produced PASS from no real evidence. That violates the project's governing rule, and IntelligenceOS consumes these verdicts directly.

**Deliverables**
- `src/accept/stats.rs`:
  - add `Estimate::defects` for zero-width intervals, n below the policy `min_n`, and too few discordant pairs (default 10);
  - remove the `z_for_confidence` silent clamp (record the confidence actually used);
  - exact McNemar interval.
- `src/accept/eval/model.rs` `compare_models`:
  - `--min-samples` (default 30);
  - baseline/candidate ID coverage check: missing predictions → INCONCLUSIVE, not a failure (G5).
- `src/accept/eval/judge.rs`:
  - minimum calibration n (default 30, configurable through the policy's `min_n`);
  - both labels present in the calibration set;
  - `pass_rate` emitted as an `Estimate` with a Wilson interval;
  - duplicate reviewer labels deduplicated (G4 final).
- `src/accept/monitor.rs`: real comparison for clustered-bootstrap+Wilson, trials and newcombe estimates via n and value. A sequential-testing option (always-valid confidence sequence) for repeated monitoring (G6 final).
- `src/accept/import/formal.rs`: Kani `UNREACHABLE`/`UNSATISFIABLE` and the cover summary → INCONCLUSIVE "possibly vacuous". Equivalent vacuity signals are checked for Prusti, Dafny and TLC (G9).
- `src/accept/policy.rs`: a rule with `metric` but no `min`/`max` is a validation error.
- `src/bench.rs`:
  - undefined ratios become `Option<f64>`, printed as `n/a` and emitted as JSON `null` (O4);
  - scoring per (case, rule), with wrong-rule detections as FP and listed in `misclassified` (O5);
  - the headline % is suppressed when any rule has n<5;
  - per-language n reported;
  - heldout on an empty or one-sided corpus exits non-zero (A12 reporting).
- `scripts/corpus.sh`: fail on drops in `files`/`tests` beyond 2%, on a missing baseline repo, and on per-rule drops beyond tolerance without `--update` (O9).
- A lint test that greps renderers and IntelligenceOS export: the word "proven" appears only on `formal` checks.

**Acceptance criteria**
- G4, G5, G6 and G9 repros → INCONCLUSIVE; O4 empty corpus → n/a with non-zero exit.
- The bench JSON schema gains `null`s, documented in BENCHMARK_METHODOLOGY.md.
- The O5 re-score produces an honest dev-suite precision; the number is published even if it falls below 100%.
- Stats property tests (≥20): interval width >0 when 0<k<n; coverage of nominal 95% intervals within ±2% across 10k simulations for Wilson and the paired bootstrap.

**Risks**
- Existing model gates that passed on small sets now escalate. This is intended, and the release notes include `eval sample-size` guidance.
- The re-scored bench may drop below 100%. That is a correct result and is not treated as a regression.

---

## v0.25.0: Hostile inputs, hermetic execution, safe outputs

**Theme.** No repository content can abort, hang, escape or inject into CodeProof. Outputs are standards-correct.

**Why now.** Multi-repo and server deployments (0.28–0.32) run CodeProof against untrusted PRs at volume. A single 24 KB file currently kills the api/mcp process.

**Deliverables**
- `src/analyzer/mod.rs`:
  - per-file analysis on a worker thread with a 256 MB stack;
  - pre-parse nesting-depth cap (default 2,000) → per-file INCONCLUSIVE "too deeply nested";
  - the same guard in `api`/`mcp` request handlers (A1 containment).
- Symlinks:
  - `collect_source_files` and `discover` use `entry.file_type()` and do not follow links; each candidate is canonicalised under root (S6);
  - mutation never targets a symlink;
  - in-sandbox links are re-validated against the *sandbox* root, or copied as files;
  - mutants are written with an `O_NOFOLLOW` open plus a canonical-prefix check (S2).
- `src/runner.rs`:
  - always kill the process group after the child exits;
  - reader joins bounded by the remaining deadline; reaching the deadline → `timed_out=true`, not passed (S4).
- `src/contracts/sqlite.rs`: concurrent pipe draining with a byte cap (S9).
- `src/api_http.rs`: an absolute per-request deadline; doc corrected (S5 part 1).
- `src/exec.rs`: Isolated mode runs baseline and coverage against a temp copy, or mounts `:ro` with a tmpfs overlay; `.git` is never writable; THREAT_MODEL.md documents the residual risk (S11).
- `src/term.rs`/`report.rs`: untrusted fields are sanitised (C0/C1 controls → visible escapes) independently of the colour policy (O6).
- `src/sarif.rs`: paths relative to the git toplevel via `uriBaseId`/`originalUriBaseIds`, percent-encoded (O7).
- `scan --fail-on <severity>` (default high); action.yml reports PASS-with-warnings; README corrected (O8).
- New `fixtures/hostile/`: deep nesting in all 5 families, symlink escapes, OSC payloads, a background-child test command, a 1 MB SQLite result and non-ASCII paths.

**Acceptance criteria**
- Every hostile fixture yields a report and an exit of 0, 1 or 2 (never 134).
- The api and mcp servers survive 1,000 hostile requests in a soak test.
- A slow client is cut off at 30 s while `/v1/version` answers in <1 s.
- The original tree's sha256 is unchanged after SIGKILL at a random point during `mutate` (repeated 50 times).
- The SARIF output validates against the SARIF 2.1.0 JSON schema in CI.

**Risks**
- The depth cap could hide real findings in generated code. Mitigation: it is reported as INCONCLUSIVE, never silent.
- The Isolated-mode copy adds I/O on large repos; this feeds into the 0.28 incremental copy work.

**Status: shipped.** Deviations:
- The depth cap is measured on the parse tree (8,000 levels) rather than as a 2,000-level text pre-check. Operator chains nest without brackets, and a text count could be triggered by brackets in a comment to hide a file's findings.
- Hostile fixtures are generated by `tests/v250_hostile_tests.rs` into temporary directories rather than checked in under `fixtures/hostile/`. A checked-in 50,000-level file would make CodeProof's own `verify .` INCONCLUSIVE.
- Isolated mode mounts `.git` read-only but still bind-mounts the work tree read-write (tests must build). Copying the tree is deferred to the 0.28 incremental-copy work, and the residual risk is documented in THREAT_MODEL.md section 6.
- The action keeps `verdict=PASS` for a scan with only non-blocking findings and reports them through a new `warnings` output and a `::warning::` annotation. A new verdict value would break workflows that compare against `PASS`.
- The 1,000-request soak test, the SIGKILL-during-mutate test and SARIF schema validation in CI are not added. Mutation never writes the original tree (it works in sandbox copies), and the per-request containment is covered by unit and integration tests.

---

## v0.26.0: Test declarations everywhere

**Theme.** Recognise every mainstream way of declaring, parameterising, focusing and skipping tests.

**Why now.** A4 lets the core CP003 rule be bypassed with very common syntax. Scaling to more repositories multiplies this gap, and A4 is the one remaining high analysis finding after 0.22.1.

**Deliverables**
- A shared `TestDeclaration` model (`src/analyzer/mod.rs`): kind (normal, parameterised, focused, skipped, todo), body node, display name.
- JS/TS (`analyzer/js_ts.rs`, `dataflow/ts.rs`):
  - `test|it` with `.each(...)(name, fn)`, `.concurrent`, `.failing`, `.only`, `.skip`, `.todo`;
  - `fit`/`fdescribe`/`xit`/`xdescribe`;
  - the body is the last function-typed argument (Vitest options, A9);
  - `.mts`/`.cts` handled.
- Java: annotation simple names after stripping the package: `Test`, `ParameterizedTest`, `RepeatedTest`, `TestFactory`, `TestTemplate`, TestNG `@Test`.
- Rust: `rstest`, `test_case`, `proptest!`, `quickcheck`, `wasm_bindgen_test`, `tokio::test`; `#[cfg_attr(…, ignore)]` → CP002.
- Go: read the `*testing.T`/`testing.TB` parameter name (A9); `assert.New`/`require.New` are constructors, with calls on the returned object counted (A11).
- New rule **CP016 focused_test**: flags `.only`/`fit`/`fdescribe`, and every non-focused sibling is treated as skipped for traceability (A7).
- JS: only an assertion whose argument is the literal `true` (checked on the AST) is tautological (A9 yoda). `.resolves`/`.rejects` count only when awaited or returned; otherwise a new unawaited-assertion finding (A11).
- `src/discover.rs` and `matcher.rs`: discover emits `file::name` or a `test_names = [...]` exact-match field; the matcher tries an exact name match before path or glob (A10).

**Acceptance criteria**
- Regression suite gains ≥40 adversarial fixtures (FN and FP) covering every A4/A7/A9/A11 example; CP003 n≥15 in regression.
- `discover --write && verify` round-trip test: every MAPPED requirement verifies as ≥ tested.
- Corpus: test counts rise (express, gson, ripgrep expected). Each new finding is reviewed and baseline.json updated, with no unexplained rises.
- No regression in the 30/30 and 41-TP benches.

**Risks**
- Large test-count jumps change trust scores. CHANGELOG explains this.
- CP016 may be noisy in repos that commit `.only` intentionally in examples. Mitigation: existing suppression comments.

**Status: shipped.** Deviations:
- The shared model is `analyzer::decl` with `model::TestKind` (`normal`, `parameterised`, `focused`, `skipped`, `todo`) on `TestCase`. Declarations are parsed per language into that kind rather than through one generic `TestDeclaration` struct, because the four grammars expose bodies differently (a JS argument, a Rust item, `proptest!` raw tokens).
- `discover` writes `file::name` references. A separate `test_names` field was not added: the matcher tries exact names and `file::name` before paths and globs, so a single `tests` list stays enough.
- Also done: Java jqwik `@Property` and TestNG `@Test(enabled = false)`; `#[test_case(... => expected)]` and `#[quickcheck]` results count as the oracle; tests inside `describe.skip`/`xdescribe` are skipped; a `.each` row value is not taken for mocha's `done`; a test whose only assertions are unawaited gets CP017 alone; TypeScript `.js` → `.ts` import resolution.
- Bench: regression 108 cases (48 new: 25 defective, 23 clean), TP 55, FP 5 (unchanged), TN 53, FN 0. CP003 is at n=17. The previous release got 30 of the 48 wrong.
- Corpus: unchanged. The expected test-count rises (express, gson, ripgrep) did not happen, because none of the pinned repositories uses the newly recognised forms.

---

## v0.27.0: One assertion model

**Theme.** A single normalised representation of assertions (lhs, rhs, operator, constant-truth) across languages and APIs, used by CP003, CP004, CP009 and CP012.

**Why now.** A5, A6 and A8 are the same defect: per-language string matching. A shared model is required before the interprocedural work in 0.29.

**Deliverables**
- `src/dataflow/assertion.rs` (new): normalises:
  - pytest `assert`, unittest `assert*`;
  - node `assert.*`, `expect` matchers, Chai;
  - Rust `assert!`/`assert_eq!`/`assert_ne!`/`debug_assert*`;
  - JUnit with a leading message argument, AssertJ, Truth;
  - testify `Equal`/`True`/`False`.
- Constant folding for `not`/`!`, parenthesised expressions, `x is x`, and literal truthiness. Add `not_operator` and `conditional_expression` to `eval_py_expr` (A6).
- Unified CP004: `is_pure_repeat(lhs) && lhs == rhs`, or a constant-true condition, for every API (A8). Keep the 0.22 rule that a call compared with itself is a repeatability check.
- Helper crediting on the full callee: a bare identifier or an import alias resolved through the file's import table; never `obj.method()` with a different binding (A5 stopgap).
- The Python stdlib list gains `subprocess`, `shutil`, `os.path` etc.; investigate the multi-test `assert_eq!(f(),f())` miss.

**Acceptance criteria**
- A cross-language CP004 table test: ≥5 spellings × 5 families, all flagged consistently.
- The A5, A6 and A8 repros are all fixed.
- Regression gains ≥25 fixtures. Corpus: report CP004 and CP003 deltas finding by finding; no unexplained rises.

**Risks**
- Normalisation can change counts in libraries with custom assertion DSLs. Mitigation: the existing helper index still credits them.

**Status: shipped.** Deviations:
- The model lives in `dataflow::assertion` as a `Check` enum (`Equal`, `NotEqual`, `Truthy`, `Falsy`) parsed from the assertion's text, with `truth()` for constant folding. It is not yet consumed by CP009/CP012 value tracking: the data-flow passes use it only to decide which local-only assertions CP004 already owns. Feeding operands into value tracking is left to the interprocedural work in 0.29.
- Unified CP004 also flags `assert_ne!(1, 2)` and its kin: distinct literals compared for inequality.
- A5 stopgap: a helper call through `x.` is refused when `x` is bound by an `import`/`require` of a package (not a relative path), a JavaScript runtime global, or a Python standard-library module. Same-file and relative-module helpers are still credited.
- The `assert_eq!(f(), f())` miss across several tests was not reproduced: a call compared with itself is a repeatability check and is never CP004, which is the 0.22 rule.
- Bench: regression 144 cases (36 new: 22 defective, 14 clean), TP 77, FP 5 (unchanged), TN 67, FN 0. CP004 is at n=26, CP003 at n=19. The previous release got 21 of the 36 wrong.
- Corpus: one change, flask `ignored_production_return` 11 → 10. The removed finding is `gc.disable()` in `test_app_freed_on_zero_refcount`, a standard-library call that was taken for production code. No count rose.
- Debug pass: an adversarial review found ten regressions (quadratic cost on huge assertions, stdlib-named receivers refused, path-alias imports taken for packages, JUnit message/delta pairing, literal comparison by text, `resolves`/`extracting` chains, Rust lifetimes) and seven pre-existing gaps (tuple assert, aliased stdlib imports, AVA, Chai properties, testify `f` variants). All are fixed with regression tests. The stdlib list ends at 51 modules, not the 75 first drafted.
- Known limitations: the NaN idiom `x != x` is CP004 by design; Go suite-style `s.Equal`, `x.should.equal(x)`, `assertTrue(Boolean.TRUE)` and destructured `require` are not read yet.

---

## v0.28.0: Scale I: parallel, incremental, monorepo-native

**Theme.** Make analysis fast enough to run on every PR of a large monorepo.

**Why now.** The correctness and robustness foundations (0.23 digests, 0.25 bounded workers) are in place. Today analysis is single-threaded at about 64k LOC/s (this repo: 0.70 s for 45k LOC on 4 cores) with no per-file cache.

**Deliverables**
- Iterative walkers: rewrite `walk`, `count_*_assertions`, `walk_body_for_prod_issues`, `eval_py_expr`, `collect_py_escaped` and `walk_public_symbols` over explicit stacks, then remove the big-stack workaround (A1 final).
- Parallel per-file analysis with a bounded thread pool (`std::thread::scope` or rayon). The two-phase package-helper index is built in parallel and then frozen. Output is deterministic regardless of thread count.
- Per-file analysis cache in `~/.cache/codeproof/analysis/`:
  - key = file content digest + language grammar version + rule-set version + package-scope digest;
  - cached findings are replayed only when all four match.
- Monorepo workspaces:
  - `[workspace] members = [...]` in a root codeproof.toml, with per-member configs, thresholds and reports;
  - `verify --affected <base>` computes affected members from `--diff` plus member dependency edges;
  - aggregate report.
- Memory budget: stream findings, and drop parse trees after each file.
- `codeproof bench --perf`: a synthetic generator (1k, 10k, 100k files across 7 languages), with wall time, peak RSS and cache hit rate tracked in CI.

**Acceptance criteria**
- Cold `scan` throughput ≥3× the 0.27 baseline on 4 cores and ≥6× on 8 cores (perf bench).
- Warm re-scan after a one-file change in the 100k-file synthetic repo in <2 s.
- Peak RSS <1.5 GB at 100k files.
- Byte-identical JSON reports between `--jobs 1` and `--jobs N` across the full corpus (CI check).
- Corpus findings identical to 0.27.0.

**Risks**
- Nondeterminism from parallel helper indexing. Mitigation: deterministic merge order plus the byte-identity CI check.
- Cache poisoning. Mitigation: the cache lives under the user directory, entries carry digests, and `--no-cache` is honoured everywhere.


**Status: shipped.** Deviations:
- Measured with `bench --perf` on 4 cores:
  - 100,000 generated files (1.04M lines): cold 18.5 s on one worker and 5.8 s on four (3.2×), warm re-scan after a one-file change 1.28 s, peak RSS 360 MiB.
  - Against 0.27.0: the 20,000-file repository went from 7.9 s to 1.05 s.
  - The 8-core criterion could not be measured here.
- The superlinear cost was not threading but the package-helper merge, which copied every peer's helpers and every repository-wide return type into each file. It is now one union per scope plus per-file narrowing.
- **Iterative walkers were not done:** workers keep the large analysis stack instead (A1 final moves to 0.29, alongside the symbol index that replaces most of these walks).
- **Findings are not streamed:** parse trees are dropped after each file, and 100k files peak at 360 MiB.
- **Cache key:** it includes a fingerprint of the running executable (its path, size, modification time, inode and the first and last mebibyte of its contents), not only a grammar and rule-set version, so a rebuild can never replay another build's results.
- **Package-index cache:** each file's contribution to the package index is cached too. Without it, a warm run re-parsed every file.
- **Workspaces:**
  - `depends_on` edges are declared in the root config, not inferred from build files.
  - A workspace report is rendered as terminal, Markdown or JSON; SARIF and HTML stay per member.
  - The MCP server and JSON API verify single projects.
- **Byte-identity in CI:** checked by `scripts/corpus.sh` across one worker without the cache, N workers filling it, and N workers replaying it, on every pinned repository.
- **Corpus:** reports are byte-identical to 0.27.0's.
- **Adversarial debug pass:** eight issues were found, and seven are fixed with regression tests:
  - per-file narrowing split raw and Unicode identifiers;
  - non-canonical member spellings escaped `--affected`;
  - files outside every member were never verified;
  - the worker pool crashed when it could not start a thread under `ulimit -v`;
  - pruning followed a symlinked cache directory;
  - a FIFO entry hung the scan;
  - `--files 0`.

  The eighth, cache entries without a MAC, is documented as a trust boundary instead. Code that runs as the user could forge any local key as well.
- **Fingerprint:** hashing the whole executable cost 2.7 s per debug invocation and timed out macOS CI, so the fingerprint is metadata plus the first and last mebibyte.

---

## v0.29.0: Scale II: repository symbol index and interprocedural evidence

**Theme.** Resolve names to symbols across files and packages. Use call graphs for helper crediting, CP012 and test-impact selection.

**Why now.** Name-based heuristics are the main remaining source of FP and FN (CHANGELOG 0.18/0.19 known limitations, A5). Large repos make name collisions common.

**Deliverables**
- `src/index/` (new): a per-language symbol table built from tree-sitter, with import/module resolution:
  - Python packages and relative imports;
  - JS/TS ESM/CJS and tsconfig paths;
  - Java packages;
  - Go modules;
  - Rust `mod`/`use`.

  It is persisted through the 0.28 cache.
- Function summaries (asserts / returns-receiver / void / pure / throws), propagated bottom-up over the call graph with a depth bound. Recursive SCCs → Unknown (abstain).
- Helpers matched by resolved symbol (A5 final); cross-package Java helpers; Python overrides matched by resolved class.
- Test impact analysis: `verify --diff` runs mutation only on mutants reachable from the changed symbols, and test selection uses the reverse call graph. Results are labelled `observed` for the selected scope only.
- An abstention report section listing call sites that could not be resolved, by reason.

**Acceptance criteria**
- Corpus: the CP012 and CP003 counts in gson, ripgrep and cobra fall, and each removal is justified. Zero new findings from resolution errors in a finding-by-finding review.
- Bench: ≥30 interprocedural fixtures (helper two hops away, same-named method on another class).
- Diff-scoped mutation on a 10k-file synthetic repo tests ≤20% of full-run mutants with ≥95% agreement on killed/survived for the affected scope.
- Index build ≤40% overhead on a cold scan and ~0 warm.

**Risks**
- Dynamic languages (Python and JS monkeypatching) defeat resolution. Mitigation: unresolved → Unknown, which suppresses rather than invents findings, and abstentions are reported.
- Scope creep into a type checker. Mitigation: summaries only, no type inference beyond declared types.


**Status: shipped.** Deviations: Rust `mod`/`use` is not indexed; `verify --diff` mutation is not yet scoped by `impact`, so the diff-scoped mutation criterion is not met; summaries are asserts / does not assert / unknown only (no returns-receiver, void, pure or throws); tsconfig `paths` are abstained on; the corpus criterion is not met: no finding changed against 0.28 (credit is granted only through unambiguous resolution, which an adversarial debug pass narrowed further). Index overhead on 20,000 generated files: +33% cold on 4 workers, +18% on one (within the 40% target); a warm re-scan rebuilds the index (+0.2 s), so the "~0 warm" target is not met.

---

## v0.30.0: More languages and frameworks

**Theme.** Extend coverage to the next most common enterprise stacks with the same rule semantics.

**Why now.** The 0.26 declaration model, 0.27 assertion model and 0.29 index make each new language mostly a grammar plus mappings rather than a rewrite.

**Deliverables**
- New languages: **Kotlin** (JUnit5/Kotest), **C#** (xUnit/NUnit/MSTest), **Ruby** (RSpec/Minitest). PHP (PHPUnit) is optional if the budget allows. Each adds:
  - `analyzer/<lang>.rs` and `dataflow/<lang>.rs`;
  - test-file conventions;
  - mutation operators;
  - an observed-results parser (TRX, JUnit XML, RSpec JSON).
- A generic **JUnit XML / CTRF** results importer, so any runner produces `observed` evidence.
- Framework packs as data (TOML): assertion and skip vocabularies per framework (pytest plugins, Mocha/Chai/Sinon, Spock, Ginkgo/Gomega). Pack authors extend them without code changes.
- Corpus expands from 6 to ≥12 pinned repos, at least one per new language.

**Acceptance criteria**
- Per new language: ≥15 regression fixtures with every CP rule applicable to it covered; heldout precision with a published 95% CI.
- The corpus baseline is recorded for the new repos, and all findings are hand-triaged in `docs/BENCHMARKS.md`.
- Grammar crates pinned and MSRV 1.90 maintained.
- Binary size growth ≤35%.

**Risks**
- Grammar crate ABI drift with tree-sitter 0.25. Mitigation: pin versions and add a grammar smoke test in `doctor`.
- Binary bloat. Mitigation: optional cargo features per language family.


**Status: shipped.** Deviations:
- No `dataflow/<lang>.rs`: CP009, CP012 and CP013 are not implemented for Kotlin, C# or Ruby, and they are not in the symbol index.
- Framework packs carry assertion vocabularies only. Skip and focus vocabularies are still built in.
- PHP was not done.
- Each language has 16 regression fixtures covering CP001–CP006 and CP016 (TP 105, FP 11, TN 87, FN 0 over the 192-case suite; the 95% precision interval is [0.838, 0.946]). There is no held-out corpus for the new languages, so the held-out criterion is not met.
- The corpus has twelve pinned repositories with every new finding hand-triaged in `docs/BENCHMARKS.md`.
- Binary size: the default build grows 81% (16.0 → 28.9 MB), outside the 35% budget. The planned mitigation shipped as cargo features (`lang-kotlin`, `lang-csharp`, `lang-ruby`): without them the binary grows 1%. They stay on by default.
- Grammar crates are pinned in `Cargo.lock`, and `doctor` smoke-tests every compiled grammar.

---

## v0.31.0: IntelligenceOS acceptance at scale (models, agents, infrastructure)

**Theme.** Stronger, still clearly typed guarantees for AI and infrastructure changes at fleet volume. Statistical evidence stays separate from proof.

**Why now.** 0.24 made individual estimates honest. Gating many models, agents and slices at once now needs multiplicity control and sequential monitoring, or false accepts grow with the number of checks.

**Deliverables**
- Multiplicity control in `src/accept/policy.rs`: Holm or Benjamini–Yekutieli across all statistical checks in a decision, with the adjusted level recorded per check.
- Stratified and sliced evaluation: per-slice Wilson intervals, minimum n per slice, and a worst-slice gate (`eval model --slice-by`).
- Agent contracts v2 (`src/accept/eval/agent.rs`):
  - canonicalised path, URL and host scopes;
  - argument schema contracts;
  - tool-sequence automata;
  - canary coverage report.

  Violations are `observed`; pass rates are `statistical`.
- Infrastructure: deployed-state vs. plan drift (`infra manifests --live`), and OPA/Rego and Kyverno result import as `static`/`observed`.
- Evidence bundles: in-toto/SLSA-style attestations for evaluation runs (dataset digest, runner digest, seeds), signed by the runner key. ComputeMesh results are marked unsigned until it supports attestation.
- IntelligenceOS envelope detail v1beta1 carries:
  - interval method, n, adjusted alpha;
  - vacuity flags;
  - evidence integrity status.

  Formal checks are the only ones with `claim: proven`.

**Acceptance criteria**
- Simulation suite: with 50 null checks per decision, the family-wise false-accept rate is ≤5% (10k runs).
- Monitor sequential test: ≤5% false-alarm rate over 100 looks.
- Agent v2 rejects every path-escape variant in a 30-case fuzz table.
- Envelope schema tests: a round-trip test, plus a test that no non-formal record serialises "proven".

**Risks**
- Multiplicity correction makes gates more conservative. Mitigation: policy authors choose families explicitly, and defaults are documented.
- The IntelligenceOS schema needs coordination with that team. Mitigation: ship v1beta1 behind a flag first.

**Status: shipped.** Deviations: multiplicity control is off unless a policy sets `multiplicity`; the family is every statistical bound in the decision, not a policy-chosen family. Checks whose interval cannot be inverted into a p-value (anything but a single-trial binomial rate) enter the family with a conservative p of (1−confidence)/2 when the interval clears the bar, else 1. The FWER simulation uses n=200 per check at the 0.9 bar; the monitor simulation uses 400 series of 100 looks, not 10k. Path scopes are lexical (no symlink resolution: the runner's filesystem is not available); ambiguous spellings (encoded separators, `\` outside Windows paths, nested escapes) are refused rather than interpreted. A rule without a `metric` cannot be corrected, so under `multiplicity` it is unresolved on statistical checks. An adversarial debug pass found and fixed ten issues (see the 0.31.0 changelog). Live drift is a subset comparison of spec, data and labels for Kubernetes only; Terraform drift comes from the plan's `resource_drift`, not a live query. OPA results are read from conftest and `opa eval` output; CodeProof does not evaluate Rego. Envelope v1beta1 is behind `--detail v1beta1`; v1alpha1 stays the default.

---

## v0.32.0: Enterprise deployment and ecosystem

**Theme.** Run CodeProof as an organisation-wide service with auditable decisions, and meet developers where they work.

**Why now.** All the earlier pieces now exist: integrity (0.23), robustness (0.25), speed (0.28) and typed AI evidence (0.31).

**Deliverables**
- Server mode (`src/api_http.rs`):
  - bounded worker pool;
  - per-tenant queues and rate limits;
  - mTLS or OIDC auth;
  - request deadlines;
  - `/metrics` (Prometheus);
  - readiness and liveness probes (S5 final).
- Org policies: signed policy bundles with inheritance (org → team → repo) and only-stricter overrides enforced by `Policy::validate`; bundles are distributed via `pack`.
- Transparency log: an append-only, hash-chained log of gate decisions and approvals, with `codeproof audit verify-log` and an export for SIEM.
- Key management: KMS/HSM signer backends (PKCS#11, cloud KMS), key rotation, and a revocation list that the gate checks.
- Fleet reports: a multi-repo aggregate view (`codeproof fleet report --repos repos.txt`) with trend lines from stored reports.
- Integrations:
  - GitHub Action v2 (SARIF fix, PR annotations, `--fail-on`);
  - GitLab CI template and Buildkite plugin;
  - pre-commit hook;
  - an LSP server (diagnostics from the cached incremental scan);
  - a Backstage plugin reading the fleet report;
  - OpenTelemetry spans for CodeProof's own runs.

**Acceptance criteria**
- Server load test: 200 concurrent clients, 10k mixed requests, p99 `/v1/version` <50 ms and no request starved >30 s. One slow client cannot affect others.
- The log tamper test detects any edit or deletion.
- An org bundle override that loosens a threshold is rejected.
- Integrations: end-to-end CI jobs for GitHub, GitLab and pre-commit run against `fixtures/demo-auth`.
- The LSP returns diagnostics in <300 ms warm on the 10k-file synthetic repo.

**Risks**
- The scope is broad. Mitigation: KMS backends and Backstage may slip to 0.33 without blocking 1.0.
- The security surface grows with the server. Mitigation: the THREAT_MODEL.md update and an external review are prerequisites for 1.0.

**Status: shipped.** Deviations:
- **Server.**
  - mTLS and OIDC are not built in: terminate them at a fronting proxy (documented in OPERATIONS.md and THREAT_MODEL.md section 7).
  - Tenants share one bounded first-come-first-served queue, with a per-tenant in-flight cap and token bucket, rather than a queue per tenant.
  - Request deadlines cover reading the request (30 s), not analysis time.
  - The load test runs 200 concurrent clients against `/v1/version` and asserts all are answered with p99 under 5 s on shared CI runners, not 10k mixed requests at p99 < 50 ms.
- **Policy layers.**
  - Signed with the existing `attest sign --purpose policy-layer`, not distributed via `pack`.
  - `[policy]` settings combine strictest-wins rather than being rejected; only inherited rules (by id) and subject lists can be rejected as loosening.
- **Transparency log.** A local hash-chained JSONL file with signed checkpoints. Truncation of the tail is detected only against a checkpoint; there are no witnesses. Integrity holds only up to the last externally stored checkpoint.
- **Debug pass.** An adversarial review found and fixed seven issues (see the 0.32.0 changelog).
- **Keys.**
  - KMS/HSM backends slip to 0.33, as the risks allowed.
  - Revocation is a list of key ids. It is all-or-nothing, since signatures carry no trusted time.
- **Integrations.**
  - The GitLab template and Buildkite plugin are exercised in this repository's CI through the same commands (GitLab report, annotations, pre-commit entry), not in GitLab or Buildkite runners.
  - The LSP scans on open and save through the analysis cache. The 10k-file warm latency target was not measured.
  - The Backstage plugin and OpenTelemetry spans slip to 0.33.

---

## Part II: v0.33 → v1.0.0

**Starting point (0.32.0).**
- 10 languages (Kotlin, C# and Ruby since 0.30), rules CP001–CP017, and 60 requirements with about 430 tests.
- The acceptance layer runs as a multi-tenant service with signed policy layers, a transparency log and key revocation.
- The regression bench has 192 cases (TP 105, FP 11, FN 0). Every language has at least 16 cases, but only 4 of the 17 rules have 15 or more (CP001–CP004). CP009–CP015 have none: they need runtime, coverage or diff evidence, which the bench harness cannot express yet.
- CI runs on Linux and macOS only. There is no fuzzing.
- `verify`'s own test run reached about 165 s on macOS in 0.32, against a 180 s default budget (see the 0.32 changelog).

**What is left before 1.0.**
- Items earlier versions deferred: see the carry-over table below.
- The eight readiness criteria in the milestone section, of which five are open: frozen contracts, measured accuracy, continuous fuzzing, the security review and a single rule registry.

**How each version ships (unchanged from 0.22.1–0.32):**
1. Implement with tests and positive controls.
2. Mutation-check every new check.
3. Run an adversarial debug pass, and fix what it confirms, with regression tests, before merging.
4. Docs, changelog, and this file's "Status" entry list the deviations.

### Carry-over: deferred item → version

| Deferred item | From | Ships in |
|---|---|---|
| KMS/HSM signer backends | 0.32 | 0.33 |
| Key rotation; revocation that keeps earlier signatures valid | 0.32 | 0.33 |
| Witnesses for transparency-log checkpoints | 0.32 | 0.33 |
| Rollback protection for signed policy layers; separate org and team layer keys | 0.32 debug pass (unconfirmed) | 0.33 |
| Stale-lock race on the audit log | 0.32 debug pass (unconfirmed) | 0.33 |
| Per-tenant queues (fair scheduling) | 0.32 | 0.34 |
| Analysis deadlines (today only reading the request is bounded) | 0.32 | 0.34 |
| OpenTelemetry spans for CodeProof's own runs | 0.32 | 0.34 |
| Backstage plugin | 0.32 | 0.34 |
| Load test to the 0.32 spec (10k mixed requests, p99 < 50 ms) | 0.32 | 0.34 |
| LSP warm latency on 10k files; a malformed frame ends the server | 0.32 / 0.32 debug pass | 0.34 |
| Fleet view orders reports by self-reported `generated_at` | 0.32 debug pass (unconfirmed) | 0.34 |
| Envelope v1beta1 becomes the default; v1alpha1 is retired | 0.31 | 0.35 |
| Bench cases for CP009–CP015 (runtime, coverage and diff rules) | 0.24 / 0.30 | 0.36 |
| CP009, CP012 and CP013 for Kotlin, C# and Ruby; those languages in the symbol index | 0.30 | 0.37 |
| Held-out corpus for the new languages | 0.30 | 0.37 |
| Go suite `s.Equal`, `x.should.equal(x)`, `assertTrue(Boolean.TRUE)`, destructured `require` | 0.27 | 0.37 |
| Rust `mod`/`use` indexing, tsconfig `paths`, richer helper summaries, warm index reuse | 0.29 | 0.37 |
| `verify --diff` mutation scoped by `impact` | 0.29 | 0.37 |
| Iterative walkers (drop the 256 MB analysis stack) | 0.28 | 0.38 |
| Isolated mode copies the tree instead of a read-write bind mount | 0.25 | 0.38 |
| 1,000-request soak, SIGKILL-during-mutate test, SARIF schema validation in CI | 0.25 | 0.38 |
| Framework packs for skip and focus vocabularies | 0.30 | 0.37 |
| PHP | 0.30 | not before 1.0 (see "Not planned before 1.0") |

---

### v0.33.0: Keys and trust anchors

**Theme.** Every signature CodeProof checks has a key with a role, a lifetime and a revocation point, and keys can live outside the filesystem.

**Why now.** 0.32 made decisions auditable. A revocation list that is all-or-nothing, layer keys that can sign any layer, and a log that one writer can rewrite after its last checkpoint are the weakest links left in that chain.

**Deliverables**
- Signer backends behind one `Signer` trait:
  - `file` (today's Ed25519 PEM);
  - `command`: an external program receives the digest on stdin and returns the signature, which covers cloud KMS CLIs without linking their SDKs;
  - `pkcs11` (feature-gated) for HSMs.
- A keyring (`keys.toml`) with key id, public key, role (`evidence`, `approval`, `layer:org`, `layer:team`, `decision`, `log`), `not_before` and `not_after`. A key is accepted only for its role and within its window.
- Revocation anchored to the transparency log. A revocation entry is appended to the log, and signatures on entries logged before it stay valid. This replaces all-or-nothing revocation without needing trusted time.
- Policy-layer rollback protection. Each layer carries a monotonically increasing `version`. The repository pins the minimum version it accepts, and the log records the highest version seen, so an older, validly signed layer is refused.
- Checkpoint witnesses. `audit checkpoint --cosign` adds signatures from further keys, and `verify-log --witnesses k` requires k of them. A consistency check proves that a later checkpoint extends an earlier one.
- The audit lock records pid, host and start time. A stale lock is taken over only when its process is gone, and the takeover is logged.

**Acceptance criteria**
- A SoftHSM job in CI signs and verifies a decision through `pkcs11`, and a `command` signer test runs on every platform.
- Rotation: entries signed by the old key before rotation verify, and entries signed by it after its `not_after` are refused.
- Revocation: a signature logged before the revocation entry is accepted; one logged after it is refused.
- A team key cannot sign an org layer. An older layer version is refused after a newer one was seen.
- Rewriting the log after a checkpoint is detected when a witness's checkpoint is supplied.
- Every new check is mutation-checked, and the debug pass's findings are fixed.

**Risks**
- PKCS#11 bindings are unsafe FFI. Mitigation: they are feature-gated and off in the default build, and the `command` signer covers cloud KMS.
- Keyring migration. Mitigation: a single-key configuration keeps working as a keyring with one key of every role. It warns once.

**Status: shipped.** Deviations:
- There is no `Signer` trait or `pkcs11` crate. A signer reference is a `file`, `command:` or `pkcs11:` value of the existing key options. PKCS#11 goes through the OpenSSL `pkcs11` provider via the `openssl` CLI, so there is no FFI and no feature gate. The SoftHSM CI job signs a checkpoint and a decision.
- The layer version is `serial` (a whole number), because `[policy] version` was already free-form text.
- The keyring is opt-in (`--keyring`); without one, the single-key options work as before, with no warning.
- Witnesses use a new `audit cosign` command rather than `checkpoint --cosign`. The consistency check is done by the witness on its own copy of the log (`--previous` must be a prefix), not by a Merkle consistency proof.
- The lock takeover is reported on stderr, not written into the log.
- Rotation is covered by `not_before`/`not_after`, checked against the record's own time; revocation is anchored by log position.
- The debug pass confirmed 11 findings, all fixed with regression tests before release (see the 0.33.0 changelog). The two high ones were `check-decision --keyring` not verifying the signature, and a named layer that could be swapped for a copy of another. Added in response: `gate --log-checkpoint/--log-key`, `verify-log --keyring`, serial floors keyed by layer key and counted only from decisions the gate's own key signed, PID-namespace-aware lock takeover, and process-group signer timeouts (`CODEPROOF_SIGNER_TIMEOUT_SECS`).
- Mutation testing: 47 mutants, 46 caught; the survivor is equivalent.
- Residuals: a gate that does not sign trusts every logged decision for serial floors; two writers taking over one stale lock at the same instant can both proceed ("not reproduced in 300 trials" here; seen in 17 of 1,500 later, see 1.0.0-rc.8).

---

### v0.34.0: Service hardening and observability

**Theme.** The shared server is fair under load, bounded end to end, and observable from outside.

**Why now.** 0.32 shipped the server with one shared queue and no analysis deadline. Organisations that run it for many teams need one tenant not to be able to starve another, and need to see where time goes.

**Deliverables**
- Fair scheduling: a queue per tenant, drained round-robin with a weight from `tenants.toml`, within the global queue bound.
- Analysis deadlines: `--analysis-timeout`. Analysis checks the deadline between files and stops. The answer is 504 with an INCONCLUSIVE body, never a partial PASS, and the worker is reclaimed.
- Optional built-in OIDC bearer validation (feature-gated): JWKS from a pinned file, or from a URL with key pinning; audience, issuer, expiry and a claim mapped to a tenant. mTLS stays at the proxy.
- OpenTelemetry spans for `verify` phases, `gate` and each API request, exported as OTLP/JSON to a file or as OTLP/HTTP (feature-gated). The trace id is recorded in the decision.
- `integrations/backstage`: a plugin reading `fleet report --format json`, with the report's JSON schema tested in CI.
- Fleet ordering by transparency-log sequence when a log is given, else by a sealed report's signed time. Self-reported `generated_at` is shown but never decides "latest".
- LSP: a malformed frame is answered with a JSON-RPC parse error and the session continues; `didChange` is debounced.

**Acceptance criteria**
- A nightly load job sends 10,000 mixed requests from 200 clients. It records p50/p99 per route, starves no request for more than 30 s, and reports p99 for `/v1/version` against the 50 ms target on a dedicated runner. A miss is reported, not hidden.
- One tenant sending 10× its share does not raise another tenant's p99 queue wait above 2× its unloaded value.
- An analysis past its deadline answers 504 INCONCLUSIVE, and the worker serves the next request.
- LSP warm diagnostics on the 10,000-file synthetic repository are measured and published (target < 300 ms).
- A fleet test in which a stale report claims a newer `generated_at` does not change "latest".

**Risks**
- The scheduler's complexity. Mitigation: deficit round-robin with a property test that no tenant waits behind more than its weight's share.
- OTel dependencies are heavy. Mitigation: behind a feature; the default build writes OTLP/JSON with serde only.

**Status: shipped.** Deviations:
- OIDC is built in with no feature gate and no new crate: signatures are checked with the `openssl` command, like every other signature in CodeProof (`jsonwebtoken` was rejected: its RustCrypto backend pulls an `rsa` crate with an open advisory and licences cargo-deny refuses). The JWKS comes from a pinned file only, re-read when it changes; fetching it from a URL is left to the operator.
- OpenTelemetry is written as OTLP/JSON lines to a file only; there is no OTLP/HTTP exporter (a Collector's `otlpjsonfile` receiver ships the file).
- The fairness criterion is measured against service time: with one worker, an unloaded tenant's queue wait is about zero, so "2× its unloaded value" cannot be measured. The test is instead that tenant B's p99 queue wait (from `Server-Timing`) under a 10-client flood from A stays within 2× one scan's p99 service time. Locally: service p99 6.8 ms, B's queue p99 9.0 ms, A's 26.0 ms. An integration test checks that most of a 12-request backlog finishes after a request from another tenant.
- Fleet ordering is strict only with `--log` or `--evidence-key`; without them the old `generated_at` order stays, labelled `latest_basis: self-reported`, so existing callers are unchanged. Reports cited by one logged decision are concurrent and ordered worst verdict last.
- The LSP keeps full-document sync (`change: 0`); open, save and change are all debounced.
- The scheduler is deficit round-robin with unit cost; callers without a tenant share one class. The `--queue` bound stays shared, so `max_in_flight` must stay below it for the guarantee to hold (documented).
- The nightly job runs on GitHub-hosted runners, not a dedicated one, so latency targets are reported but do not fail the job. Local measurements: 2,000 mixed requests from 100 clients all answered, `/v1/version` p99 17.4 ms (target 50 ms); LSP warm diagnostics on 10,000 files p50 232 ms, p99 244 ms (target 300 ms), cold 5.5 s.
- A deadline stops analysis between files and phases; a test command already running is bounded by `test_timeout_secs`, not killed at the deadline. Its worker and tenant slot stay busy until it ends.
- The debug pass confirmed 5 findings, all fixed with regression tests before release (see the 0.34.0 changelog); four lower-risk OIDC hardening items it raised were fixed too. Most serious: a tenant could hold every worker by letting its requests time out.
- Mutation testing: 43 mutants of the new checks and fixes, 41 caught (some by the OIDC and scheduler unit tests). Survivors: the deadline check after `scan`'s analysis phase (equivalent: a per-file deadline error already ends the analysis) and freeing a tenant slot just after rather than just before the reply is sent (a race no test can observe deterministically).

---

### v0.35.0: One rule registry, frozen contracts

**Theme.** Everything CodeProof promises to other programs is written down once, versioned and tested for compatibility (1.0 criteria 2 and 8).

**Why now.** Freezing needs a release of notice before 1.0. Rule metadata today is repeated across README, `--help`, `explain` and SARIF, and has already drifted once (the O10 class).

**Deliverables**
- A rule registry: one table of id, name, languages, evidence kind, severity, rationale, examples and false-positive notes. It generates the README rule table, `explain`, SARIF rule metadata and `docs/RULES.md`, and CI fails on drift.
- JSON Schemas for the verification report, acceptance report, decision, policy, approval v2, pack manifest, transparency-log entry and checkpoint, fleet report and IntelligenceOS envelope. Each artifact carries `schema_version`.
- Compatibility tests:
  - every artifact the test suite writes validates against its schema;
  - an artifact of every kind from 0.23 onward still loads, or is refused with a message naming its version.
- IntelligenceOS envelope v1 becomes the default (from v1beta1). v1alpha1 is removed after a deprecation release.
- `DEPRECATION.md`: anything deprecated keeps working with a warning for at least two minor releases, and is removed only at a minor bump that the changelog names.
- An audit of the `codeproof::api` surface: internals become `pub(crate)` or `#[doc(hidden)]`, and `cargo-semver-checks` compares against the latest tag.
- The exit-code table is documented and tested for every command.

**Acceptance criteria**
- Changing one rule's description in the registry changes README, `explain` and SARIF together. An edit to the README table alone fails CI.
- Every schema validates every fixture artifact, and the 0.23-era artifact set loads or is refused by name.
- Every command's exit codes match the documented table.

**Risks**
- Schemas freeze mistakes. Mitigation: this release is the last chance to change them. The adversarial pass reviews the schemas themselves, not only the code.

**Status: shipped.** Deviations:
- Version fields keep their frozen names instead of all becoming `schema_version`: `schema` (pack bundle, log entry, checkpoint, fleet report), `version` (approval) and `detail.spec` (envelope). Renaming them would break every existing reader. Each schema names its field in `x-codeproof-version-field`, and `codeproof schema --list` lists them. Policies and pack manifests, which had no version, gain an optional `schema_version`.
- v1alpha1 is deprecated rather than removed: under the new DEPRECATION.md it must warn for two minor releases, so it may go in 0.37. v1beta1 is deprecated with it.
- "Every artifact the test suite writes" is tested as one pipeline in a temporary directory that writes an artifact of every kind with this build, the way a user would, and validates each. The rest of the suite's outputs are not all schema-checked.
- The 0.23–0.31 fixtures have no transparency-log or fleet artifacts: those commands arrived in 0.32. Fixtures were written by releases 0.23, 0.27, 0.31, 0.32, 0.33, 0.34 and 0.35, built from their merge commits; 0.24–0.26 and 0.28–0.30 wrote no new artifact formats.
- Exit codes: every command has a documented row and is tested to exit 2 on a bad argument. 28 of the 38 commands have scenarios in the new test, each checked against its row; ten commands have none here (`mutate`, `check-proof`, `watch`, `bench`, `impact`, `remote`, `monitor`, `infra`, `import`, `remediation`), nor do `eval`'s verdict codes; the release tests that introduced them cover their codes.
- Schemas exist for the eleven artifacts listed; the workspace report (`verify` at a workspace root), attestations, the pack index and lock, the golden lock and `scan`/`mutate --format json` have none yet, and DEPRECATION.md says so.
- Readers refuse any format version newer than they write, not only a new major: digests are recomputed from known fields, so an "additive" field would make an intact record look tampered. DEPRECATION.md therefore versions every format change.
- CI's semver baseline is the latest tag, which is v0.32.0 today because 0.33 and 0.34 were not tagged; until v0.35.0 is tagged the job compares across three minor versions and cannot fail.
- The debug pass confirmed 13 findings, all fixed or documented before release (see the 0.35.0 changelog). Most serious: a log holding a newer-format decision was read with the decision skipped, dropping the layer-rollback floor it carried.
- The API audit hid three internal modules (`index`, `signer`, `workspace`) with `#[doc(hidden)]` rather than making them `pub(crate)`: the binary and tests use them, and removing them would be a breaking change under semver. CI's semver job now compares with the latest release tag.

---

### v0.36.0: Accuracy I — every rule measured

**Theme.** No rule ships without a measured precision and recall with confidence intervals (1.0 criterion 3, first half).

**Why now.** The 1.0 claim "accuracy, honestly reported" is false for 13 of 17 rules: CP009–CP015 have no cases, and CP005–CP008, CP016 and CP017 have between 1 and 7.

**Deliverables**
- Bench harness support for runtime, coverage and diff evidence:
  - a case can carry a test command, a coverage file and a base/head pair;
  - CP009–CP015 can then be scored like the static rules.
- At least 15 positive and 15 negative cases for every rule, and at least 15 cases for every (rule, language) pair the registry says the rule applies to.
- Per-rule and per-language precision and recall with Wilson 95% intervals, case-level and rule-level. These are generated into `docs/ACCURACY.md` by `bench --format markdown`, and CI diff-checks the file.
- Fixes for the false-positive sources the larger suite exposes. The 11 known false positives (C# 2, Kotlin 2, Ruby 2, Rust 2, Java 1, Python 1, TypeScript 1) are triaged first.

**Acceptance criteria**
- No rule or applicable (rule, language) pair has fewer than 15 cases. `bench` fails if one does.
- `docs/ACCURACY.md` is regenerated in CI and matches the committed file.
- Intervals are reported as estimates, never as pass bars; a drop in precision from adding honest cases is not a regression.

**Risks**
- Writing fixtures to fit the rules. Mitigation: half of the new cases are taken from real repositories (the corpus and public issue trackers), with their source recorded.

**Status: shipped.** Deviations:
- Real excerpts are 40% of the on-disk corpus (631 of 1,577), not half. The share varies by rule: CP015 has 73 real to 33 authored, while CP006 has 48 to 91 and CP007 27 to 112. CP007's positives are all authored with fake values, because real hardcoded secrets cannot be copied. Real positives were scarce for CP009, CP012 and CP013, because maintained repositories rarely keep those defects. CP010, CP011 and CP014 are all authored projects.
- Real excerpts come only from commit-pinned files in permissively licensed repositories, not from issue trackers. Each was copied by a corpus author, who checked its licence at the time. Some excerpts were trimmed or wrapped to stand alone; each case's `note` says how.
- The corpus authors and the triage reviewers were AI agents working from the rule definitions, without seeing detector code or output while writing cases. A human review of the labels has not been done. Judgement calls are recorded in each case's `note`, and the ambiguous rows are listed in ACCURACY.md's error table.
- Triage found 14 label errors and changed no label to agree with the detector. The detector fixes it led to (see the 0.36.0 changelog) were measured on the same cases that exposed them, so those rules' rows are optimistic. 0.37's external held-out corpus is the unbiased check once non-authors contribute to it.
- Many triaged errors are known detector limits, left in the measurement rather than fixed here. Examples: CP006 checks function names but not classes, constants or fields; CP005 skips test code; CP012 suppresses every discarded call once any production-derived assertion exists; CP015's weak-assertion vocabulary is incomplete. Recall below 50% for CP005, CP006, CP009 and CP012 is the measured state, not a target.
- Each project case runs tests only when it names a `test_command`, so results do not depend on the installed toolchains. Runtime evidence in the corpus is therefore either a configured command (`true`, `false`, or a script) or none.
- The "11 known false positives" were the embedded suites' wrong-rule detections; with 0.35's larger dev suite there were 25. All were real CP003 or CP009 defects by definition, and are recorded as unscored rather than counted as true positives.
- An adversarial review before merging found that bench project cases inherited the caller's git environment and enclosing `.gitignore`, that the loader accepted paths outside the corpus, and that four of the detector fixes had lost true positives 0.35 found (CP015 `await expect`, CP007 legacy encrypted keys, CP002 subtest handles, CP009 read-only calls in callbacks). All were fixed with regression tests before release (see the changelog).

---

### v0.37.0: Accuracy II — language parity and an external held-out corpus

**Theme.** Every language gets the same depth of analysis, and accuracy is measured on code the authors did not choose (1.0 criterion 3, second half).

**Why now.** It is the second half of the accuracy work. Kotlin, C# and Ruby still lack the data-flow rules, and every held-out measurement so far is on author-picked cases.

**Deliverables**
- CP009, CP012 and CP013 for Kotlin, C# and Ruby, and those languages in the symbol index.
- 0.27's known gaps: Go suite-style `s.Equal`, chai `x.should.equal(x)`, `assertTrue(Boolean.TRUE)`, and destructured `require`.
- Framework packs gain skip and focus vocabularies, so new frameworks need no code.
- 0.29's leftovers:
  - Rust `mod`/`use` indexing;
  - tsconfig `paths`;
  - helper summaries for returns-receiver, void and throws;
  - warm index reuse (a re-scan without index changes costs about 0 s);
  - `verify --diff` mutation scoped by `impact`.
- An external held-out corpus:
  - a labelling guide, and a contribution process in CONTRIBUTING.md;
  - two independent labels per case, with Cohen's kappa reported;
  - a pinned set contributed by non-authors, run by `bench --suite heldout` in CI.

**Acceptance criteria**
- The 0.30 per-language fixtures for CP009/CP012/CP013 pass for Kotlin, C# and Ruby, with their bench cells at 15 or more.
- Held-out results are published with n, the interval and kappa. If kappa is undefined or below 0.6, the held-out result is INCONCLUSIVE.
- On the 20,000-file synthetic repository, a warm re-scan without index changes adds under 0.05 s for the index.
- A diff touching one function mutates only the code that the impact analysis says a test reaches.

**Risks**
- External contributions may be slow to arrive. Mitigation: the process opens now. 1.0 waits for the corpus; it is not replaced with an author-built set.

**Status: shipped.** Deviations:
- **The held-out corpus is empty.** The suite, the labelling guide ([docs/HELDOUT_LABELLING.md](HELDOUT_LABELLING.md)), the contribution process and the CI step exist, but no non-author has contributed a case yet, so `bench --suite heldout` is INCONCLUSIVE (exit 3) and [docs/HELDOUT.md](HELDOUT.md) says so. Nothing author-built stands in for it, and 1.0 criterion 3 stays open until it is measured.
- Identity is checked by handle: a case's contributor, labellers and adjudicator must be handles absent from `fixtures/heldout/heldout.toml`'s author list, and distinct where the guide requires it. That the handles belong to independent people rests on the pull-request trail and on maintainer review, not on anything the loader can prove.
- Kappa is computed over two rater slots ordered by lowercased handle, so with more than two labellers across the corpus the slots mix people; agreement is still per case between two independent labels.
- **Low recall on the new languages.** The new Kotlin, C# and Ruby cells are blind-labelled (the labeller saw neither the detectors nor their output) and every cell has 17–18 cases, meeting the 15-case floor. The rules abstain whenever unsure, so specificity is high and recall low: CP012 finds 1 of 9 positives in each language, CP009 2–3 of 9, CP013 3–5 of 9. CP012's recall is low in every language (about a quarter overall). These rows are measured, not tuned: no detector change was made against these cases.
- Real excerpts are a third of the new cases (50 of 150), below 0.36's 40%, and only 6 real positives were found, all CP012: these defects are rarely kept in maintained repositories.
- The 20,000-file warm re-scan adds 15–22 ms for the index, under the 0.05 s criterion; a cold index is a little slower than 0.36 (about 260 ms on 4 workers) because Rust is now indexed.
- **`verify --diff` scoping is by name.** An adversarial review found it skipped code that tests run through protocols and computed names; those cases are now kept in scope, but cross-file dynamic dispatch, reflection and macro-built names can still hide a caller. `--no-impact-scope` restores 0.36's behaviour, and [docs/RUNTIME_EVIDENCE.md](RUNTIME_EVIDENCE.md#diff-scoped-mutation---diff-v0370) lists the gaps. Mutants run the whole configured test command; running only the selected tests per mutant is not done.
- Returns-receiver feeds CP009 only in Rust and Python, and the throws summary is used only for Python `pytest.raises`/`assertRaises` blocks; the Java and JS summaries are computed but not yet consumed. Ginkgo focus, Kotest `x`/`f` prefixes, RSpec metadata, TestNG `enabled=false` and xUnit `Skip=` stay in code rather than packs.
- Three adversarial reviews before merging found 17 bugs, among them the unsound scoping above, nine Kotlin/C#/Ruby false-positive and performance problems, and a parser that never finished on one malformed Kotlin file; all were fixed with regression tests (see the 0.37.0 changelog). Every parse now has a time budget.

---

### v0.38.0: Robustness — fuzzing and every platform

**Theme.** Hostile input cannot crash or hang CodeProof on Linux, macOS or Windows, and continuous fuzzing keeps it that way (1.0 criterion 5).

**Why now.** The 30-day fuzzing clock in the 1.0 criteria must start well before 1.0. Windows users can install the release but are untested.

**Deliverables**
- `fuzz/` with cargo-fuzz targets for:
  - every language front end;
  - the config, policy, approval, decision, report and pack loaders;
  - transparency-log lines and checkpoints;
  - the HTTP request parser, LSP framing and MCP JSON-RPC.
- PR CI runs each target for 60 s, and a nightly job runs them for hours. Each crash becomes a regression test before it is fixed.
- `windows-latest` in the CI matrix. Path handling is fixed for drive letters, UNC paths, reserved names and case-insensitive collisions. The hostile-fixture suite runs on all three platforms.
- Iterative walkers replace the recursive ones (A1 final), so analysis no longer needs the 256 MB stack. Deeply nested fixtures prove it.
- Isolated mode copies the tree into the container rather than bind-mounting it read-write, closing the 0.25 residual.
- 0.25 leftovers: a 1,000-request soak test, a SIGKILL-during-`mutate` test proving the original tree is untouched, and SARIF schema validation in CI.
- CI time stays bounded:
  - test binaries are sharded;
  - self-verify reports its duration;
  - a job fails when the suite grows more than 20% in one release without a note in the changelog. This is the lesson of 0.32's budget overrun.

**Acceptance criteria**
- Every fuzz target is green for 60 s per PR and in nightly runs. The 30-day clock starts at this release.
- The full suite is green on Windows, macOS and Linux.
- An analysis of a 50,000-level nested file completes on an 8 MB stack.
- After `kill -9` during `mutate`, the original tree's hash is unchanged.

**Risks**
- Windows path bugs can be deep. Mitigation: they are found by the fuzzers and the hostile suite, and a known limitation is documented rather than the platform being skipped.

**Status: shipped.** Deviations:
- **Fuzz durations.** PR CI runs each of the 11 targets for 60 s as planned. The nightly job runs each for 30 min (90 min for `frontend`) rather than "hours", to fit the runner budget; the 30-day clock counts consecutive green nightly runs from this release ([docs/FUZZING.md](FUZZING.md)). `frontend` runs without AddressSanitizer (it makes analysis about ten times slower and does not instrument the grammars' C code) and with a 30 s per-input timeout, because a malformed Kotlin file can legitimately use five parse budgets (about 13 s) before it is reported unanalysed.
- The only crash the fuzzers found before release, a JavaScript test-name slicing panic, became `fuzz/regressions/frontend/js-unterminated-test-name-multibyte` and a test before it was fixed, as the plan requires.
- **Windows** is in the CI matrix and the full suite, including the hostile suite, runs there, but it was developed by cross-compiling and linting for `x86_64-pc-windows-gnu`; this release's CI run is its first execution on Windows. There is no Windows signal handler (the job object kills the test command, but an interrupted isolated run leaves its copy), and the copy step goes by path, so the copy-time link race is closed on Unix only. See [docs/WINDOWS.md](WINDOWS.md#known-limitations).
- **Walkers.** The 256 MB stack is gone (8 MB), and a 50,000-level file is analysed on it. Making traversal iterative exposed quadratic and cubic per-node climbs once the depth limit rose to 100,000; they were replaced by a per-file link index and per-scope caches, and `tests/v380_complexity_tests.rs` checks linear growth in every language. Two residuals remain: a few evaluators recurse up to 200 nested expressions and then abstain (losing recall on such tests), and Ruby examples at every level of a deeply nested `describe` are still quadratic in that nesting. Grammar scanners that abort on deep Python indentation or long Ruby heredoc delimiters are guarded before parsing.
- **Isolated mode** copies the tree into a private temporary directory and mounts the copy; results are read back without following links. After a SIGKILL of CodeProof the container is removed by an in-container watchdog (untested against live Podman), but a trusted-local test command, the copy and the mutation sandbox are left behind; SIGINT and SIGTERM clean all of them up.
- **Suite growth:** 603 tests at 0.37.0, 712 now (+18.1%), within the limit; the changelog carries a note anyway. The baseline stays at 0.37.0 until the next release updates it. Self-verify reports the test-run duration; durations are reported, not gated, because shared runners vary too much.

---

### v0.39.0: Security readiness

**Theme.** Every security claim is linked to a test, the release is verifiable end to end, and the system is ready for external review (1.0 criteria 6 and 7).

**Why now.** An external review is useful only once the code is close to frozen. The audit swarm in 1.0.0-rc needs this release's evidence.

**Deliverables**
- THREAT_MODEL.md claim → test links. Each claim cites test ids, and a checker fails CI when a cited test is missing or renamed.
- An evidence-kind check across every output format: a property test generates reports with every evidence kind and asserts that "proven" (and its translations in renderers) appears only on `formal` checks. Every statistical check carries n, interval, method and dataset digest, or is INCONCLUSIVE.
- Release supply chain:
  - checksums signed keylessly (cosign), next to the existing build-provenance attestation;
  - a CycloneDX SBOM;
  - a reproducible-build check comparing two independent builds;
  - documented commands to verify a downloaded release.
- A review package: scope (gate, approvals, sandboxing, server mode, keys, log), build and test instructions, the threat model, and known limitations. External reviewers are engaged on it.
- Secure defaults are re-audited: the bind address, the tenant requirement, file permissions on keys and logs, and the content of error messages.

**Acceptance criteria**
- Removing a test that THREAT_MODEL.md cites fails CI.
- The evidence-kind property test covers text, JSON, SARIF, HTML, Markdown, the API and every IntelligenceOS envelope version.
- A downloaded release verifies against the published signature, provenance and SBOM by following the documented commands.
- The external review has started; its findings are tracked as issues with a severity.

**Risks**
- The review's timing is outside our control. Mitigation: 1.0 waits for its high-severity findings to be fixed, and the rest of the work does not.

**Status: shipped.** Deviations:
- **External review not started.** The review package ([docs/SECURITY_REVIEW.md](SECURITY_REVIEW.md)) is ready, but engaging reviewers is the maintainer's step and has not happened, so the acceptance criterion "the external review has started" is open. 1.0 still waits for it. In its place this release ran an internal adversarial review of its own diff: 13 confirmed findings (signing-key checks that ownership and the key's directory bypassed, the HTTP API naming its root in error messages, look-alike spellings of "proven" passing the claim check, `install.sh` outside the signed checksums, among others), each fixed with a regression test before release.
- **Claim links are checked twice.** `tests/v390_security_tests.rs` reads the source (a cited test must be a `#[test]`, not ignored, compiled out or commented out); the suite-growth CI job also checks every citation against the tests cargo actually lists, which a test hidden in a string or a compiled-out module cannot pass. Citations name a file and a test, but the second check matches names only.
- **Evidence kinds.** Only the structured claim is enforced: free text (titles, reasons) in an imported report is shown as written. A statistical FAIL stays FAIL rather than becoming INCONCLUSIVE, so a block never turns into an escalation. Stored reports from 0.38 whose statistical PASS or INFO lacks a dataset digest (agent prompt-injection estimates among them) now read as INCONCLUSIVE.
- **Supply chain.** One SBOM per target rather than one per release. Only the x86_64 musl binary is rebuilt and compared; the other four targets are not yet checked for reproducibility. `install.sh` is now one of the checksummed, signed and attested files.
- **Secure defaults.** Key ownership and directory checks are Unix-only; on Windows a key inherits its directory's ACL and no ownership check is made.
- **Suite growth:** the baseline moves to 0.38.0 (712 tests, 54 binaries); this release has 731 tests in 56 binaries (+2.7%).

---

### v1.0.0-rc.1: Audit closure and freeze

**Theme.** Prove the readiness criteria hold, then stop changing contracts.

**Deliverables**
- A full adversarial audit swarm over the same four areas as the 0.22 audit (`docs/AUDIT_0.22.md`), followed by a second, independent verification of each finding.
- Every high-severity finding fixed with a regression test. Each medium finding fixed, or listed as a documented limitation.
- Deprecated items scheduled for removal are removed, and schemas, CLI, exit codes and `codeproof::api` are frozen.
- A soak of at least two weeks: the corpus nightly, this repository's own CI, and the nightly load and fuzz jobs. Any schema or contract change restarts the soak.

**Acceptance criteria.** Every item in the 1.0 readiness milestone below is checked off with a link to its evidence. 1.0.0 is the rc with no code changes beyond fixes found during the soak.

**Status: shipped.** Deviations:
- **Audit swarm.** Four auditors (execution, acceptance, outputs, static analysis) read 0.39.0, and one independent verifier per area re-ran every reproduction. They confirmed 36 findings: 7 high, 17 medium and 12 low, with one more refuted. All 7 highs and 25 of the 29 others are fixed with regression tests (CP-69). The remaining four, all static-analysis blind spots (Ginkgo, bare JVM/.NET assertion forms, JS namespace-helper credit, `expect` in an unreturned callback), are documented limitations. The record is [docs/AUDIT_1.0_RC1.md](AUDIT_1.0_RC1.md). The auditors and verifiers are agents run by the project, not an external review. A further adversarial review of the rc.1 diff found nine defects in the fixes themselves (1 high: in-tree reports called stale; 5 medium; 3 low); all are fixed with regression tests.
- **Not yet met: "a follow-up swarm finds no high-severity issue".** This swarm found seven. All seven are fixed, but no second swarm has been run against rc.1. It belongs in the soak.
- **Soak not started.** The two-week soak (corpus nightly, CI, nightly load and fuzz) begins when rc.1 is tagged, and it runs alongside the 30-day fuzzing clock that started in 0.38. Any schema or contract change restarts it.
- **External review not started** (carried over from 0.39). 1.0 still waits for it.
- **The freeze is enforced by snapshots, not by a type.** `fixtures/contracts/` records the command line (every command, argument and flag), every schema's version and digest, and the exit-code table. Changing any of them fails `tests/v100_freeze_tests.rs`: removals must be deprecated first, and additions must be recorded. `codeproof::api` is held by `cargo-semver-checks` against the latest tag. A schema's description text counts as content: the acceptance-report schema changed in rc.1 only to correct a command name in a description (O10), and it was re-recorded at the same version.
- **Deprecations removed.** Envelope details v1beta1 and v1alpha1, deprecated since 0.35. Envelopes written with them are still read.
- **Compatibility fixtures** cover 0.23, 0.27, 0.31–0.35 and 0.39 (the 0.39 set was written by the 0.39.0 binary). 0.36–0.38 have none, and DEPRECATION.md now says so instead of claiming every release since 0.23.
- **Upgrade note:** `gate` treats evidence about the gated repository that is not about `HEAD`, or whose tree changed since, as stale (INCONCLUSIVE). That includes uncommitted edits to tracked files since `verify`, and, for a verification report, a commit the repository does not contain (a shallow clone).
- **Suite growth:** the baseline moves to 0.39.0 (731 tests, 56 binaries). This release has 790 tests in 60 binaries (+8.1%).

### v1.0.0-rc.2: Follow-up audit closure

**Theme.** Run the follow-up audit that criterion 1 asks for, and fix what it finds.

**Deliverables**
- A second audit over the same four areas, run against rc.1.
- Every high-severity finding fixed with a regression test. Each medium finding fixed, or listed as a documented limitation.
- Issue #48: an AegisQ run with incomplete coverage must not pass.

**Acceptance criteria.** Every finding is recorded in [AUDIT_1.0_RC2.md](AUDIT_1.0_RC2.md) with its test (requirement CP-70).

**Status: shipped.** Deviations:
- **rc.1 did not meet criterion 1.** The audit found 35 distinct defects: 11 high, 18 medium and 6 low. 34 are fixed; A14 (an approval does not cover the executable bit) is a documented limitation. The criterion stays open until a follow-up audit of rc.2 finds no high-severity issue.
- **The review of the fixes found 24 more defects**, six of them high, in the fixes themselves. All are fixed and listed in the audit record. This is a reason to expect the next audit to look at the new code first.
- **No separate verifiers.** Unlike the rc.1 audit, findings were confirmed by re-running each reproduction while fixing it, not by an independent agent.
- **The frozen contracts changed.** `approve` gained `--base-policy`, `--layer-key` and `--layer-key-for` (A11), and a description in the fleet-report schema was reworded. Both are additions and are recorded in `fixtures/contracts/`. A contract change restarts the soak, which had not started: rc.1 was never tagged.
- **Behaviour that is stricter than in rc.1** is listed under "Changed" in the changelog. The one most likely to need action: a gate whose `--approver-key` is its own `--sign-key` is refused.
- **#48:** the optional policy setting that would let an owner accept a declared, narrower scope is not included. Incomplete coverage is inconclusive, and the policy's `on_inconclusive` decides.
- **Soak and external review:** not started.

### v1.0.0-rc.3: Strict acceptance

**Theme.** The last known change to a frozen format, made before the soak starts (issue #46).

**Deliverables**
- A strict profile: `gate --strict` and `[policy] strict = true`.
- Imported AegisQ reports bound by SHA-256 and by commit.

**Acceptance criteria.** Requirement CP-71: a strict gate never accepts without a pinned policy digest, the changed paths and signed evidence, whichever of the policy, a layer or the pipeline asked for it.

**Status: shipped.** Deviations:
- **Two formats got a new version.** Policy 2 (adds `strict`) and decision 1.1.0 (adds `protection.strict`). Version 1 policies and 1.0.0 decisions are read as before; a CodeProof older than rc.3 refuses the new ones by version or field name.
- **The commit is stated, not read.** AegisQ does not record which commit it scanned, so `import aegisq --commit` takes the pipeline's word, and the report says so.
- **The review found a replay.** An independent reviewer found that a strict gate accepted an earlier signed report when the clone lacked its commit. Fixed for strict gates; the default is unchanged and documented.
- **Not included from #46:** verifying AegisQ's own report signatures. Its signing is still under review; the issue stays open for it.
- **Follow-up audit, soak and external review:** not started. The audit runs against this release, not rc.2.

### v1.0.0-rc.4: Third audit closure

**Theme.** Close the follow-up audit of rc.3 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.3, with severities defined beforehand and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.

**Acceptance criteria.** Requirement CP-72 and [AUDIT_1.0_RC3.md](AUDIT_1.0_RC3.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.3 did not meet criterion 1.** 52 findings were confirmed: 19 high, 22 medium and 11 low. 51 are fixed; S4 (a test that returns early under a real condition) is a documented limitation.
- **The number of highs rose** from audit to audit: 7, 11, 19. Most of the 19 are older than rc.1, so each audit has found what the ones before it missed. That says as much about the audits as about the code, and is a reason to expect more, not fewer, from the next.
- **The fixes had defects of their own.** Three reviewers found 35, 10 of them high, about half only on the release branch. They are fixed or documented in the record. The corrected code has been tested and the reviewers' reproductions re-run, but no reviewer has looked at it again.
- **Behaviour that is stricter than in rc.3** is listed under "Changed" in the changelog. The one most likely to need action: committed files in `build/`, `dist/` or `node_modules/` are now scanned.
- **No frozen format changed.** Unknown fields in sealed files are refused by checking them against the published schemas, which stay as they are. The API's `gate` params gained `changed_submodules`, and `compare --format json` an optional `notes` list.
- **Follow-up audit of rc.4:** done; it did not meet criterion 1 either (rc.5). Soak and external review: not started.

### v1.0.0-rc.5: Fourth audit closure

**Theme.** Close the follow-up audit of rc.4 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.4, with the severities of the audit before and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.

**Acceptance criteria.** Requirement CP-73 and [AUDIT_1.0_RC4.md](AUDIT_1.0_RC4.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.4 did not meet criterion 1.** 63 findings were confirmed: 17 high, 32 medium and 14 low. 60 are fixed; F22 (coverage with relative paths from another package), F19 (finished API answers held in memory) and O7 (the executable bit is not in the digest) are documented limitations.
- **The number of highs has not come down:** 7, 11, 19, 17. Two of the 63 findings came with rc.4; the rest had been missed before. Another audit should be expected to find more.
- **The fixes had defects of their own.** Four reviewers found some 50. About a third were never in a release. The corrected code has been tested and the reviewers' reproductions re-run, but no reviewer has looked at it again.
- **Not every form of a test that cannot fail is found.** The record lists the known ones that are still credited.
- **Verification report format 0.8.2.** Results that could belong to several tests are inconclusive, and the report says so in optional fields. Older reports are read as before; an older CodeProof refuses a newer report, by version.
- **Behaviour that is stricter than in rc.4** is listed under "Changed" in the changelog. The one most likely to need action: a `coverage_command` that only converts the report of the test run must now write its own.
- **Follow-up audit of rc.5:** done; it did not meet criterion 1 either (rc.6). Soak and external review: not started.

### v1.0.0-rc.6: Fifth audit closure

**Theme.** Close the follow-up audit of rc.5 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.5, with the severities of the audits before and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.

**Acceptance criteria.** Requirement CP-74 and [AUDIT_1.0_RC5.md](AUDIT_1.0_RC5.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.5 did not meet criterion 1.** 66 findings were confirmed: 17 high, 27 medium and 22 low. 64 are fixed; O9 (what a link out of the repository points to is not in the digest) is by design, and E12 (examples that pin 0.39.0) waits for 1.0.
- **The number of highs has not come down:** 7, 11, 19, 17, 17. Most of the findings are older than rc.5. Another audit should be expected to find more, and criterion 1 as it is written may not be met by repeating audits of this kind alone.
- **A statement about rc.5 was wrong.** Its notes said that a test counts only by a result of its own. In several common cases it counted passes against the tests with that name. The changelog corrects this.
- **The reviews of the fixes** confirmed 69 more defects (13 high, 36 medium, 20 low), all fixed with regression tests. No reviewer has looked at these corrections.
- **Formats:** verification report 0.8.3 and acceptance report 1.1.0, with optional fields only. Older reports are read as before; an older CodeProof refuses a newer one, by version.
- **Behaviour that is stricter than in rc.5** is listed under "Changed" in the changelog. The ones most likely to need action: results that do not name the file are inconclusive when two files have a test of the same title, and a `@req` tag must touch its test.
- **Follow-up audit of rc.6:** done; it did not meet criterion 1 either (rc.7). Soak and external review: not started.

### v1.0.0-rc.7: Sixth audit closure

**Theme.** Close the follow-up audit of rc.6 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.6, with the severities of the audits before, an independent verifier per area and a second auditor for the acceptance layer.
- Every confirmed high fixed with a regression test; every medium fixed or documented.

**Acceptance criteria.** Requirement CP-75 and [AUDIT_1.0_RC6.md](AUDIT_1.0_RC6.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.6 did not meet criterion 1.** 64 findings were confirmed: 11 high, 26 medium and 27 low. The others are fixed, some in part; A7 (`maximum` without `type`) and B6 (the output of `policy resolve` as a policy) are documented.
- **The number of highs is 7, 11, 19, 17, 17, 11.** Ten of the eleven were in rc.5 already, where the last audit missed them. Another audit should be expected to find more.
- **The reviews of the fixes** went on for up to five rounds and did not run dry: 21 high-severity defects, two of them in rc.6 as well. Most came from credits that rc.7 had added. Those were withdrawn, so rc.6's answer stands there.
- **Valid tests were refused in the first round of fixes.** On 21 Python packages about 135 were. Rules that judge a call by its definition now fall back to the older answer wherever the definition is not certain.
- **Formats:** acceptance decision 1.2.0, with optional fields only. Older decisions are read as before; an older CodeProof refuses a newer one, by version.
- **Behaviour that is stricter than in rc.6** is listed under "Changed" in the changelog. The ones most likely to need action: a trailing `codeproof:ignore` covers its own line only, a tag on a subtest is about that subtest, and `remediation` in CI needs the history of the base.
- **The transparency log has four defects that are open in this release.** They were reported from outside the audit, were in rc.5 and rc.6 as well, and are only documented here ([THREAT_MODEL.md](THREAT_MODEL.md)). See 1.0.0-rc.8.
- **Follow-up audit of rc.7:** done as part of that of rc.8. Soak and external review: not started.

### v1.0.0-rc.8: Transparency log under failures

**Theme.** `audit append` and `gate --log` never report success for an entry that breaks the log.

**Deliverables**
- Two writers cannot take over one stale lock at once.
- An append after a last line without its newline, or while the clock is earlier than the last entry, does not break the log. This includes a log whose last entry is far in the future.
- Policy-layer serials are checked again under the lock, as revoked keys are.
- A regression test for each, in the same change.

**Source.** Tests of rc.5 with injected failures, written and reported by an AI assistant and not reviewed independently ([codeproof#63](https://github.com/Marioiubas/codeproof/pull/63#issuecomment-8028481669)). Three of the five results were reproduced on the code of rc.7; the causes of the other two were confirmed in the source.

**Status: shipped.**

**What shipped, and deviations from the plan**
- The operating system holds the lock. The lock file stays, and is removed after each write, so that older releases on the same log keep waiting for it.
- A clock that is slightly behind the last entry is waited for, a larger difference refused. An entry never gets a time that the clock did not show.
- A complete last line without its newline is kept, and the next entry starts a new line. An incomplete one is refused as before: there is no repair command.
- Also fixed: entries written in part, readers that meet a half-written line, a lock file that names nobody, and an interrupt between the start of the test command and its registration.
- `--decision-out` is written after the log.
- **Independent reviewers** found 14 defects in the first version, 11 in the second, 4 in the third, 5 in the fourth and 3 small ones in the fifth, most of them new in rc.8. In the first: a log that is reached through a link no longer kept releases up to rc.7 out, every logged signature was checked while the lock was held, and a refused gate left the last run's decision file. In the second: `--decision-out` could still replace a log in a directory that was not there yet, and a broken log read from a pipe passed `verify-log`. In the third: refusing such a path could delete the log. In the fourth: one directory mounted at two paths hid that two names are one file. All are fixed or, where an older release or a remote job is the cause, documented.
- **Residual:** the race of the takeover stays while a release up to rc.7 writes to the same log.
- **Follow-up audit of rc.8** (which covers rc.7): done; it did not meet criterion 1 either (rc.9). Soak and external review: not started.

### v1.0.0-rc.9: Seventh audit closure

**Theme.** Close the follow-up audit of rc.8 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.8, with the severities of the audits before and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.
- An independent review of the fixes, and one of all of them together.

**Acceptance criteria.** Requirement CP-76 and [AUDIT_1.0_RC8.md](AUDIT_1.0_RC8.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.8 did not meet criterion 1.** Nine highs were confirmed. Eight are older than rc.7, where earlier audits missed them; one came with the fixes in rc.7.
- **The number of highs is 7, 11, 19, 17, 17, 11, 9.** Another audit should be expected to find more.
- **The reviews of the fixes** went on for two to five rounds. They found five more highs that rc.8 has as well, and five that a fix had brought in; none of the five was released.
- **The first fixes refused valid work in four areas,** because "no check was recognised" was taken for "there is no check". The rule is now the other way round: refused only when it is certain, credited without a remark only when a check was found, and everything between keeps its credit with a limitation.
- **Not audited this time:** HTTP contracts and the host checks of `remote`.
- **Behaviour that is stricter than in rc.8** is listed under "Changed" in the changelog. The ones most likely to need action: results that do not name the file, `* text=auto` as a change of protected files, and `--decision-out` left empty by a gate that fails.
- **Follow-up audit of rc.9:** done; it did not meet criterion 1 either (rc.10). Soak and external review: not started.

### v1.0.0-rc.10: Eighth audit closure

**Theme.** Close the follow-up audit of rc.9 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.9, with the severities of the audits before and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.
- An independent review of each set of fixes, and one of all of them together.

**Acceptance criteria.** Requirement CP-77 and [AUDIT_1.0_RC9.md](AUDIT_1.0_RC9.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.9 did not meet criterion 1.** Seven highs were confirmed. One came with the fixes in rc.9, two in part; four are older.
- **The number of highs is 7, 11, 19, 17, 17, 11, 9, 7,** and the reviews found two more that rc.9 has. Another audit should be expected to find more.
- **The fixes are large:** more than 10,000 lines of source. New code is where a part of each audit's findings came from.
- **T4 is fixed in part.** Whether anything waits for a Rust task cannot be told from the text; there is a note where nothing visibly does.
- **Behaviour that is stricter than in rc.9** is listed under "Changed" in the changelog. The ones most likely to need action: commands that hide the exit code of a failing runner, approvals of links, and reports that merge several projects into one suite.
- **Follow-up audit of rc.10:** done; it did not meet criterion 1 either (rc.11). Soak and external review: not started.

### v1.0.0-rc.11: Ninth audit closure

**Theme.** Close the follow-up audit of rc.10 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.10, with the severities of the audits before and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.
- An independent review of each set of fixes, and of all of them together.

**Acceptance criteria.** Requirement CP-78 and [AUDIT_1.0_RC10.md](AUDIT_1.0_RC10.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.10 did not meet criterion 1.** Eight highs were confirmed; all are older than rc.10.
- **The number of highs is 7, 11, 19, 17, 17, 11, 9, 7, 8,** and the reviews found two more that rc.10 has. Another audit should be expected to find more.
- **The fixes are large again:** about 10,000 lines of source. New code is where a part of each audit's findings came from.
- **Two lows are open and documented** (A4, A5), and eleven findings are closed with a limit that the audit document names.
- **Behaviour that is stricter than in rc.10** is listed under "Changed" in the changelog. The ones most likely to need action: the level that the strict gate asks for, two requirements with the same id, and quiet runners in commands that can lose an exit code.
- **Follow-up audit of rc.11:** done; it did not meet criterion 1 either (rc.12). Soak and external review: not started.

### v1.0.0-rc.12: Tenth audit closure

**Theme.** Close the follow-up audit of rc.11 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.11, with the severities of the audits before and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.
- An independent review of each set of fixes, and of all of them together.

**Acceptance criteria.** Requirement CP-79 and [AUDIT_1.0_RC11.md](AUDIT_1.0_RC11.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.11 did not meet criterion 1.** Four highs were confirmed; all are older than rc.11.
- **The number of highs is 7, 11, 19, 17, 17, 11, 9, 7, 8, 4.** It is the lowest so far, and no proof that the next audit finds none.
- **The reviews found seven highs that fixes had brought in,** all of them credit for tests that check nothing. They were fixed before the sets were joined.
- **The fixes are large again:** about 10,000 lines of source.
- **Behaviour that is stricter than in rc.11** is listed under "Changed" in the changelog. The ones most likely to need action: skipped tests that a requirement names, checkers in the command that mutation runs, one run for two members, and a new baseline for `codeproof compare`.
- **Follow-up audit of rc.12:** done; it did not meet criterion 1 either (rc.13). Soak and external review: not started.

### v1.0.0-rc.13: Eleventh audit closure

**Theme.** Close the follow-up audit of rc.12 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.12, with the severities of the audits before and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.
- An independent review of each set of fixes, and of all of them together.

**Acceptance criteria.** Requirement CP-80 and [AUDIT_1.0_RC12.md](AUDIT_1.0_RC12.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.12 did not meet criterion 1.** Five highs were confirmed, all at the lower edge of "high" and all older than rc.12.
- **The number of highs is 7, 11, 19, 17, 17, 11, 9, 7, 8, 4, 5.**
- **The reviews of the fixes found six highs that fixes had brought in, and five of rc.12 that the audit had not seen.** Five of the six came from one rule, on failures that a test only stores; it was replaced by one that never gives full credit. All are fixed.
- **The fixes are smaller than those of rc.12,** about 5,700 lines of source against 10,000, but larger than the 600 per set that were aimed for.
- **Behaviour that is stricter than in rc.12** is listed under "Changed" in the changelog.
- **Follow-up audit of rc.13:** done; it did not meet criterion 1 either (rc.14). Soak and external review: not started.

### v1.0.0-rc.14: Twelfth audit closure

**Theme.** Close the follow-up audit of rc.13 that 1.0 criterion 1 asks for.

**Deliverables**
- An audit over the same four areas, run against rc.13, with the severities of the audits before and an independent verifier per area.
- Every confirmed high fixed with a regression test; every medium fixed or documented.
- An independent review of each set of fixes, and of all of them together.

**Acceptance criteria.** Requirement CP-81 and [AUDIT_1.0_RC13.md](AUDIT_1.0_RC13.md): no confirmed high is left open.

**Status: shipped.** Deviations:
- **rc.13 did not meet criterion 1.** Three highs were confirmed, all at the lower edge of "high". One came with rc.13.
- **The number of highs is 7, 11, 19, 17, 17, 11, 9, 7, 8, 4, 5, 3.**
- **The reviews of the fixes found more highs than the audit.** Nearly all were in code that judged something more kindly than rc.13, so new code may now only take credit away, with one exception that the audit document names. All are fixed.
- **The fixes are larger than was aimed for,** about 6,900 lines of source.
- **Behaviour that is stricter than in rc.13** is listed under "Changed" in the changelog.
- **Follow-up audit of rc.14, soak and external review:** not started.

### v1.0.0-rc.15: Testing the audits

**Theme.** Find out what the internal audits are worth before running another one.

**Deliverables**
- A planted-defects test: 20 defects in a private copy, and the usual auditors, who did not know of them.
- A forged-results campaign: tests and code that try to forge the result of their own run, against the strict gate.
- Every defect of CodeProof that either of them brought to light fixed with a regression test, or documented.

**Acceptance criteria.** Requirement CP-82. The audit of rc.15 follows, with a changed method.

**Status: shipped.** Deviations:
- **The auditors found 3 of the 20.** The defects are not published, for a later audit may use the like. The twelve audits before were made by the same method, so "no confirmed high" in one of them is weak evidence.
- **Three serious defects turned up besides, all older than rc.14.** Two forms of one of them stood among the known limitations of rc.4 and rc.8, rated lower.
- **The audit of rc.14 was skipped** in favour of one of rc.15.
- **Follow-up audit of rc.15, soak and external review:** not started.

### 1.0 criterion → version

| 1.0 criterion | Work in |
|---|---|
| 1. Audit closure | every version's debug pass; audits closed in 1.0.0-rc.1 (7 high), rc.2 (11), rc.4 (19), rc.5 (17), rc.6 (17), rc.7 (11), rc.9 (9), rc.10 (7), rc.11 (8), rc.12 (4), rc.13 (5) and rc.14 (3); open until a follow-up audit finds no high |
| 2. Stable contracts | 0.35 (schemas, deprecation, API surface); frozen in rc.1 |
| 3. Accuracy, honestly reported | 0.36 (every rule measured), 0.37 (parity, external held-out corpus) |
| 4. Scale | 0.28/0.29 (met for cold and warm scans); 0.37 (warm index reuse); 0.38 (deterministic output on three platforms) |
| 5. Robustness | 0.38 (fuzzing starts the 30-day clock; Windows) |
| 6. Evidence-kind integrity | 0.39 (property test over every output) |
| 7. Security | 0.33 (keys), 0.34 (service), 0.39 (claims linked to tests, signed releases, external review) |
| 8. Documentation | 0.35 (one rule registry); OPERATIONS.md updated in 0.33/0.34 |

### Not planned before 1.0

- **PHP and further languages.** They come after the rule registry and accuracy bar exist, so that each new language arrives measured.
- **A built-in mTLS terminator.** It stays at the fronting proxy; OIDC bearer validation is built in from 0.34.
- **A public transparency log** (Rekor or similar witnesses run by third parties). The 0.33 witness format is designed so a public log can be added in 1.x without breaking it.
- **Hosted service.** CodeProof stays a binary that an organisation runs; nothing in this plan depends on a service run by the authors.

---

## v1.0.0 readiness milestone

The release ships when every criterion below holds:

1. **Audit closure.** Every finding in §0 is fixed with a regression test, and a follow-up audit swarm with the same four areas finds no high-severity issue. Medium findings are either fixed or listed as documented limitations.
2. **Stable contracts.**
   - Report schema, ARTIFACT_SPEC, policy schema, approval v2, the IntelligenceOS envelope and the `codeproof::api` library are frozen at 1.0;
   - `cargo-semver-checks` is enforced;
   - a deprecation policy is published.
3. **Accuracy, honestly reported.**
   - Per-rule and per-language n≥15 in the regression and heldout suites for every shipped rule;
   - case-level and rule-level precision/recall published with 95% CIs;
   - an external heldout corpus contributed by non-authors.
4. **Scale.**
   - 100k-file monorepo: cold scan within the 0.28 targets, warm incremental <2 s;
   - deterministic output across thread counts.
5. **Robustness.**
   - Continuous fuzzing (cargo-fuzz on all parsers, the policy, approval and report loaders) for ≥30 days without an unresolved crash;
   - hostile-fixture suite green on Linux, macOS and Windows.
6. **Evidence-kind integrity.** An automated check that no non-`formal` output anywhere uses "proven". Every statistical check carries n, an interval, a method and a dataset digest, or is INCONCLUSIVE.
7. **Security.**
   - External review of gate, approvals, sandboxing and server mode;
   - signed releases with SLSA provenance;
   - THREAT_MODEL.md matches the code, with each claim linked to a test.
8. **Documentation.** README/help/explain generated from one rule registry, so CP ranges cannot drift (O10 class); an operator guide for server mode and org policies.
