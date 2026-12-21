# 1.0.0-rc.1 audit closure

Before 1.0 is frozen, an adversarial audit is run over the release candidate's
source. Every confirmed high-severity finding is fixed with a regression test.
Every confirmed medium finding is fixed or listed here as a documented
limitation. This page records what was found, what was confirmed, and what
was done about each finding.

This is an internal audit: the auditors and verifiers are agents run by the
project, not an external review. External review and the two-week soak of
rc.1 have not started (see [SCALING_ROADMAP.md](SCALING_ROADMAP.md)).

## Method

- **Snapshot.** The audit read `main` at 0.39.0 (`aa1ffae`) and ran the 0.39.0
  release binary.
- **Find.** Four auditors worked independently, one per area:
  - execution surfaces (E): git, test runners, coverage, the HTTP API;
  - the acceptance layer (A): gate, remediation, packs, protect, the Intelligence OS export, the audit log;
  - outputs (O): terminal, Markdown, HTML, SARIF, the GitHub Action, docs;
  - static analysis (S): the test-integrity rules across seven languages.

  Each auditor had to reproduce every finding with a command or a fixture.
- **Verify.** One verifier per area re-ran each reproduction without the
  auditor's reasoning. The verifier could confirm a finding, change its
  severity, or refute it. The severities below are the verifier's.
- **Close.** Each confirmed finding was fixed with a regression test tagged
  `@req(CP-69)`, or listed below as a limitation. Each regression test fails
  on 0.39.0 and passes on rc.1, and where the test could pass vacuously it
  carries a positive control.

## Findings

The status column means:

- **Fixed**: fixed, with the test that reproduces the finding.
- **Limitation**: not fixed in rc.1, and documented where a user will see it.
- **Refuted**: the verifier could not reproduce it as a defect.

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high | A git filter driver whose name contains `=` escaped the `-c filter.<name>.clean=` override: `-c` splits at the first `=`, so the override set another key and the driver ran during `verify`. | Fixed: overrides go through `GIT_CONFIG_COUNT`/`GIT_CONFIG_KEY_n`, which take the name verbatim. Driver names are read NUL-separated. `tests/v100_audit_tests.rs::a_filter_driver_named_with_an_equals_sign_cannot_run` |
| E2 | medium | A V8 coverage document written by the code under test named `file://../../etc/passwd`, and CodeProof read that file to map offsets to lines. | Fixed: a coverage path that is absolute after normalisation, or contains `..`, is dropped (V8 and LCOV). `coverage_cannot_name_a_file_outside_the_project` |
| E3 | low | A successful HTTP API reply carried absolute host paths under the service root. Only error replies hid them. | Fixed: every reply rewrites the root to `<root>`. `tests/v390_security_tests.rs::a_successful_api_reply_names_no_root` |

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high | `gate` accepted signed evidence about another commit: the verification report's commit and tree were not bound to the change being gated. | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A2 | high | `remediation` passed after the base policy layer was dropped: only the repository policy's digest was compared. | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A3 | high | `pack verify` reported integrity PASS when the lock file's hash was edited to match a changed bundle: it compared the bundle with the lock, not with the signed manifest. | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A4 | medium | `[protect]` entries `golden`, `golden/`, `./golden/**` and `/golden/**` protected nothing. | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A5 | low | Look-alike folding missed some characters (mathematical bold, isolates, variation selectors, tag characters, combining dots). | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A6 | medium | A Kani summary reporting `(1 unreachable)` and nothing else was read as a proof. | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A7 | medium | The Intelligence OS export set `model_evaluation` status from the scored check alone, not the report's verdict. | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A8 | low | An OPA result of `{}` passed, contrary to the documentation. | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A9 | low | `gate --evidence-key` accepted a report sealed with another key without warning. | Refuted: the behaviour is documented, and the report is shown as `[sealed]`. The help text that said "must be signed with" was corrected. |
| A10 | low | `aegisq --max-age-days` passed when `as_of` was missing or unparsable. | Fixed: see `tests/v100_audit_accept_tests.rs` |
| A11 | low | `audit verify-log --revoked` ignored the keys that signed the records, although the documentation said it checked them. | Fixed: see `tests/v100_audit_accept_tests.rs` |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | medium | In `verify` mode the GitHub Action passed a PR whose files could not be analysed (`INCONCLUSIVE`) under the default `fail-on: fail`. `scan` mode failed the same PR. | Fixed: the Action fails a verify run whose report names an unanalysed file. `the_action_fails_a_verify_run_that_could_not_analyse_a_file` |
| O2 | medium | Contract names, targets and messages (which carry program output) reached the terminal and the Markdown raw: escape sequences, HTML, `@mentions`, forged table rows. | Fixed: `term::sanitize` for the terminal, `term::md_text`/`md_inline` for Markdown. `every_report_format_escapes_untrusted_text_and_says_why` |
| O3 | medium | Surviving-mutant file names were raw in the terminal and the Markdown. | Fixed: same test. |
| O4 | medium | `scan --format markdown` put finding messages and the reasons a file was unanalysed outside a code span. | Fixed: `term::md_text`. |
| O5 | medium | The Markdown, HTML and SARIF reports omitted gate failures and inconclusive gates, so they did not say why the verdict was what it was. | Fixed: Markdown and HTML have both sections. SARIF has a `CP100` result per unanalysed file, plus run notifications. Same test, validated against the SARIF 2.1.0 schema. |
| O6 | low | `compare` diffed a report whose `proof_hash` no longer matched its content. | Fixed: `compare` exits 2 on such a report. `compare_refuses_a_report_edited_after_it_was_written` |
| O7 | low | `docs/OPERATIONS.md` showed `attest sign --sign-key`, which does not exist (`--key`). | Fixed. |
| O8 | low | Compatibility fixtures skip 0.24–0.26, 0.28–0.30 and 0.36–0.38, and there is no verification report older than 0.23. | Partly fixed: a 0.39.0 fixture written by the 0.39.0 binary was added. DEPRECATION.md and the README now name the releases covered instead of claiming every release since 0.23. |
| O9 | low | The README and BENCHMARK_METHODOLOGY case counts were stale. | Fixed: counts updated from `bench`. |
| O10 | low | Two doc comments named `codeproof accept seal`, which does not exist (`codeproof seal`). | Fixed. |
| O11 | low | The GitLab code-quality `check_name` for an unanalysed file was `codeproof-unanalysed`, not the rule ID `CP100`. | Fixed. |

