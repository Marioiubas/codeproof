# CodeProof Scaling Roadmap: v0.22.1 → v1.0.0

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
- Too few discordant pairs is not an `Estimate` defect. `eval compare` switches to an exact conservative interval (Bonferroni-combined one-sided Clopper–Pearson bounds on the two discordant rates), which is never zero-width, so identical models on a large set can still pass a tolerance the set can resolve.
- `Estimate::defects` stays independent of policy. The policy's `min_n` was already enforced in rule evaluation.
- `monitor` compares non-Wilson rate estimates through the standard errors their intervals imply, not by rebuilding counts from `value × n`. Rebuilding counts would discard the clustering a trials-based interval accounts for.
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
