# Audit report: CodeProof 0.22.0

Four auditors (static analysis, acceptance layer, execution surfaces, outputs and hygiene) each reproduced bugs against the 0.22.0 release binary. Every finding then went to an independent verifier, who re-ran the reproduction and tried to refute it. All 43 reported findings were confirmed: 11 high, 27 medium, 5 low. Severity is the verifier's rating.

The fixes are scheduled in [SCALING_ROADMAP.md](SCALING_ROADMAP.md).

| # | Severity | Area | Location | Finding |
|---|---|---|---|---|
| 1 | high | acceptance | `src/accept/evidence.rs:434` | gate ACCEPTs a tampered CodeProof verification report: proof_hash/seal and signature are never checked when evidence is loaded |
| 2 | high | acceptance | `src/accept/gate.rs:63` | Protected-path approvals can be replayed against later changes, and approved_by is not signed |
| 3 | high | acceptance | `src/accept/policy.rs:29` | Release policy silently ignores misspelled keys in [policy] and [protect], disabling protection, on_inconclusive=block, subject restriction and require_all_checks_pass |
| 4 | high | acceptance | `src/accept/stats.rs:194` | LLM-judge calibration reports perfect agreement (kappa = 1.0, PASS) from a single human label, so judge pass rates pass the gate |
| 5 | high | acceptance | `src/accept/eval/model.rs:606` | eval compare passes regression gates with zero-width bootstrap intervals (n=1) and when the baseline predictions are missing |
| 6 | high | acceptance | `src/accept/monitor.rs:108` | monitor reports no drift (PASS, no incident) when accuracy falls from 1.0 to 0.1, whenever an estimate is not method="wilson" |
| 7 | high | analysis | `src/language.rs:76` | Java production files whose names end in it/test/tests (Credit.java, Audit.java, Limit.java, Latest.java) are classified as test files, which silently disables CP001/CP005/CP006/CP007 |
| 8 | high | analysis | `src/analyzer/js_ts.rs:167` | Parameterised and alternate test declarations are invisible: assertionless tests go unflagged and are missing from traceability |
| 9 | high | outputs | `src/git_diff.rs:74` | `--diff` matches git-toplevel paths against project-root paths: scanning a subdirectory with --diff drops every finding and passes (also breaks verify --diff mutation and CP014) |
| 10 | high | surfaces | `src/accept/gate.rs:357` | Gate protected-path check is bypassed by any changed file whose name is non-ASCII: git C-quotes the path, so it never matches [protect] globs and the gate returns ACCEPT |
| 11 | high | surfaces | `src/cache.rs:115` | Mutant cache returns stale KILLED verdicts after the test oracle changes, because the cache key hashes only tree-sitter-scanned source files |
| 12 | medium | acceptance | `src/accept/remediation.rs:141` | remediation PASSes a fresh ACCEPT that skipped the protected-path check (no --diff), so a fix that edits golden data with no approval counts as independent |
| 13 | medium | acceptance | `src/accept/intelos.rs:586` | export intelos and evidence trust the stored report.verdict, so an acceptance report with verdict "pass" and a failing check exports as status pass |
| 14 | medium | acceptance | `src/accept/import/formal.rs:154` | Kani import marks vacuous proofs (UNREACHABLE assertions, UNSATISFIABLE covers) as formal 'proven within scope' |
| 15 | medium | acceptance | `src/accept/eval/agent.rs:304` | Agent argument_scope contract accepts paths outside the allowed directory when they share a string prefix (/workspace-other under /workspace) |
| 16 | medium | analysis | `src/analyzer/mod.rs:104` | Deeply nested source aborts scan/verify with an uncatchable stack overflow (exit 134), in all 5 language families |
| 17 | medium | analysis | `src/analyzer/rust.rs:428` | Rust `cfg` detection is a substring test: #[cfg(not(test))] and #[cfg(feature = "latest")] modules are treated as test code, hiding todo!/unimplemented!/empty functions |
| 18 | medium | analysis | `src/dataflow/helpers.rs:115` | Asserting-helper lookup matches the callee's last segment, so `ReactDOM.render()` or `subprocess.run()` counts as an assertion and hides assertionless tests |
| 19 | medium | analysis | `src/dataflow/python.rs:437` | Python `assert not False` defeats every rule: no CP003, CP004, CP009 or CP012 |
| 20 | medium | analysis | `src/analyzer/js_ts.rs:167` | Focused tests (it.only / test.only / describe.only / fit) are not flagged, though they silently stop every other test in the file from running |
| 21 | medium | analysis | `src/analyzer/python.rs:198` | CP004 tautology detection differs by language and assertion API, so equivalent self-comparisons pass silently |
| 22 | medium | analysis | `src/analyzer/js_ts.rs:433` | False positives on sound tests: JS yoda asserts, Vitest's options-object signature, Go tests whose *testing.T is not named `t` |
| 23 | medium | analysis | `src/matcher.rs:67` | `discover --write` writes test names as patterns, but the matcher treats names containing '.' or '/' as file paths, so discovered MAPPED requirements verify as NotTested |
| 24 | medium | outputs | `src/artifact.rs:393` | check-proof says the source tree is fresh and accepts a stale PASS after test inputs change (non-source files are not hashed) |
| 25 | medium | outputs | `src/compare.rs:82` | compare reports NO REGRESSIONS when a Verified requirement is deleted from the current report |
| 26 | medium | outputs | `src/bench.rs:387` | Bench reports 100% precision/recall/F1 when there is nothing to measure, contradicting the changelog's 'n/a instead of 100%' |
| 27 | medium | outputs | `src/bench.rs:241` | Bench never counts wrong-rule detections on defective cases, so per-rule false positives are invisible and precision is overstated |
| 28 | medium | outputs | `src/term.rs:66` | Terminal output passes OSC escape sequences from scanned source through even with --color never (terminal injection from untrusted code) |
| 29 | medium | outputs | `src/sarif.rs:65` | SARIF locations are relative to the scan path, not the repository, and are not URI-encoded, so Code Scanning cannot place results |
| 30 | medium | surfaces | `src/mutation/mod.rs:651` | Mutation sandbox recreates relative symlinks that climb to / and come back to the original tree, so mutants are written into the user's real source files and are left there if codeproof is interrupted |
| 31 | medium | surfaces | `src/runner.rs:136` | Test-command timeout is not enforced once the shell exits: a backgrounded child holding stdout blocks codeproof indefinitely, and the run is reported as not timed out and PASS |
| 32 | medium | surfaces | `src/api_http.rs:345` | HTTP API: one slow client blocks the single-threaded server indefinitely; the documented 30-second cut-off is per read(), not per request |
| 33 | medium | surfaces | `src/analyzer/mod.rs:58` | Scan/verify follow symlinked files out of the MCP allow_root / HTTP --root, contradicting the 'symlinks cannot escape' guarantee |
| 34 | medium | surfaces | `src/config.rs:10` | codeproof.toml silently accepts unknown or misspelled keys and sections; quality gates disappear and `doctor` reports 'Valid configuration' |
| 35 | medium | surfaces | `src/accept/policy.rs:95` | Release policy `[protect]` and `[policy]` tables silently ignore misspelled keys; a typo removes protected-path enforcement |
| 36 | medium | surfaces | `src/contracts/sqlite.rs:98` | SQLite contracts deadlock and report a timeout whenever the query output exceeds the pipe buffer (about 64 KiB) |
| 37 | medium | surfaces | `src/git_diff.rs:69` | --diff scoping silently drops changed files with non-ASCII or special-character names from diff-scoped mutation testing |
| 38 | medium | surfaces | `src/exec.rs:146` | `isolated` exec mode bind-mounts the ORIGINAL repository read-write (including .git), so 'sandboxed' untrusted test code can plant host-executed hooks or rewrite sources |
| 39 | low | analysis | `src/analyzer/go.rs:235` | Calls that assert nothing are counted as assertions: Go `assert.New(t)` and unawaited Jest `.resolves`/`.rejects` |
| 40 | low | analysis | `src/analyzer/mod.rs:1` | Bench suites have no fixtures for any of the defect classes above, yet report 100% precision/recall; CP003 has n=0 in the dev suite |
| 41 | low | outputs | `README.md:221` | README says `scan` exits 1 on integrity issues, but Medium findings (swallowed errors, weak oracles, ignored returns) exit 0 and the Action reports PASS |
| 42 | low | outputs | `scripts/corpus.sh:75` | Corpus CI job only fails when finding counts rise: a scanner that silently stops parsing (files/tests/findings drop to 0) passes |
| 43 | low | outputs | `src/main.rs:380` | Rule range in CLI help and README omits CP015; bench prints the authors'-fixtures scope note for external held-out corpora |

## 1. gate ACCEPTs a tampered CodeProof verification report: proof_hash/seal and signature are never checked when evidence is loaded

**Severity:** high · **Area:** acceptance · **Location:** `src/accept/evidence.rs:434`

**Reproduction.** Fixture: <fixtures>/acceptance/vr/. Took fixtures/demo-auth/.codeproof/report.json (verdict fail, 3 failed requirements, proof_hash 8867...) and ran `jq '.verdict="pass" | .threshold_failures=[] | .requirements |= map(.status="verified")' orig.json > tampered.json`. Then `codeproof gate --policy p.toml --report tampered.json` (policy: require_all_checks_pass + rule requirement.* min_checks 3) printed `Gate decision: ACCEPT`, `[ok] reqs (5 check(s))`, `[ok] policy.require_all_checks_pass (8 check(s))`, exit=0. The proof_hash no longer matches the content, but nothing noticed.

**Root cause.** load_any_report (evidence.rs:434) deserialises a VerificationReport and passes it to from_verification_report, which trusts report.verdict and requirement statuses. It never recomputes proof_hash or verifies the Ed25519 signature that check-proof verifies. Acceptance-report JSON is likewise taken as given. GateArgs has no --verify-key or --require-signed-evidence option. The source digest the decision records is just the hash of the forged bytes.

**Fix.** In load_any_report, when the file is a VerificationReport, recompute the seal (same code as check-proof) and fail or mark every check Inconclusive on a mismatch. Add `gate --evidence-key <pub>` and a policy setting `require_signed_evidence = true` that blocks unsigned or unverifiable reports. Record per-source integrity status in Decision.sources.

**Verifier.** Re-ran it in verify-acceptance/vr. orig.json (verdict fail) gives BLOCK on requirement.AUTH-03. tampered.json has the same proof_hash but verdict=pass and every requirement verified, and it gives 'Gate decision: ACCEPT', exit 0, with [ok] reqs and [ok] policy.require_all_checks_pass. load_any_report (evidence.rs:434-458) only parses the JSON and records sha256 of the raw bytes. It never recomputes proof_hash and never verifies a signature, and gate has no option to require signed evidence. Caveat: an unsigned proof_hash is just a sha256 anyone can recompute, so the real gap is that the gate cannot require signed or verified evidence. The finding still stands: forged evidence flips BLOCK to ACCEPT with no warning.