### Static analysis

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | high | A source file that is not valid UTF-8 was dropped silently, not reported as unanalysed. | Fixed: such a file is decoded lossily and analysed, and a file that cannot be read is CP100. See `tests/v100_audit_static_tests.rs` |
| S2 | high | Class- and module-level skips were ignored: pytest class marks, `pytestmark`, `unittest.skip` on a class, JUnit `@Disabled`/`@Ignore` on a class, Kotlin, NUnit `[Ignore]` fixtures. | Fixed: see `tests/v100_audit_static_tests.rs` |
| S3 | high | `pytest.skip()`, `self.skipTest()` and `raise SkipTest` in a test body were not CP002. `docs/RULES.md` claimed `skipif` was flagged. | Fixed: see `tests/v100_audit_static_tests.rs`. The RULES.md line was corrected. |
| S4 | medium | A helper whose only assertion was tautological earned assertion credit, and no CP004 was reported. | Fixed: see `tests/v100_audit_static_tests.rs` |
| S5 | medium | `verify` thresholds ignored CP016 (focused test) and CP017 (unawaited assertion). | Fixed: see `tests/v100_audit_static_tests.rs` |
| S6 | medium | unittest `testFoo`, pytest `testplain` and JUnit 3 `TestCase` methods were not recognised as tests. | Fixed: see `tests/v100_audit_static_tests.rs` |
| S7 | medium | Ginkgo specs are not modelled, and `RunSpecs` is flagged CP003. | Limitation: [docs/RULES.md](RULES.md#cp003-assertionless-test) |
| S8 | medium | On the JVM and .NET, a bare `assertThat(x)`, a `Should()` with no assertion after it, or a local `assertX` that returns a boolean is credited as an assertion. | Limitation: [docs/RULES.md](RULES.md#cp003-assertionless-test) |
| S9 | medium | False CP003 when a test's only check is a `panic!` arm, JUnit 4 `expected=`, a JS `throw`, a Python `raise AssertionError` or a Kotlin `throw`. | Fixed: a guarded `panic!`/`throw`, `raise AssertionError`, `throw AssertionError` and `@Test(expected = …)` count as oracles; an unguarded one does not. See `tests/v100_audit_static_tests.rs` |
| S10 | medium | A Rust `#[cfg(test)] mod tests;` declared out of line was analysed as production code, and Go `testdata/` was analysed. | Fixed: see `tests/v100_audit_static_tests.rs` |
| S11 | low | A JS namespace helper `h.check` was credited because an unrelated helper with the same name asserts. CP012 still fails the gate. | Limitation: [docs/RULES.md](RULES.md#cp003-assertionless-test) |
| S12 | medium | A JS `expect` inside an unreturned `.then` or a `setTimeout` callback counts as an assertion. | Limitation: [docs/RULES.md](RULES.md#cp003-assertionless-test) |

The static auditor also listed minor items it did not report as findings:

- a Python `@req` above the first method was lost;
- `panic!("not yet implemented")` was not CP001;
- `assert [x == 1]` (always true);
- comparing a value with itself through `>=`;
- kotest `enabled = false`;
- `expect.soft` reported as CP003.

They are not tracked as rc.1 findings.

## Summary

| Area | Confirmed | High | Fixed | Limitation | Refuted |
| --- | ---: | ---: | ---: | ---: | ---: |
| Execution (E) | 3 | 1 | 3 | 0 | 0 |
| Acceptance (A) | 10 | 3 | 10 | 0 | 1 |
| Outputs (O) | 11 | 0 | 11 | 0 | 0 |
| Static (S) | 12 | 3 | 8 | 4 | 0 |

Every confirmed high finding (E1, A1, A2, A3, S1, S2, S3) is fixed with a
regression test. O1 and O2 were reported as high and confirmed as medium,
because the Action does not run contracts and its documentation scoped
failure to scan mode. They are fixed anyway.

## Review of the fixes

Before release, an independent adversarial review of the rc.1 diff found
nine defects in the fixes themselves (one high, F1: in-tree reports were
called stale; five medium, F2–F5 and G1; three low, F6, F7, G2). All nine
are fixed with regression tests; see the CHANGELOG entry "Fixed (review of
this release)". Four suspicions (an abbreviated commit id in
`subject.version` is never bound, edge cases of declared Rust test modules,
the lossy path hash, and the Action's failure grep) were not confirmed and
are not tracked.