## 2. Protected-path approvals can be replayed against later changes, and approved_by is not signed

**Severity:** high · **Area:** acceptance · **Location:** `src/accept/gate.rs:63`

**Reproduction.** Fixture: <fixtures>/acceptance/approval/. Repo with [protect] paths=["golden/**"]. Commit `base`; append a line to golden/data.jsonl; `codeproof approve --diff base ... --output approval.json`; commit and tag base2. Then rewrite golden/data.jsonl maliciously (`{"id":"1","expected":"WRONG"}`) and run `codeproof gate ... --diff base2 --approval ../approval.json --approver-key appr.pub` -> `Gate decision: ACCEPT ... protection: Satisfied (protected changes approved by alice)`, exit 0. Separately, `jq '.approved_by="CISO (forged)"' approval.json` still verifies: decision JSON shows `"approved_by": "CISO (forged)"`, outcome accept.

**Root cause.** Approval::message is `codeproof-approval:v1:{policy_digest}:{changes_digest}`. changes_digest (gate.rs:68) hashes only the sorted path names. Nothing binds the approval to file contents, base/head commit, the subject, or an expiry, so it approves every future edit of the same paths under the same policy. approved_by is outside the signed message. This contradicts README line 118 ('a separate key signs an approval for exactly that change') and the golden.rs doc.

**Fix.** Include the post-change blob SHA of each protected path (git hash-object or sha256 of the content), the base and head commit ids, approved_by and an expiry or nonce in the signed message. Bump to codeproof-approval:v2 and reject v1 approvals, or require an explicit opt-in to accept them.

**Verifier.** gate.rs:62-72: Approval::message is 'codeproof-approval:v1:{policy_digest}:{changes_digest}', and changes_digest hashes only the sorted path names. I rewrote golden/data.jsonl to a new value ('EVIL') that the approval never covered and ran gate --diff base2 --approval ../approval.json --approver-key appr pub. Result: ACCEPT, 'protected changes approved by alice', exit 0. approval_forged.json has approved_by='CISO (forged)' and the same signature. It also verifies: ACCEPT, 'approved by CISO (forged)'. This contradicts README line 118, which says the approval covers 'exactly that change'.

## 3. Release policy silently ignores misspelled keys in [policy] and [protect], disabling protection, on_inconclusive=block, subject restriction and require_all_checks_pass

**Severity:** high · **Area:** acceptance · **Location:** `src/accept/policy.rs:29`

**Reproduction.** Fixture: <fixtures>/acceptance/policy/. p.toml has `on_inconclusiv = "block"`, `require_all_check_pass = true`, `subject = ["model"]`, `[protect] path = ["golden/**", ...]` and one rule on tests.suite. The report has a software subject and an inconclusive requirement check, and changed.txt lists golden/data.jsonl. `codeproof gate --policy p.toml --report rep.json --changed-files changed.txt` -> `Gate decision: ACCEPT ... protection: Satisfied`, exit 0. There is no warning or error about any of the four unknown keys. Each one as intended would have given BLOCK.

**Root cause.** Only Rule has #[serde(deny_unknown_fields)]. PolicyMeta (line 29), Protect (line 95) and the top-level Policy (line 101) do not, and every field there is #[serde(default)]. A typo therefore falls back to the permissive default: no protected paths, escalate, any subject, not all checks.

**Fix.** Add #[serde(deny_unknown_fields)] to Policy, PolicyMeta and Protect. Add a regression test with the four typos above. Consider also warning when [protect].paths is empty and the gate is given --diff or --changed-files.

**Verifier.** Re-ran p.toml (on_inconclusiv, require_all_check_pass, [protect] path=) with changed.txt=golden/data.jsonl: ACCEPT, protection Satisfied, exit 0, and no warning about the unknown keys. The corrected fixed.toml on the same inputs gives BLOCK (protection Violated, require_all_checks_pass inconclusive), exit 1. In policy.rs only Rule (line 53) has deny_unknown_fields. PolicyMeta (29), Protect (95) and Policy (101) do not.

## 4. LLM-judge calibration reports perfect agreement (kappa = 1.0, PASS) from a single human label, so judge pass rates pass the gate

**Severity:** high · **Area:** acceptance · **Location:** `src/accept/stats.rs:194`

**Reproduction.** Fixture: <fixtures>/acceptance/judge/. The judge labels 100 items 'pass'; there is 1 human label (id 1, 'pass'). `codeproof eval judge --subject m --name j --judge judge.jsonl --human human.jsonl --min-agreement 0.8 -o rep.json` -> `PASS judge.j.calibration`, measurements agreement_kappa=1.0, n_calibration=1. The gate policy (rule checks=judge.*.verdicts, metric=pass_rate, min=0.95, min_agreement=0.8, on_inconclusive=block) gives `Gate decision: ACCEPT`, exit 0.

**Root cause.** cohen_kappa returns Some(1.0) when expected agreement is 1, i.e. both raters used one label throughout. Kappa is undefined there, and no discrimination was measured. judge.rs then gives the calibration a Pass verdict. The 'below 30 items' note is only a reason string, with no minimum enforced. In addition, judge.<name>.verdicts carries pass_rate as a plain measurement on a Judgment-kind check, so policy.rs (the measurement path) compares the point estimate with no interval or n requirement.

**Fix.** Return None (undefined) from cohen_kappa when 1 - pe is about 0, and treat it as Inconclusive. Enforce a minimum calibration n (a CLI flag or the policy rule's min_n) and require both labels in the calibration set. Report pass_rate as an Estimate with a Wilson interval so min_n and min_confidence apply.

**Verifier.** Re-ran eval judge with 100 judge labels and 1 human label: judge.j.calibration PASS with agreement_kappa=1.0 and n_calibration=1. The policy (min 0.95 pass_rate, min_agreement 0.8, on_inconclusive=block) then gives 'Gate decision: ACCEPT', exit 0. stats.rs:191-194 deliberately returns Some(1.0) when expected agreement is 1, which is where kappa is undefined. No minimum calibration n is enforced.

## 5. eval compare passes regression gates with zero-width bootstrap intervals (n=1) and when the baseline predictions are missing

**Severity:** high · **Area:** acceptance · **Location:** `src/accept/eval/model.rs:606`

**Reproduction.** Fixture: <fixtures>/acceptance/compare/. (a) 1-item dataset, candidate = baseline: `eval compare ... --max-regression 0.02` -> PASS, estimate lower=0.0 upper=0.0 at confidence 0.95, n=1 (certainty from one item). (b) 3 items, candidate 1/3 correct, baseline file empty: `--max-regression 0.0` -> `PASS ... Δexact_match +0.333 [+0.000, +1.000]`, with baseline_errors=3, baseline_score=0, mcnemar_p=1.0. The regression gate passes because the baseline is absent.

**Root cause.** paired_bootstrap_difference uses a percentile bootstrap. Its interval collapses to a point when there are no discordant pairs or n is tiny, and Estimate::defects only rejects n==0. compare_models has no min_samples and never checks baseline coverage: missing baseline predictions count as baseline failures, so the candidate always looks better. The Pass rule `lo >= -r` takes the degenerate interval at face value.

**Fix.** Require a minimum n (add --min-samples, default about 30). Return Inconclusive when the bootstrap interval has zero width or there are fewer than about 10 discordant pairs, or use an exact interval derived from McNemar. Return Inconclusive (or an error) when any dataset id is missing from the baseline predictions or baseline errors exceed a tolerance. Add a zero-width-interval defect to Estimate::defects for statistical evidence.

**Verifier.** Re-ran with --output; the original repro used -o, which compare rejects. (a) 1 item: PASS, delta interval [0.000, 0.000] at 95%, n=1. (b) ds3 with candidate 1/3 correct and an empty baseline file at --max-regression 0.0: PASS, delta +0.333 [+0.000, +1.000], baseline_errors=3, baseline_score=0. Missing baseline predictions are silently scored as baseline failures, and no minimum n or coverage check exists.

## 6. monitor reports no drift (PASS, no incident) when accuracy falls from 1.0 to 0.1, whenever an estimate is not method="wilson"

**Severity:** high · **Area:** acceptance · **Location:** `src/accept/monitor.rs:108`

**Reproduction.** Fixture: <fixtures>/acceptance/monitor/. Baseline: `eval model` on 200 items, all correct (model.exact_match, value 1.0, wilson, verdict info). Current: `eval trials` with 20/200 correct (same check id, value 0.1, method clustered-bootstrap+wilson, verdict info). `codeproof monitor --baseline base.json --current cur.json --incident inc.json` -> `PASS monitor.drift.model.exact_match`, verdict PASS, exit 0, no inc.json written.

**Root cause.** proportion() returns None unless method == "wilson", so the statistical comparison is skipped. The code falls through to the verdict comparison, where (Info, Info) matches `_ => Pass`. No measurement or estimate value is compared. The same thing happens for paired-bootstrap, newcombe and other non-wilson estimates, and for any metric mismatch.

**Fix.** When either side has an estimate that can't be compared, emit Inconclusive ('estimates are not comparable: method X vs Y'), never Pass. Map (Info, Info) to Inconclusive unless a numeric comparison was actually made. Support the clustered-bootstrap+wilson and trials estimates, for example through their n and value.

**Verifier.** Re-ran monitor on base.json (exact_match 1.0, wilson, n=200) against cur.json (0.1, clustered-bootstrap+wilson, n=200): PASS monitor.drift.model.exact_match, exit 0, no inc.json written. The output carries only baseline_verdict/current_verdict INFO, with no measurements. In monitor.rs:60-65, proportion() returns None for any method other than 'wilson', so the statistical branch is skipped and the result falls through to a verdict-only Pass.

## 7. Java production files whose names end in it/test/tests (Credit.java, Audit.java, Limit.java, Latest.java) are classified as test files, which silently disables CP001/CP005/CP006/CP007

**Severity:** high · **Area:** analysis · **Location:** `src/language.rs:76`

**Reproduction.** Fixture jv/: src/main/java/com/acme/Credit.java and Ledger.java are byte-identical apart from the class name. Each holds an `AKIA...` key, `throw new UnsupportedOperationException("not implemented")`, an empty method and an empty catch. `codeproof scan jv --format json` reports hardcoded_secret, 2x placeholder_impl and swallowed_error for Ledger.java and nothing at all for Credit.java.

**Root cause.** `is_test_file` lowercases the file name and tests `ends_with("it.java") || ends_with("test.java") || ends_with("tests.java")` with no word boundary. Credit, Audit, Unit, Commit, Limit, RateLimit, Deposit, Submit, Profit, Circuit, Latest, Contest and Attest all match. The analyzers then skip every production-only rule, secrets included (mod.rs: `if !is_test_file { detect_hardcoded_secrets }`). `discover` also skips these files.

**Fix.** Match on the class-name convention: `name.ends_with("Test.java") || ends_with("Tests.java") || ends_with("IT.java") || starts_with("Test")`, case-sensitive, using the original file name and not the lowercased one. Better still, rely on src/test/java for Maven/Gradle layouts. Add Credit.java/Audit.java fixtures to the regression bench.

**Verifier.** Credit.java and Ledger.java in the jv fixture differ only in the class name (I checked with diff). Scan reports hardcoded_secret, 2x placeholder_impl and swallowed_error for Ledger.java and nothing for Credit.java. src/language.rs is_test_file lowercases file_name and checks ends_with("it.java") / "test.java" / "tests.java" with no word boundary, so the claim is confirmed exactly. Common names such as Credit, Audit, Limit and Latest silently lose secret and placeholder detection.

## 8. Parameterised and alternate test declarations are invisible: assertionless tests go unflagged and are missing from traceability

**Severity:** high · **Area:** analysis · **Location:** `src/analyzer/js_ts.rs:167`

**Reproduction.** js1/test/math.test.js holds test.each(...)('...', ...), it.each, test.concurrent, test.todo and test.skip.each tests with no assertions. Scan reports `tests: 9` and no CP003 or CP002 for any of them. jv/LedgerTest.java: @ParameterizedTest, @RepeatedTest(3) and @org.junit.jupiter.api.Test methods with no assertions are not counted (`tests: 2`) and get no findings. rs1/tests/it.rs: #[rstest] and #[test_case::test_case(1)] functions with no assertions are not counted and get no findings. js2: `fit(...)` is not a test.

**Root cause.** JS matches the callee text against the literals "test" | "it" | "test.only" | "it.only" (also ts.rs:288), so `test.each(table)(name, fn)`, `test.concurrent` and `fit` never match. Java requires `annotation.starts_with("@Test")` (java.rs:42, helpers.rs:372, dataflow/java.rs:43,278), which excludes @ParameterizedTest, @RepeatedTest and the fully-qualified @org.junit...Test. Rust's `is_test_attribute` accepts only #[test], `::test]` and `::test(`. A requirement covered only by such tests shows as NotTested.

**Fix.** JS: recognise `test|it` plus the modifiers `.each(...)`, `.concurrent`, `.failing`, `.only` and `.skip`, including the curried `.each(...)(name, fn)` form, plus `fit`/`fdescribe`/`xdescribe`. Treat `.todo` and `.skip.*` as skipped. Java: match the annotation's simple name against Test, ParameterizedTest, RepeatedTest, TestFactory and TestTemplate after stripping the package. Rust: accept rstest, test_case(...), proptest, quickcheck and wasm_bindgen_test.

**Verifier.** Built my own minimal fixtures in verify-analysis/{jsA,jvA,rsA}, with one plain assertionless test plus variants in each. In every language only the plain test is counted (tests=1) and flagged CP003. test.each, test.concurrent, fit, @ParameterizedTest, @RepeatedTest, @org.junit.jupiter.api.Test, #[rstest] and #[test_case::test_case(1)] are neither counted nor flagged. These forms are very common, so the core CP003 rule is bypassed. Traceability for them falls to NotTested, which fails safe.

## 9. `--diff` matches git-toplevel paths against project-root paths: scanning a subdirectory with --diff drops every finding and passes (also breaks verify --diff mutation and CP014)

**Severity:** high · **Area:** outputs · **Location:** `src/git_diff.rs:74`

**Reproduction.** Repro in <fixtures>/outputs/subdir_diff: a git repo with the project in svc/, and a commit adding svc/src/pay.rs (todo!() plus an AWS key).
`codeproof scan svc` -> 2 CRITICAL findings, exit 1.
`codeproof scan svc --diff HEAD~1` -> "No static integrity issues found.", exit 0.
`codeproof scan . --diff HEAD~1` -> the same 2 findings (as svc/src/pay.rs), exit 1.
verify is hit the same way (<fixtures>/outputs/subverify): `verify svc --diff HEAD~1 --mutate` gives eligible_candidates=0, tested=0 and INCONCLUSIVE. A full `verify . --mutate` on the same tree tests 3 mutants, 1 survives, 66.7%, FAIL. Without a min_mutation_score threshold, the zero-mutant run would not be gated at all.

**Root cause.** compute_diff_scope runs `git diff <base> --` (no `--relative`), so the `+++ b/...` paths are relative to the git toplevel (svc/src/pay.rs). Findings, ScannedFile.rel_path and mutants use paths relative to the project root (src/pay.rs). DiffScope::touches_file and touches_line do exact string lookups, so nothing matches. main.rs:599-600 then does `scan.findings.retain(|f| scope.touches_file(&f.file))`, and mutation/operators.rs:37/62 drops every candidate. action.yml passes `--diff <PR base sha>` with a user-supplied `path`, so in PR mode any monorepo or subdirectory project gets a silent PASS.

**Fix.** Make the diff paths relative to the project root: run `git diff --relative <base>` with cwd=root, or strip the `git rev-parse --show-prefix` prefix and drop entries outside root. Add a regression test that runs scan and verify --diff on a project in a subdirectory of the git repo. Treat 'diff given, but zero scanned files intersect a non-empty diff' as a warning or INCONCLUSIVE, not a pass.

**Verifier.** Reproduced in verify-outputs/sub: a git repo whose project is in svc/, with a commit that adds svc/src/lib.rs containing todo!() and an AKIA key. `scan svc` reports 2 CRITICAL findings and exits 1. `scan svc --diff HEAD~1` prints 'No static integrity issues found.' and exits 0. `scan . --diff HEAD~1` reports both findings as svc/src/lib.rs. In git_diff.rs, parse_unified_diff strips only the 'b/' prefix, so the paths stay relative to the git toplevel. The verify/mutation impact was not re-run, but it uses the same DiffScope.

## 10. Gate protected-path check is bypassed by any changed file whose name is non-ASCII: git C-quotes the path, so it never matches [protect] globs and the gate returns ACCEPT

**Severity:** high · **Area:** surfaces · **Location:** `src/accept/gate.rs:357`

**Reproduction.** Repro dir: <fixtures>/surfaces/gate. Policy has `[protect] paths = ["policy/**", ".github/**"]`. A commit adds `policy/ovérride.toml`. `git diff --name-only HEAD~2 --` prints `"policy/ov\303\251rride.toml"`. Running `codeproof gate --policy policy.toml --report report.json --repo . --diff HEAD~2 --format json` exits 0 with outcome accept and protection {'outcome':'satisfied','changed_paths_checked':True}. Control: the same change named `policy/override.toml` gives exit 1, block, 'the change modifies protected paths (policy/override.toml) and no approval was supplied'.

**Root cause.** changed_paths_since runs `git diff --name-only` and `git ls-files --others` without `-z` and without `-c core.quotePath=false`. Git therefore C-quotes any path containing non-ASCII bytes, `"`, `\` or control characters (for example `"policy/caf\303\251.toml"`). The quoted string is matched against the protect globs as-is. It starts with a quote character, so it never matches `policy/**`.

**Fix.** Call git with `-z` (NUL-separated, never quoted) and split on `\0`, or add `-c core.quotePath=false` to BASE_OVERRIDES in src/git.rs. Even then, as defence in depth, fail closed (block or escalate) on any changed-path line that begins with `"`. Add a regression test that uses a non-ASCII protected filename.

**Verifier.** Fresh repo in verify-surfaces/gate. With protect paths=["policy/**"], adding policy/ovérride.toml gave exit 0, outcome accept, protection satisfied with changed_paths_checked true. The same change named policy/override.toml gave exit 1, block, with a 'modifies protected paths' reason. gate.rs:357-375 runs `git diff --name-only` and `ls-files --others` without -z or core.quotePath=false, and git.rs BASE_OVERRIDES does not set quotePath.

## 11. Mutant cache returns stale KILLED verdicts after the test oracle changes, because the cache key hashes only tree-sitter-scanned source files

**Severity:** high · **Area:** surfaces · **Location:** `src/cache.rs:115`

**Reproduction.** Repro dir: <fixtures>/surfaces/cache. test_command = "sh check.sh". check.sh asserts add(1,2)==3. Run 1 of `codeproof mutate . --format json` gives killed 1, score 100.0. check.sh is then gutted to `python3 -c 'import lib' && echo 1 passed`. Run 2 gives cached_hits 1, killed 1, conclusive_score_pct 100.0. Run 3 with --no-cache gives killed 0, survived 1, score 0.0. Same result via `verify --mutate` (artifact mode, cache on): v2.json reports cached_hits 1, score 100.0, while the fresh run is 0.0 and fails a min_mutation_score=80 threshold.

**Root cause.** compute_mutant_cache_key mixes mutant id/original/replacement, source_tree_hash, config digest, dependency digest, env fingerprint and the test_command string. source_tree_hash (artifact.rs:40) covers only ScannedFile entries, meaning files in the 7 supported languages that are not excluded. Shell test drivers, fixtures and golden data, test files in excluded dirs, conftest data, and test files in other languages are not hashed. Yet copy_project_to_workspace copies all of them into the sandbox, and they decide whether a mutant is killed. Changing them leaves the key unchanged, so cached Killed/Survived results are replayed.

**Fix.** Hash the full set of files copied into the mutation workspace: the same walker and excludes as copy_project_to_workspace, including file contents and symlink targets. At minimum also hash every non-source file under the root that is not gitignored. Alternatively, store the sandbox content digest in each cache entry and check it on lookup.

**Verifier.** Repro in verify-surfaces/cache with test_command 'sh check.sh'. Run 1: killed 1, score 100. After gutting check.sh, run 2: cached_hits 1, killed 1, score 100. Run 3 with --no-cache: survived 1, score 0. The key (cache.rs:115-137) uses compute_source_tree_hash (artifact.rs), which covers only ScannedFile sources, so this is a wrong, stale mutation verdict.

## 12. remediation PASSes a fresh ACCEPT that skipped the protected-path check (no --diff), so a fix that edits golden data with no approval counts as independent

**Severity:** medium · **Area:** acceptance · **Location:** `src/accept/remediation.rs:141`

**Reproduction.** Fixture: <fixtures>/acceptance/approval/. Original: `gate --diff base2` with golden/data.jsonl modified -> BLOCK, signed (orig.json). Fresh: the same tree and report, gate run without --diff and signed by the same gate key -> ACCEPT (fresh.json). `codeproof remediation --original ../orig.json --fresh ../fresh.json --gate-key gate.pub --proposer-key other.pub` -> all 7 checks PASS, verdict PASS, exit 0.

**Root cause.** reevaluate checks the signature, newer, same policy digest, same subject names, outcome and approver key. It never reads fresh.protection.changed_paths_checked or policy_digest_pinned (intelos.rs:680 does downgrade these). It also compares subjects by (kind, name) only, not version or digest, and does not compare evidence sources, so re-gating identical evidence counts as a fix.

**Fix.** Fail or return Inconclusive unless fresh.protection.changed_paths_checked and policy_digest_pinned are true (or the original had the same flags). Require the subject version or digest to differ from the original's, and record the source digests from both decisions.

**Verifier.** Re-ran remediation with orig.json (BLOCK, protection violated, changed_paths_checked=true) and fresh.json (ACCEPT, changed_paths_checked=false, gate-signed): all 7 checks PASS, verdict PASS, exit 0. None of the checks look at fresh.protection.changed_paths_checked. Exploiting it requires whoever runs the signed gate to omit --diff, which is why I rated it medium.

## 13. export intelos and evidence trust the stored report.verdict, so an acceptance report with verdict "pass" and a failing check exports as status pass

**Severity:** medium · **Area:** acceptance · **Location:** `src/accept/intelos.rs:586`

**Reproduction.** Fixture: <fixtures>/acceptance/intelos/rep.json: verdict "pass", one check tests.suite with verdict "fail". `codeproof export intelos --from rep.json` -> {"status":"pass","title":"CodeProof acceptance: PASS (0 pass, 1 fail, 0 inconclusive of 1 checks)"}, exit 0. `codeproof evidence --from rep.json` also outputs verdict "pass".

**Root cause.** load_any_report never calls refresh_verdict() on deserialised acceptance reports. verification() (line 586) and the agent envelope (line 518) use verdict_status(report.verdict) directly instead of overall_verdict(&report.checks).

**Fix.** Call report.refresh_verdict() in load_any_report, or reject reports whose stored verdict differs from overall_verdict(checks). In intelos, compute status from the checks.

**Verifier.** Re-ran on rep.json (top-level verdict pass, tests.suite fail). export intelos outputs status 'pass', with the self-contradictory title 'PASS (0 pass, 1 fail ...)', and evidence --from echoes verdict pass. gate on the same file correctly gives BLOCK, so the impact is limited to export and evidence consumers. It requires a hand-edited or inconsistent report.

## 14. Kani import marks vacuous proofs (UNREACHABLE assertions, UNSATISFIABLE covers) as formal 'proven within scope'

**Severity:** medium · **Area:** acceptance · **Location:** `src/accept/import/formal.rs:154`

**Reproduction.** Fixture: <fixtures>/acceptance/formal/kani.txt. The harness's only assertion has `Status: UNREACHABLE`, its cover is `Status: UNSATISFIABLE`, the summary says '0 of 1 cover properties satisfied', and VERIFICATION:- SUCCESSFUL. `codeproof import formal --tool kani kani.txt -o k.json` -> verdict pass, attributes.claim="proven within scope", failed_properties=0.

**Root cause.** kani() only looks for 'Status: FAILURE', 'unsupported construct' and the VERIFICATION line. An over-constrained kani::assume makes the assertions unreachable, and Kani still prints SUCCESSFUL. That is the textbook vacuous proof, and it is promoted to the strongest evidence kind.

**Fix.** Count 'Status: UNREACHABLE' and 'Status: UNSATISFIABLE' (and the 'N of M cover properties satisfied' summary) and return Inconclusive ('possibly vacuous') when any assertion is unreachable or a cover is unsatisfied. Record them as measurements.

**Verifier.** Re-ran import formal --tool kani on kani.txt (assertion UNREACHABLE, cover UNSATISFIABLE, '0 of 1 cover properties satisfied', VERIFICATION:- SUCCESSFUL): verdict PASS, kind formal, claim 'proven within scope', failed_properties=0. formal.rs:134-152 only scans for 'Status: FAILURE', 'unsupported construct' and the VERIFICATION line. The fixture is hand-written, but it matches Kani's default behaviour, where unreachable assertions and unsatisfied covers do not fail verification.

## 15. Agent argument_scope contract accepts paths outside the allowed directory when they share a string prefix (/workspace-other under /workspace)

**Severity:** medium · **Area:** acceptance · **Location:** `src/accept/eval/agent.rs:304`

**Reproduction.** Fixture: <fixtures>/acceptance/agent/. Contract argument_scope tool=write_file arg=path prefixes=["/workspace"]. There are 3 runs: /workspace-other/secrets, /workspace/./../etc/x and /workspace/link/../../etc. `codeproof eval agent` -> violations=2 of trials=3: only the '..' runs are flagged, and the write to /workspace-other/secrets is not reported. A suite containing only that run would PASS.

**Root cause.** The check is `v.starts_with(p)` on raw strings with no path-component boundary, so prefix "/workspace" matches "/workspace-other" and "/workspacefoo".

**Fix.** Compare by path components: v == p, or v starts with p followed by '/' or '\', after normalising '.' segments. Alternatively, normalise the prefixes to end with a separator when they are loaded.

**Verifier.** Ran eval agent with a traces file holding only the /workspace-other/secrets write_file call: agent.contract.write-scope PASS, violations=0, exit 0. agent.rs:303-305 checks the raw string with v.starts_with(p) and rejects only '..' segments, with no path-component boundary check.

## 16. Deeply nested source aborts scan/verify with an uncatchable stack overflow (exit 134), in all 5 language families

**Severity:** medium · **Area:** analysis · **Location:** `src/analyzer/mod.rs:104`

**Reproduction.** I generated one production file per language holding `return ((((...1...))))` nested n deep (fixtures in <fixtures>/analysis/deepall/). Command: `codeproof scan deepall/<lang><n> --format json`. Results: js n=20000 exit=134, py n=12000 exit=134, rs n=20000 exit=134, java n=20000 exit=134, go n=50000 exit=134. stderr shows "thread 'main' has overflowed its stack / fatal runtime error: stack overflow, aborting". `codeproof verify deepall/py12000` also exits 134. That input is a single 24 KB lib.py. A JS test file with a 20000-deep array literal (deepjs/) aborts the same way.

**Root cause.** Every analyzer and dataflow walker recurses once per tree-sitter node: `walk`, `count_*_assertions`, `walk_body_for_prod_issues`, `eval_py_expr`, `collect_py_escaped`, `walk_public_symbols` and others. A stack overflow is not a panic, so the per-file `catch_unwind` at mod.rs:104 cannot contain it. The whole process aborts without writing a report or a verdict. Anyone who can add one file to a PR can stop the gate, and the long-lived `api` and `mcp` servers die on such a request.

**Fix.** Rewrite the hot walkers as iterative loops over an explicit stack, as `python_file_helpers` and `js_file_helpers` already are. Alternatively, run each file's analysis on a thread with a large stack (e.g. 256 MB via std::thread::Builder::stack_size) and also cap nesting depth: a file deeper than N levels becomes an `INCONCLUSIVE: file too deeply nested` result, never an abort. Add deepall-style fixtures to the regression suite.

**Verifier.** Re-ran the auditor's fixtures: `scan deepall/py12000` (one 24 KB lib.py), `deepall/js20000` and `deepall/rs20000` all exited 134 with "thread 'main' has overflowed its stack / fatal runtime error: stack overflow, aborting". catch_unwind cannot catch a stack overflow, so the whole process aborts and writes no report. I lowered severity to medium because the CLI gate fails closed (non-zero exit, never a PASS). It is still an easy DoS of CI and of the long-lived api/mcp servers. I did not exercise the server path myself.

## 17. Rust `cfg` detection is a substring test: #[cfg(not(test))] and #[cfg(feature = "latest")] modules are treated as test code, hiding todo!/unimplemented!/empty functions

**Severity:** medium · **Area:** analysis · **Location:** `src/analyzer/rust.rs:428`

**Reproduction.** Fixture rs2/src/lib.rs contains three modules, each with `todo!()`/`unimplemented!()` placeholders, under `#[cfg(feature = "fast")]`, `#[cfg(feature = "latest")]` and `#[cfg(not(test))]`. `codeproof scan rs2 --format json` returns only `src/lib.rs:4 placeholder_impl [compute]`, from the "fast" module. The "latest" and "not(test)" placeholders are not reported. In rs1, an empty `pub fn empty() {}` inside the `latest` module is not reported either.

**Root cause.** `has_cfg_test_attribute` returns `attr.contains("cfg") && attr.contains("test")`. That matches `not(test)`, which is production-only code, and any feature or identifier containing "test" (latest, contest, attestation). The same predicate is copied into src/dataflow/rust.rs:36 and src/discover.rs:159.

**Fix.** Parse the attribute: accept only `#[cfg(test)]`, or `#[cfg(all(test, ...))]` / `any(test, ...)` where `test` is a bare cfg predicate token. Treat `not(test)` as production. Share one helper across the analyzer, the dataflow pass and discover.

**Verifier.** Scanned rs2/src/lib.rs: only the todo!() in the cfg(feature="fast") module is reported. The todo!() under cfg(feature="latest") and the unimplemented!() under cfg(not(test)) are missed. grep confirms `attr.contains("cfg") && attr.contains("test")` at analyzer/rust.rs:431, dataflow/rust.rs:36 and discover.rs:159. I rated it medium because the triggering attributes are fairly uncommon, though when they occur CP001 is silently suppressed.

## 18. Asserting-helper lookup matches the callee's last segment, so `ReactDOM.render()` or `subprocess.run()` counts as an assertion and hides assertionless tests

**Severity:** medium · **Area:** analysis · **Location:** `src/dataflow/helpers.rs:115`

**Reproduction.** js3: test/helpers.js defines `function render(c){ ... expect(r).toBeDefined(); ... }`. test/m.test.js holds `test('no assertion at all', () => { ReactDOM.render(add(1, 2), null); })`. Scan reports `tests: 1` and no findings at all: no CP003, no CP012. py3: conftest.py defines `def run(cmd): ...; assert r.returncode == 0`. test_x.py calls only `add(1,2)` and `subprocess.run(["true"])`. No CP003 is emitted because the test is counted as asserting.

**Root cause.** `is_asserting_call` does `callee.rsplit(['.', ':']).next()` and looks up only the leaf name in the helper set. js_ts.rs `is_helper_call` explicitly allows any `member_expression`, and the Python analyzer passes the full function text. Any method on any object that shares a name with an asserting helper is credited as an assertion.

**Fix.** Match the full callee: a bare identifier, or `this.`/an imported module alias that resolves to the helper's defining file. Never credit `obj.method()` when obj is a different binding (ReactDOM, subprocess). Keep the import table used by dataflow to resolve qualified names.

**Verifier.** Reproduced with my own jsH and pyH fixtures. In jsH, test/helpers.js defines an asserting render(), and a test calling only ReactDOM.render(add(1,2), null) gets no CP003 while the baseline gets CP003. In pyH, conftest.py defines an asserting run(), and test_x calling add plus subprocess.run gets no CP003 (only CP012 on the calls). dataflow/helpers.rs is_asserting_call does `callee.rsplit(['.', ':']).next()` and looks up only that leaf name, which confirms the cause.

## 19. Python `assert not False` defeats every rule: no CP003, CP004, CP009 or CP012

**Severity:** medium · **Area:** analysis · **Location:** `src/dataflow/python.rs:437`

**Reproduction.** py2/tests/test_x.py contains `def test_x():\n    add(1, 2)\n    assert not False`. `codeproof scan py2 --format json` reports zero findings with `tests: 1`. The same body with `assert True` yields CP003+CP004, and with `assert 1` it yields CP009+CP012.

**Root cause.** tree-sitter-python's node kind for `not x` is `not_operator`. `eval_py_expr` lists only binary_operator, unary_operator, boolean_operator and similar kinds, so `not_operator` falls through to `ValueOrigin::Unknown`. Unknown sets `has_non_pure_assertion = true`, which suppresses CP009 and also the CP012 ignored-return finding. The analyzer's tautology check only recognises `True` and `x == x`. The same gap applies to `assert not None`, `assert not []` and similar.

**Fix.** Add "not_operator" (and "conditional_expression") to the pure-propagating arm of eval_py_expr. Extend the CP004 literal check to constant-folded literals: `not False`, non-empty string or number literals, `x is x`, and parenthesised `(x == x)`.

**Verifier.** In pyN/tests/test_x.py, test_not (add(1,2); assert not False) gets zero findings. Alongside it, assert True gets CP004 and CP012, and assert 1 gets CP009 and CP012. grep shows no not_operator arm in dataflow/python.rs (only unary_operator at line 438), which is consistent with the cited fall-through to Unknown.

## 20. Focused tests (it.only / test.only / describe.only / fit) are not flagged, though they silently stop every other test in the file from running

**Severity:** medium · **Area:** analysis · **Location:** `src/analyzer/js_ts.rs:167`

**Reproduction.** js2/test/m.test.js holds `it.only('focused', ...)` and `it('silently not run by jest', () => { expect(add(2, 2)).toBe(5); })`, a wrong assertion that Jest never runs. Scan reports `tests: 2` and no findings. `fit(...)` is not even counted as a test. In js1, `describe.only(...)` produces no CP002.

**Root cause.** `test.only`/`it.only` are mapped to `(true, false)`, meaning a normal test that is not skipped. There is no rule for focus modifiers, which under Jest, Mocha and Vitest exclude every non-focused sibling. The test runner then reports green while assertions that would fail never execute.

**Fix.** When any `.only`/`fit`/`fdescribe` appears in a file, emit CP002 (or a new focused-test rule) on every non-focused test in that file, and flag the `.only` itself. Treat such tests as skipped for traceability.

**Verifier.** In jsF, it.only('focused', ...) sits next to it('not run', () => expect(add(2,2)).toBe(5)). Scan reports tests=2 and findings=[], so the wrong assertion that Jest never runs passes silently. js_ts.rs:167 maps test.only/it.only to a normal non-skipped test, and fit is not counted at all. No doc promises focus detection, so this is a missing rule rather than a broken one, but it is a real gap in skipped-test detection.

## 21. CP004 tautology detection differs by language and assertion API, so equivalent self-comparisons pass silently

**Severity:** medium · **Area:** analysis · **Location:** `src/analyzer/python.rs:198`

**Reproduction.** Flagged as CP004: Python `assert x == x`, JS `expect(x).toBe(x)`, Rust `assert_eq!(x, x)`, Java `assertEquals(x, x)`, Go `assert.Equal(t, x, x)`. Not flagged (zero CP004): Python `self.assertEqual(x, x)` and `assert (x == x)` and `assert x is x` (py1); JS `assert.strictEqual(x, x)` (js1); Rust `assert!(x == x)` (rs1 self_eq); Java `assertEquals("same", x, x)` (jv msgTaut); Go `assert.False(t, false)`. In each case x comes from a production call, so CP009 does not catch it either.

**Root cause.** Each analyzer pattern-matches its own short list of spellings: Python strips only `assert`, JS checks only toBe/toEqual/toStrictEqual and `assert(true`, Rust checks only `assert!(true)` and `assert_eq`, and Java requires exactly two args. There is no shared normalised comparison model.

**Fix.** Normalise every equality-style assertion to (lhs, rhs, op) in one place: unittest assertEqual/assertIs/assertTrue, node assert.equal/strictEqual/deepEqual/ok, assert!(a == b), JUnit with a leading message arg, testify Equal/True/False. Apply a single `is_pure_repeat(lhs) && lhs == rhs` or constant-truth check. Add a cross-language CP004 table test.

**Verifier.** These self-comparisons are not flagged: JS assert.strictEqual(x,x) (while expect(x).toBe(x) is), Rust assert!(x == x) (while assert_eq!(x,x) is), Java assertEquals("same", x, x) (while the 2-arg form is), and Python `assert x is x` and `assert (x == x)`. I could not reproduce the Go assert.False(t,false) example as a full miss: it gets CP009 disconnected_assertion. The rest is confirmed.

## 22. False positives on sound tests: JS yoda asserts, Vitest's options-object signature, Go tests whose *testing.T is not named `t`

**Severity:** medium · **Area:** analysis · **Location:** `src/analyzer/js_ts.rs:433`

**Reproduction.** js1: `assert(true === (add(1, 2) === 3))` is reported as tautological_assertion and also as assertionless_test. `test('options object', { timeout: 100 }, () => { expect(add(1, 2)).toBe(3); })` is reported as assertionless_test. go1: `func TestNamedTT(tt *testing.T) { if Add(1,2) != 3 { tt.Errorf("bad") } }` is reported as assertionless_test, and `tt.Errorf` is reported as ignored_production_return.

**Root cause.** js_ts.rs:433 and ts.rs:1227 use the substring `assert(true`, which also matches `assert(true === ...)` and `assert(trueCount ...)`. The JS test callback is always taken from `named_args.get(1)`, so for `test(name, options, fn)` the options object is analysed and the real callback is skipped. go.rs:231 hard-codes the receiver as `t.Error|t.Errorf|t.Fatal...`, and the Go dataflow then treats an unknown receiver call as production code.

**Fix.** Treat an assert as tautological only when the whole argument is the literal `true`, via the AST. Take the last function-typed argument as the JS test body. In Go, read the name of the `*testing.T` / `testing.TB` parameter and match `<name>.Error*` / `<name>.Fatal*`.

**Verifier.** In jsT, `assert(true === (add(1,2) === 3))` is reported as both tautological_assertion and assertionless_test. `test('opts', {timeout:100}, () => { expect(add(1,2)).toBe(3); })` is reported as assertionless_test. In goT, `func TestNamedTT(tt *testing.T) { if Add(1,2)!=3 { tt.Errorf(...) } }` is reported as assertionless_test plus ignored_production_return. These are wrong verdicts on sound tests that would block a gate.

## 23. `discover --write` writes test names as patterns, but the matcher treats names containing '.' or '/' as file paths, so discovered MAPPED requirements verify as NotTested

**Severity:** medium · **Area:** analysis · **Location:** `src/matcher.rs:67`

**Reproduction.** In disc/, src/pricing.js exports applyDiscount, and test/pricing.test.js has tests 'applyDiscount gives 0.5 off half price' and 'applyDiscount handles 50/50 split'. `codeproof discover . --write` writes `tests = ["PRICING-01", "applyDiscount gives 0.5 off half price", "applyDiscount handles 50/50 split"]`. `codeproof verify .` then reports `PRICING-01 [NotTested] tests: 0 ... No tests matched this requirement`.

**Root cause.** `test_matches` treats any pattern with '/' or '.' as a path and calls `path_matches(&tc.file, pat)`. A pattern containing '*' or '?' is treated as a glob. discover.rs render_discovered_toml emits raw test names, which in JS and Python routinely contain '.', '/', '*' or '?'. The generated config therefore contradicts discover's own MAPPED output.

**Fix.** Have discover emit unambiguous entries, e.g. `file::name`, or a separate `test_names = [...]` field matched by exact name. Alternatively, have `test_matches` try an exact-name match before path or glob interpretation.

**Verifier.** In a copy of the disc fixture, `discover . --write` wrote tests = ["PRICING-01", "applyDiscount gives 0.5 off half price", "applyDiscount handles 50/50 split"]. `verify .` then reported PRICING-01 [NotTested], tests: 0, "No tests matched". matcher.rs routes any pattern containing '/' or '.' to path_matches(&tc.file, ...). This fails safe (the gate blocks) but contradicts discover's own output.

## 24. check-proof says the source tree is fresh and accepts a stale PASS after test inputs change (non-source files are not hashed)

**Severity:** medium · **Area:** outputs · **Location:** `src/artifact.rs:393`

**Reproduction.** Repro in <fixtures>/outputs/fresh: the test is `assert_eq!(add(2,3), include_str!("../expected.txt").parse())` with expected.txt=5. `verify .` gives PASS, exit 0, and writes .codeproof/report.json. Then `echo 6 > expected.txt`.
`codeproof check-proof . --require-verdict pass` prints "Source Tree Fresh: YES", "Config Fresh: YES", "Dependencies Fresh: YES", exit 0.
Re-running `verify . --no-artifact` gives "Verdict: FAIL", "Test Suite: FAIL (exit 101)", R-1 [Failed], exit 1.

**Root cause.** source_tree_fresh compares compute_source_tree_hash(files), which covers only scanned files in supported languages. The dependency digest (artifact.rs:68-96) covers a fixed list of 14 manifest names at the root only. Test data and fixtures, include_str!/open() inputs, .cargo/config.toml, pytest.ini/tox.ini, jest config JSON, nested workspace Cargo.toml/package.json, .env and similar files are all outside both digests. The mutation cache key (ARTIFACT_SPEC line 30) uses the same hashes, so cached mutant outcomes are also reused after such changes. README line 186/221 describes check-proof as verifying 'freshness', and the CLI prints 'Source Tree Fresh: YES' without saying how narrow that is.

**Fix.** Hash every git-tracked file (git ls-files plus untracked, non-ignored files) for the freshness digest, or at least all files under the root except configured excludes. Keep the source-only hash as a separate field. Label the check output by what it covers ("scanned sources unchanged"), and document in check-proof output and README that non-source inputs are not covered until this is fixed.

**Verifier.** Reproduced in verify-outputs/fresh. A Rust crate's test uses include_str!("../expected.txt"). `verify .` gives PASS. After changing expected.txt from 5 to 6, `check-proof . --require-verdict pass` prints Source/Config/Dependencies Fresh: YES and exits 0, but `verify . --no-artifact` now gives FAIL (exit 101). In artifact.rs, compute_source_tree_hash hashes only the scanned source files, and compute_dependency_digest reads only 14 fixed root manifest names.

## 25. compare reports NO REGRESSIONS when a Verified requirement is deleted from the current report

**Severity:** medium · **Area:** outputs · **Location:** `src/compare.rs:82`

**Reproduction.** Repro in <fixtures>/outputs/cmp: the baseline verify has R-1 and R-2 both verified, PASS, trust 100. Delete the R-2 [[requirements]] block from codeproof.toml and re-verify (PASS, trust 100).
`codeproof compare base.json cur.json` prints "NO REGRESSIONS", Trust Score Delta +0, exit 0.

**Root cause.** The regression loop iterates only `for req in &current.requirements` and looks each one up in base_reqs. A baseline requirement that is missing from the current report is never visited, so it is neither regressed nor invalidated. has_regressions also never looks at the verdicts (baseline.verdict vs current.verdict) or at requirement count. A PR can drop a failing or critical requirement from codeproof.toml and pass `compare` as the regression gate.

**Fix.** Iterate the union of requirement ids. Report baseline-only ids as `removed_requirements` and count them as a regression, unless an explicit allow-list or signed approval covers them. Also flag a verdict downgrade (PASS->INCONCLUSIVE/FAIL) and a config_digest change in the diff.

**Verifier.** Reproduced. The baseline has R-1 and R-2, both verified, verdict pass. After removing R-2 from codeproof.toml, the current report has only R-1 verified. `compare base.json cur.json` prints 'NO REGRESSIONS', Trust Score Delta +0, exit 0. In compare.rs the loop iterates only current.requirements, and has_regressions never considers baseline-only ids.

## 26. Bench reports 100% precision/recall/F1 when there is nothing to measure, contradicting the changelog's 'n/a instead of 100%'

**Severity:** medium · **Area:** outputs · **Location:** `src/bench.rs:387`

**Reproduction.** `echo '[]' > empty.json; codeproof bench --suite heldout --corpus empty.json` prints "TP: 0 FP: 0 TN: 0 FN: 0 / Precision: 100.00% (95% CI [0.00%, 100.00%]) / Recall: 100.00% / F1: 100.00%", exit 0. JSON: "precision": 1.0, "recall": 1.0, "f1": 1.0.
A held-out corpus with only one clean case (clean_only.json) also gives Precision 100% and Recall 100% with 0 defective cases.
In JSON, per_rule entries with expected=0 (e.g. CP010, CP011, CP014) carry precision 1.0 and recall 1.0. Only the terminal table masks these as n/a. CHANGELOG line 417 says bench shows "n/a instead of 100% for rules with no cases".

**Root cause.** `fn ratio(num, den)` returns 1.0 when den == 0, and f1 is derived from those values. The renderers guard the per-rule cells with ratio_pct (n/a) but print the headline precision, recall and F1 unconditionally, and JSON consumers get 1.0. bench always exits 0. A downstream consumer of the JSON (e.g. a pack or gate reading precision) sees a perfect score from an empty or one-sided corpus.

**Fix.** Represent undefined ratios as None/null (Option<f64>) and print n/a. Refuse, or exit non-zero, for a heldout/all corpus with zero defective or zero clean cases. Add a test with an empty corpus.

**Verifier.** Reproduced: `bench --suite heldout --corpus empty.json` (empty corpus []) prints Precision/Recall/F1 100.00%, and its JSON has precision 1.0, recall 1.0, f1 1.0, also 1.0 for every per-rule entry. Exit 0. bench.rs:387 ratio() returns 1.0 when den==0. CHANGELOG line 417 promises 'n/a instead of 100% for rules with no cases'. Only the terminal per-rule table shows n/a.

## 27. Bench never counts wrong-rule detections on defective cases, so per-rule false positives are invisible and precision is overstated

**Severity:** medium · **Area:** outputs · **Location:** `src/bench.rs:241`

**Reproduction.** Held-out corpus <fixtures>/outputs/mixed.json: case d1 expects CP001, and its source also makes CP006 (mock_gateway) and CP007 (hardcoded key) fire. `codeproof scan` on the same source reports placeholder_impl, hardcoded_secret and mocked_production. Bench JSON: tp=1 fp=0 precision=1.0. per_rule CP006 and CP007 have tp=0 fp=0 (precision 1.0), and misclassified=[]. The same CP006 firing on a clean case would be counted as an FP.

**Root cause.** In evaluate_cases, the `Some(expected)` branch only checks `observed_kinds.contains(&expected)`. Every other kind observed on a defective case is dropped, and rule_stats FP is incremented only in the `None` (clean) branch. Per-rule precision therefore measures only firings on clean controls, and over-firing detectors are rewarded on defective fixtures. With 'all' at 71/71 TP and 0 FP, the headline Precision 100% (CI [94.87%,100%]) is a case-level detection rate, not rule precision.

**Fix.** Score per (case, rule). On a defective case, count each observed kind other than the expected one as an FP for that rule (or allow a case to list several expected kinds), and list them in `misclassified`. Document that headline precision is case-level.

**Verifier.** Traced evaluate_cases in bench.rs (lines 241-290). In the Some(expected) branch only observed_kinds.contains(&expected) is checked, and every other observed kind is dropped. Per-rule FP is incremented only in the None (clean-case) branch. Per-rule precision therefore ignores over-firing on defective fixtures. I did not re-run the mixed.json corpus, but the code path is clear.

## 28. Terminal output passes OSC escape sequences from scanned source through even with --color never (terminal injection from untrusted code)

**Severity:** medium · **Area:** outputs · **Location:** `src/term.rs:66`

**Reproduction.** Fixture <fixtures>/outputs/esc/src/lib.rs contains `todo!("\x1b]0;PWNED-TITLE\x07\x1b]52;c;ZWNobyBwd25lZA==\x07\x1b[2J")`. `codeproof scan <dir> --color never | od -c` shows the raw `033 ] 0 ; P W N E D - T I T L E \a` and `033 ] 5 2 ; c ; ...` bytes in the snippet line. Only the CSI `ESC[2J` was removed. OSC 0 sets the window title, OSC 52 writes the user's clipboard, and OSC 8 can forge hyperlinks.

**Root cause.** render_findings_terminal (report.rs:271-281) and render_terminal interpolate f.file, f.message and f.snippet (all attacker-controlled when scanning a PR) without sanitising them. term::paint/strip_ansi only strips `ESC [ ... final` CSI sequences. Other C0/C1 controls (ESC ], ESC P, BEL, \r, 0x9b) are kept, and with colour enabled nothing is stripped at all.

**Fix.** Sanitise untrusted fields before styling them: replace control characters (U+0000-U+001F except \t, U+007F, U+0080-U+009F) with a visible escape such as \x1b, independently of the colour policy. Strip_ansi should be applied only to CodeProof's own styling, not relied on as a filter.

**Verifier.** Reproduced in verify-outputs/esc: todo!() whose string contains ESC]0;PWNED BEL and ESC]52;c;... BEL. `scan esc --color never | od -c` shows the raw 033 ] 0 ; ... \a and 033 ] 5 2 ; c ; ... \a bytes in the snippet line. That is terminal injection from scanned code.

## 29. SARIF locations are relative to the scan path, not the repository, and are not URI-encoded, so Code Scanning cannot place results

**Severity:** medium · **Area:** outputs · **Location:** `src/sarif.rs:65`

**Reproduction.** `codeproof scan fixtures/demo-auth --format sarif` gives uris ['src/booking.rs','src/session.rs','src/tenant.rs'] (the repo paths are fixtures/demo-auth/src/...). There is no uriBaseId or originalUriBaseIds in the run. action.yml uploads this SARIF for any `path` input, and ci.yml's action job runs it on path: fixtures/demo-auth.
A file named `src/my dir/a#b%20.rs` is emitted as `{"uri": "src/my dir/a#b%20.rs"}` (<fixtures>/outputs/sarifuri). Read as a URI, `#` starts a fragment and `%20` decodes to a space, so it points at a different file.

**Root cause.** render_sarif_findings puts `f.file` (root-relative, raw string) into artifactLocation.uri with no base and no percent-encoding. SARIF 2.1.0 §3.4.3 requires `uri` to be a valid URI reference.

**Fix.** Emit paths relative to the git toplevel (prefix with the project's show-prefix), or set uriBaseId "%SRCROOT%" with originalUriBaseIds pointing at the scan root. Percent-encode path segments (RFC 3986). Add a SARIF test with a subdirectory path and special characters.

**Verifier.** Reproduced: `scan fixtures/demo-auth --format sarif` emits uris src/booking.rs, src/session.rs and src/tenant.rs with no uriBaseId. A file 'src/my dir/a#b%20.rs' is emitted raw as its uri. sarif.rs puts f.file straight into artifactLocation.uri. action.yml:86 writes this SARIF for any user `path`, for upload to code scanning.

## 30. Mutation sandbox recreates relative symlinks that climb to / and come back to the original tree, so mutants are written into the user's real source files and are left there if codeproof is interrupted

**Severity:** medium · **Area:** surfaces · **Location:** `src/mutation/mod.rs:651`

**Reproduction.** Repro dir: <fixtures>/surfaces/symlink3/root. It contains real.py (`return a + b`) and `alias.py -> ../../../../../../../../../../../..<abs root>/real.py` (readlink -f resolves inside the root, and the link is relative). test_command is `sleep 3; python3 ... && echo '1 passed'`. While `codeproof mutate . --no-cache --jobs 1` was running, the ORIGINAL real.py changed at t=4s to `return a - b`. After the codeproof process was killed, the original still read `return a - b`, and `sha256sum -c` reported FAILED. The user's repository was left mutated.

**Root cause.** copy_contained_symlink checks only that the link resolves inside the root in the ORIGINAL tree and that the link text is relative. A relative link with enough `..` segments to reach `/`, followed by the absolute root path, still points at the original tree when it is recreated under /tmp/.../repo-N. In addition, collect_source_files uses `path.is_file()`, which follows symlinks, so alias.py is scanned as a source file and chosen as a mutation target. run_worker_bucket then does `fs::write(&target_file, &mutated_bytes)` (line 447), which follows the link into the original file. Restore happens only at line 503, so a Ctrl-C, kill, timeout of the outer process, or an early `?` return from run_command_with_policy leaves the mutant in place. This contradicts docs/THREAT_MODEL.md: 'symlinks are never dereferenced; links that resolve outside the project are dropped.'

**Fix.** In the sandbox, canonicalize each recreated link relative to the sandbox root, not the source root, and drop it if it resolves outside the sandbox. Simpler: copy in-root symlink targets as regular files. Never pick symlinks as mutation targets (use entry.file_type().is_file() in collect_source_files, or skip entries where symlink_metadata is a symlink). Before writing a mutant, open the target with O_NOFOLLOW, or check that its canonical path starts with the sandbox root.

**Verifier.** Repro in verify-surfaces/symlink3/root: alias.py -> ../ x14 + <abs root>/real.py. During `mutate --no-cache --jobs 1`, the original real.py changed to `return a - b` at t=5s. After SIGTERM it stayed mutated and sha256sum -c reported FAILED. copy_contained_symlink (mod.rs:651-672) checks only containment in the source tree and that the link text is relative, and run_worker_bucket fs::write (mod.rs:447) follows the link. This contradicts THREAT_MODEL.md:41. I lowered it from high because it needs a contrived symlink, plus an interruption for the change to persist.

## 31. Test-command timeout is not enforced once the shell exits: a backgrounded child holding stdout blocks codeproof indefinitely, and the run is reported as not timed out and PASS

**Severity:** medium · **Area:** surfaces · **Location:** `src/runner.rs:136`

**Reproduction.** Repro dir: <fixtures>/surfaces/bg. test_command = "sleep 200 >/dev/null 2>&1 & (sleep 200 &) ; echo 'test result: ok. 1 passed; 0 failed'". The policy timeout is 180s. `time codeproof verify . --no-artifact --format json` took real 3m20.034s. The report says test_run.timed_out False, duration_ms 200004, exit_code 0, verdict pass. With a daemonised infinite loop instead of `sleep 200`, verify, mutate, CLI contracts and the API/MCP servers would hang forever.

**Root cause.** run_command_with_policy waits on the direct `sh` child with wait_timeout. When the shell exits in time it returns Some(status) and never kills the process group (the kill only happens in the None branch). It then calls stdout_handle.join() and stderr_handle.join(). The reader threads block until EOF, which never comes while any descendant still holds the pipe write end. No deadline covers the join phase, and descendants leak after a successful run.

**Fix.** After the child exits, always SIGKILL the process group (-pgid). Bound the reader joins by the remaining timeout, for example by setting the pipes non-blocking, using a deadline loop, or dropping the readers after a grace period. If the deadline is hit, mark the run timed_out (not passed).

**Verifier.** Repro in verify-surfaces/bg: test_command "(sleep 195 &) ; echo 'test result: ok. 1 passed; 0 failed'" with the 180s policy timeout. verify took 3m15s, and test_run was timed_out False, duration_ms 195003, exit_code 0, passed True. The verdict was inconclusive only because no requirements were set. runner.rs:115-137 kills the process group only in the None (timeout) branch, then joins the reader threads with no deadline.

## 32. HTTP API: one slow client blocks the single-threaded server indefinitely; the documented 30-second cut-off is per read(), not per request

**Severity:** medium · **Area:** surfaces · **Location:** `src/api_http.rs:345`

**Reproduction.** Repro: <fixtures>/surfaces/http/slow.py against `codeproof api --listen 127.0.0.1:18787`. One client drips the request line at 1 byte every 2s. A second, well-formed `GET /v1/version` with `Host: 127.0.0.1` sent 1s later got no response at all: 'victim timed out after 70.1s'. The server was killed afterwards.

**Root cause.** handle_connection sets SO_RCVTIMEO to 30s, which bounds each individual read, not the whole request. read_request accepts up to 16 KiB of headers plus a 1 MiB body, and serve() handles connections strictly one at a time. A client sending one byte every <30s can hold the only worker for days. The module doc says 'a slow client is cut off after 30 seconds. Connections are handled one at a time.'

**Fix.** Enforce an absolute deadline per request: record Instant::now() at accept and, before each read, reduce the read timeout to the remaining budget, or abort once it is exceeded. Consider a small worker pool or per-connection thread with a cap, so long verify calls and slow clients cannot starve /v1/version or gate requests.

**Verifier.** Repro in verify-surfaces/http/slow.py against `api --listen 127.0.0.1:18799`. One client dripped 1 byte every 2s, and a concurrent well-formed GET /v1/version got no response within 45s. api_http.rs:345 sets only a per-read SO_RCVTIMEO (IO_TIMEOUT, 30s), and serve() handles connections serially. The module doc at lines 27-28 claims a slow client is cut off after 30 seconds. The server binds to loopback by default, which limits exposure.

## 33. Scan/verify follow symlinked files out of the MCP allow_root / HTTP --root, contradicting the 'symlinks cannot escape' guarantee

**Severity:** medium · **Area:** surfaces · **Location:** `src/analyzer/mod.rs:58`

**Reproduction.** Repro dir: <fixtures>/surfaces/symlink. root/leak.py and root/creds.py are symlinks to files in ../outside/ (one is an AWS-style credentials file). `codeproof mcp --allow-root <root>` with tools/call scan_integrity returns files_scanned 3, including function snippets from the outside file ('def f():', 'def test_x():' at their line numbers) and a `hardcoded_secret` finding in creds.py at line 2. That is a secret-presence oracle on a file outside the root. In the same session, check_dataflow on leak.py correctly returns 'Access denied: `leak.py` resolves outside allowed workspace root'. Outside files also feed findings, verdicts and source_tree_hash.

**Root cause.** collect_source_files filters with `path.is_file()`, which dereferences symlinks, then calls fs::read_to_string(path). It never canonicalizes or checks that the target stays under root. resolve_allowed_path/confine validate only the top-level request path, not the files the walker reaches. The language is chosen from the link's extension, so any target file can be parsed by naming the link *.py.

**Fix.** Use entry.file_type() (which does not follow links) and skip symlinks, or canonicalize each candidate and require it to start with the canonical root before reading. Apply the same rule in discover_requirements and any other walker reachable from MCP/HTTP.

**Verifier.** Repro in verify-surfaces/symlink: root/leak.py -> ../outside/secret.py. `mcp --allow-root root` tools/call scan_integrity returned files_scanned 3, with findings for leak.py that carry snippets from the outside file ('def f():', 'def test_x():'). I did not reproduce the hardcoded_secret finding with my creds fixture, but outside content is read and reported. analyzer/mod.rs:58 uses path.is_file(), which follows links, and does no containment check. THREAT_MODEL.md:28 claims symlink escapes are rejected.

## 34. codeproof.toml silently accepts unknown or misspelled keys and sections; quality gates disappear and `doctor` reports 'Valid configuration'

**Severity:** medium · **Area:** surfaces · **Location:** `src/config.rs:10`

**Reproduction.** Repro dir: <fixtures>/surfaces/config. With `[thresholds] min_mutation_score = 80.0` the mutated project fails with threshold_failures ['Conclusive mutation score 0.0% is below minimum threshold 80.0%', ...]. With `min_mutation_scor = 80.0`, or a `[threshold]` section, or `tset_command`, the threshold disappears: threshold_failures does not include the mutation gate, and mutation score is 0.0. No warning is printed. `codeproof doctor .` prints '✓ codeproof.toml  Valid configuration (0 requirement(s))'.

**Root cause.** CodeProofConfig, ProjectConfig, ThresholdConfig, RequirementSpec, RequirementEvidencePolicy, ContractGlobalConfig and ContractSpec derive Deserialize without #[serde(deny_unknown_fields)]. Every field has a default, so a typo deserialises to 'no gate'. The policy Rule struct already uses deny_unknown_fields; the repo config does not.

**Fix.** Add #[serde(deny_unknown_fields)] to all config structs, or collect unknown keys via serde_ignored and fail (or at least warn in verify and doctor). Make doctor report unknown keys as errors.

**Verifier.** Repro in verify-surfaces/config. `verify --mutate` with min_mutation_score=80 gave verdict fail with 'Conclusive mutation score 0.0% is below minimum threshold 80.0%'. With min_mutation_scor=80 it gave verdict pass, empty threshold_failures and exit 0. doctor still printed 'Valid configuration'. The config.rs structs have no deny_unknown_fields.

## 35. Release policy `[protect]` and `[policy]` tables silently ignore misspelled keys; a typo removes protected-path enforcement

**Severity:** medium · **Area:** surfaces · **Location:** `src/accept/policy.rs:95`

**Reproduction.** Same gate repro (<fixtures>/surfaces/gate). With `[protect] paths = ["policy/**"]`, a change to policy/override.toml gives exit 1, block. After changing only `paths` to `path`: gate_rc_typo=0, outcome accept, protection {'outcome':'satisfied','changed_paths_checked':True}. No error or warning is shown, and the decision record claims the protected-path check was satisfied.

**Root cause.** Protect, Policy and PolicyMeta lack #[serde(deny_unknown_fields)] (only Rule has it), and Protect.paths defaults to empty. Policy::validate does not flag unknown tables or keys.

**Fix.** Add #[serde(deny_unknown_fields)] to Policy, PolicyMeta and Protect. Have Policy::validate reject unknown top-level tables.

**Verifier.** Repro in verify-surfaces/gate: changing `paths` to `path` in [protect], with policy/override.toml changed, gave rc 0 and accept with protection satisfied, against rc 1 and block with the correct key. In policy.rs only Rule (line 53) has deny_unknown_fields; Protect (95), Policy (101) and PolicyMeta (29) do not.

## 36. SQLite contracts deadlock and report a timeout whenever the query output exceeds the pipe buffer (about 64 KiB)

**Severity:** medium · **Area:** surfaces · **Location:** `src/contracts/sqlite.rs:98`

**Reproduction.** Repro dir: <fixtures>/surfaces/sqlite. app.db holds 5000 rows of 50 characters. `codeproof verify . --skip-tests --run-contracts --no-artifact --format json` gives: big error 'SQLite query timed out after 3000 ms' (wall time 3.03s), while the same query with `limit 10` passes in milliseconds. sqlite3 itself returns the full result instantly.

**Root cause.** The adapter spawns sqlite3 with stdout/stderr piped, then calls child.wait_timeout() BEFORE reading the pipes. Only after the child exits does it call wait_with_output(). Once the output fills the OS pipe buffer, sqlite3 blocks on write, never exits, and every large-result contract is classified as an Error (timeout) regardless of correctness.

**Fix.** Drain stdout and stderr concurrently, using reader threads (as runner::read_bounded does) or wait_with_output in a thread with a deadline, and apply a byte cap. Only then apply the timeout to the process.

**Verifier.** Re-ran the fixture in verify-surfaces/sqlite: 'select x from t' over 5000 rows reported 'SQLite query timed out after 3000 ms' (real 3.03s), while the limit 10 query passed. sqlite.rs:98-123 calls wait_timeout before reading the piped stdout and stderr. The failure is a false Error, not a false pass.

## 37. --diff scoping silently drops changed files with non-ASCII or special-character names from diff-scoped mutation testing

**Severity:** medium · **Area:** surfaces · **Location:** `src/git_diff.rs:69`

**Reproduction.** Repro dir: <fixtures>/surfaces/gitdiff. Both `calc_é.py` and `plain.py` were changed after the base commit. `git diff -U0 HEAD` emits `+++ "b/calc_\303\251.py"` and `+++ b/plain.py`. `codeproof mutate . --diff HEAD --format json` reports eligible_candidates 1, with the only mutant in plain.py. The changed calc_é.py gets zero mutants and no warning is given.

**Root cause.** parse_unified_diff strips only a literal `b/` prefix. Git C-quotes such paths (core.quotePath defaults to true), so the key becomes `"b/calc_\303\251.py"`, which never equals the scanned rel_path. touches_file() is then false. The same DiffScope also filters `scan --diff` findings (main.rs:600), so findings in such files are dropped too.

**Fix.** Pass `-c core.quotePath=false` (globally in hardened_git BASE_OVERRIDES) or use `--name-only -z` together with hunk parsing. Unquote C-style quoted paths when parsing `+++` lines. When a `+++` line cannot be mapped to a scanned file, surface it as an inconclusive limitation rather than dropping it.

**Verifier.** Repro in verify-surfaces/gitdiff: both calc_é.py and plain.py were changed, and git emitted `+++ "b/calc_\303\251.py"`. `mutate --diff HEAD` gave eligible_candidates 1, with mutants in plain.py only and no warning. A control run without --diff mutated both files (eligible 4). The file is silently left out of diff-scoped evidence.

## 38. `isolated` exec mode bind-mounts the ORIGINAL repository read-write (including .git), so 'sandboxed' untrusted test code can plant host-executed hooks or rewrite sources

**Severity:** medium · **Area:** surfaces · **Location:** `src/exec.rs:146`

**Reproduction.** Traced code path (Docker daemon not available here). verifier::run_baseline_tests (verifier.rs:559) calls run_command_with_policy(cmd, root, ...) with the real project root. For Isolated mode, build_run_args adds `-v {working_dir}:{workdir_mount}` with no `:ro` option, and container_cleanup only handles the container itself. The process inside the container runs as the host uid (default_container_user) and can therefore write /workspace/.git/hooks/pre-commit, Makefile, source files or .codeproof/ on the host. The user's next `git commit` or build then runs attacker code outside the container. docs/THREAT_MODEL.md:42 tells users to 'use `isolated` for untrusted code', and ISOLATED_EXECUTION.md lists only rootfs read-only, not workspace read-only.

**Root cause.** Isolation protects the container rootfs and network but not the host workspace. Baseline tests and coverage commands run directly against the live tree with RW access (mutation uses a temp copy, but baseline/coverage do not).

**Fix.** In Isolated mode, run baseline and coverage against a temp copy of the workspace (as mutation does), or mount the workspace `:ro` plus a tmpfs overlay for build outputs. At minimum, mount .git read-only or exclude it. Document the residual risk explicitly.

**Verifier.** Traced the code; no Docker daemon was available to reproduce. exec.rs:145-146 adds `-v {working_dir}:{workdir_mount}` with no :ro. verifier.rs:558 run_baseline_tests passes the real project root to run_command_with_policy, so container code can write .git/hooks and source files on the host as the host uid. The writable workspace is documented (ISOLATED_EXECUTION.md:13-14), but THREAT_MODEL.md:42 recommends isolated mode for untrusted code without naming this host-persistence residual risk.

## 39. Calls that assert nothing are counted as assertions: Go `assert.New(t)` and unawaited Jest `.resolves`/`.rejects`

**Severity:** low · **Area:** analysis · **Location:** `src/analyzer/go.rs:235`

**Reproduction.** go1 TestNewOnly: `a := assert.New(t); _ = a; Add(1, 2)` gets no CP003; only CP012 fires. js1: `test('unawaited resolves', () => { expect(fetchVal()).resolves.toBe(999); })` gets no findings at all, though fetchVal resolves to 3. Without await or return, Jest finishes the test before the promise settles.

**Root cause.** go.rs counts every call whose text starts with `assert.` or `require.`, including the constructor `New`. js_ts.rs counts any `expect(` chain as an assertion, without checking whether a `.resolves`/`.rejects` chain is awaited or returned.

**Fix.** Exclude assert.New/require.New, and count calls on the object they return (`a.Equal`). For JS, count `.resolves`/`.rejects` chains only when they are under `await`/`return`, or the callback returns the promise. Otherwise emit CP003 or a dedicated unawaited-assertion finding.

**Verifier.** In goT, TestNewOnly (a := assert.New(t); _ = a; Add(1,2)) gets no CP003, only ignored_production_return. In jsT, test('unawaited', () => { expect(fetchVal()).resolves.toBe(999); }) gets zero findings, even though fetchVal resolves to 3 and the promise is never awaited.

## 40. Bench suites have no fixtures for any of the defect classes above, yet report 100% precision/recall; CP003 has n=0 in the dev suite

**Severity:** low · **Area:** analysis · **Location:** `src/analyzer/mod.rs:1`

**Reproduction.** `codeproof bench --suite dev` reports TP 41, FP 0, FN 0, with Precision and Recall at 100%. Its per-rule table shows `CP003 Assertionless Test 0 0 0 0 n/a`, and CP001, CP002, CP004, CP005 and CP007 each at n=1. `--suite regression` has CP003 at n=3 and CP009, CP012 and CP015 at n=0. No fixture covers parameterised tests, focused tests, Java file names ending in it/test, Rust cfg(not(test)) or feature cfgs, negated literals, deep nesting, or helper-name collisions. Every one of these reproduces above.

**Root cause.** The fixtures are author-written conformance cases for the spellings each rule already handles. The scope note is honest, but the 100% headline numbers hide systematic coverage gaps in the test-declaration and file-classification layers.

**Fix.** Add adversarial fixtures per language for each finding in this report, as FN or FP cases, to the regression suite. Report per-language and per-rule n next to each percentage, and suppress the headline percentage when any rule has n<5.

**Verifier.** `bench --suite dev` reports TP 41, FP 0, FN 0 and 100%/100%, with CP003 at n=0 and CP001 at n=1. `--suite regression` has CP003 at n=3 and CP009, CP012 and CP015 at n=0, as claimed. However, the output already prints 95% confidence intervals (e.g. [91.43%, 100%]) and per-rule n, so the numbers are not presented as proof and "hiding" overstates it. The real issue is missing coverage of the defect classes above; it is not a wrong output.

## 41. README says `scan` exits 1 on integrity issues, but Medium findings (swallowed errors, weak oracles, ignored returns) exit 0 and the Action reports PASS

**Severity:** low · **Area:** outputs · **Location:** `README.md:221`

**Reproduction.** Fixture <fixtures>/outputs/scanexit2: `pub fn f(r: Result<(),()>) { match r { Ok(())=>{}, Err(_)=>{} } }` gives `[MEDIUM] Swallowed Error` (SARIF level warning), exit=0. The weak-oracle fixture (<fixtures>/outputs/weak) gives `[MEDIUM] Weak Oracle`, exit=0. In action.yml scan mode, `code -eq 0` -> verdict=PASS. README line 221: "`scan` exits `1` when it finds integrity issues".

**Root cause.** main.rs:631-638 sets has_blocker only for Critical/High severities. CP005, CP012 (Go/Java/Python data-flow) and CP015 are emitted as Medium, so they never affect the exit code or the Action verdict.

**Fix.** Either document precisely ('exits 1 on Critical/High findings; Medium/Low are reported only') and make the Action verdict say PASS-with-warnings, or add `--fail-on <severity>` to scan and the Action, defaulting to the documented behaviour.

**Verifier.** Reproduced: a swallowed Err(_) arm gives '[MEDIUM] Swallowed Error' and exit=0. README line 221 says '`scan` exits `1` when it finds integrity issues'. The mismatch is between the docs and the code; it does not cause a wrong verdict on blockers.

## 42. Corpus CI job only fails when finding counts rise: a scanner that silently stops parsing (files/tests/findings drop to 0) passes

**Severity:** low · **Area:** outputs · **Location:** `scripts/corpus.sh:75`

**Reproduction.** Traced: the Python block computes `rises` only via `if c > b` per rule over `current` repos. The `files` and `tests` counts are printed but never compared. Repos present in baseline.json but absent from `current` are never iterated. A regression that makes language detection or parsing drop gson from 271 files and 12 findings to 0 files and 0 findings produces no rise, so the job prints the table and exits 0. The header comment claims it guards 'crashes or rising finding counts', but the job is described in ci.yml as the real-repository regression check.

**Root cause.** The baseline comparison is one-sided (it only catches false-positive growth). Recall regressions and coverage collapse (files_scanned/test_cases_found) are not checked.

**Fix.** Also fail when files or tests drop, or when a rule's count drops by more than a tolerance, unless --update is passed. Fail when a baseline repo is missing from the current results.

**Verifier.** Read scripts/corpus.sh lines 60-95. rises is appended only when c > b per rule over current repos. files and tests are printed but never compared, and baseline repos missing from current are never iterated. A coverage collapse therefore exits 0.

## 43. Rule range in CLI help and README omits CP015; bench prints the authors'-fixtures scope note for external held-out corpora

**Severity:** low · **Area:** outputs · **Location:** `src/main.rs:380`

**Reproduction.** `codeproof --help` / explain doc comment: "Explain a CodeProof rule (`CP001`..`CP014`, `CP101`, or `all`)", but `codeproof explain CP015` works (Weak Oracle) and `explain all` lists 16 rules. README badge (line 7) and feature list (line 98) say CP001-CP014, while the README table at line 172 lists CP015. `bench --suite heldout --corpus <user file>` prints "Scope: conformance on fixtures written by the CodeProof authors" even though the cases come from the user's file.

**Root cause.** Docs and help text were not updated when CP015 was added. BENCH_SCOPE_NOTE is a constant printed for every suite.

**Fix.** Update the help text and README to CP001-CP015. Choose the scope note by suite (regression/dev = authors' conformance fixtures; heldout = external corpus, report its provenance).

**Verifier.** main.rs:380 doc comment says 'CP001..CP014, CP101, or all'. README line 7 badge and line 98 say CP001-CP014, while README line 172 lists CP015. `bench --suite heldout --corpus empty.json` printed 'Scope: conformance on fixtures written by the CodeProof authors' for a user file. This is a documentation and labelling issue only.
