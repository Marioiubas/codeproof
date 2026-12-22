# 1.0.0-rc.2: follow-up audit of rc.1

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.1. **rc.1 did not meet the criterion:** the audit found 11 distinct
high-severity defects. rc.2 fixes them. The fixes are themselves new code, so
the criterion stays open until a further follow-up audit, of rc.2, finds no
high-severity issue.

This is an internal audit: the auditors are agents run by the project, not an
external review. The external review has not started.

## Method

- **Snapshot.** The audit read `main` at rc.1 (`3b8cadc`) and ran the rc.1
  binary.
- **Find.** Four auditors worked independently, one per area: execution
  surfaces (E), the acceptance layer (A), outputs (O) and static analysis (S).
  Each had to reproduce every finding with a command or fixture, next to a
  control that behaves correctly.
- **Confirm.** There was no separate verifying agent this time, unlike the
  rc.1 audit. Each reproduction was re-run while fixing it, against the rc.1
  binary and then against the fix. Severities are the auditors' own.
- **Close.** Each finding is fixed with a regression test tagged
  `@req(CP-70)`, or listed below as a limitation. The tests are in
  `tests/v100_rc2_audit_tests.rs` (E, O, S12), `tests/v100_rc2_accept_tests.rs`
  (A) and `tests/v100_rc2_static_tests.rs` (S), and each test's name starts
  with the finding's ID.

IDs are new. They are unrelated to the same IDs in
[AUDIT_1.0_RC1.md](AUDIT_1.0_RC1.md).

## Findings

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high | A git filter driver whose name is not valid UTF-8 still ran during `verify --diff`: the name was decoded lossily, so the override that disables it named another driver. This bypassed the fix for rc.1's E1. | Fixed: driver names are handled as bytes. |
| E1 (submodule) | high | A filter driver configured in a submodule's own `.git/config` ran during `verify` and `scan --diff`. The auditor suspected it; it was confirmed while closing E1. | Fixed: git is not asked to look inside submodule work trees; CodeProof checks them itself with their own drivers disabled. |
| E2 | medium | `rustc --version` ran in the project directory, so with rustup a repository's `rust-toolchain.toml` could name a program of its own, even in `static-only` mode, which promises to run nothing. | Fixed: the version is asked for from outside the repository, with a cleaned environment, and not at all in `static-only` mode. |

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high | An approval did not cover the content of a protected file whose name is not valid UTF-8: it signed `deleted`, so any later content was accepted. | Fixed: such a change is refused. |
| A2 | high | Replacing the policy file with a symbolic link to a laxer one in the repository passed the policy's protection of itself. | Fixed: a policy reached through a symbolic link is refused, as `codeproof.toml` already was. |
| A3 | high | A repository layer could weaken an organisation's judge rule by *adding* `min_n` or `min_agreement` below the built-in default. | Fixed: layers are compared by the value in effect. |
| A4 | high | `pack verify` passed when a tampered pack's entry was deleted from the unsigned lock file. | Fixed: an installed pack the lock does not list fails. |
| A5 | medium | A submodule moved below a protected path was missed when `.gitmodules` said `ignore = all`, or when the pattern was `golden/**` and the submodule was `golden`. | Fixed: git's ignore settings are overridden, and `X/**` also covers `X` itself. |
| A6 | medium | `remediation` passed when the failing report was simply left out of the fresh decision. | Fixed: the fresh decision needs a new report and may not drop one. |
| A7 | medium | A Kani run that succeeded only because it panicked as expected was imported as proven. | Fixed: only a plain success with no failed property is. |
| A8 | medium | Only the first summary line of a Dafny log was read, so a later run's errors were lost. | Fixed: every summary counts. |
| A9 | medium | A tool call in an OpenTelemetry trace was dropped when its span had no known parent or a circular one, so a forbidden call passed. | Fixed: such calls are kept. |
| A10 | medium | `require_all_checks_pass` skipped the multiplicity correction the policy asked for. | Fixed: a check that cannot be corrected escalates, as under every other rule. |
| A11 | medium | `approve` did not know about base layers, so a change to a path only the organisation protects could not be approved at all. | Fixed: `approve` takes `--base-policy`, `--layer-key` and `--layer-key-for`. |
| A12 | low | A key's id was a hash of the PEM text, so the same key saved with other line endings counted as another key: it escaped a revocation list and the check that proposer and approver differ. | Fixed: the text is put in canonical form first. Ids of keys written by `codeproof keygen` or OpenSSL do not change. |
| A13 | low | The gate accepted its own signing key as the approver's key, though `approve` says it must not. | Fixed: `gate` refuses it (exit 2). |
| A14 | low | An approval does not cover a protected file's executable bit. | Limitation: [EVIDENCE_INTEGRITY.md](EVIDENCE_INTEGRITY.md#approvals-version-2) |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1, S2 | high | A pull request could hide its own findings from `scan --diff`, and so from the default GitHub Action: with `*.py -diff` in `.gitattributes`, or one NUL byte in the file, git prints no hunks. New files not yet added to git were missed too. Two auditors found this independently. | Fixed: git is told to treat every file as text, and a changed file without hunks counts as changed in full. |
| O2 | medium | The Action passed a `[workspace]` whose member had a file that could not be analysed. | Fixed: workspace reports count such files, and the Action fails on them. |
| O3 | medium | `fleet report` showed the previous PASS when the newest report could not be read. | Fixed: that repository counts as inconclusive, and the file is named. |
| O4 | medium | `compare`, `mutate` and workspace output printed names from the repository raw, so a file name could forge a line. | Fixed: the same escaping as everywhere else. |
| O5 | medium | `compare` said "no regressions" when the test suite started to fail, if the baseline was not a PASS either. | Fixed: lost or worse evidence is a regression. |
| O6 | low | `render` showed an edited report as it stood. | Fixed: it refuses a report that does not match its own digest. The Action also updates only a comment that a bot wrote. |
| O7 | low | Documentation: an Action output that does not exist, old version pins, and "seven languages". | Fixed. |

### Static analysis

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | high | A committed `.ignore` file, or a `.gitignore` matching files git tracks, removed them from the scan without a word. | Fixed: a tracked file is always analysed; only `codeproof.toml` can exclude it. |
| S3 | high | A UTF-16 source file was "scanned" with nothing found. | Fixed: UTF-16 with a byte-order mark is decoded; any other file with NUL characters is reported as not analysed. |
| S4 | high | `import { test } from "./fixtures"`, the way Playwright recommends to extend `test`, made every test in the file invisible. | Fixed: imported, renamed and extended test functions declare tests. |
| S5 | high | Assertions that cannot fail the test were credited, in every language: swallowed by a `try`, after an unconditional `return`, under `if false`, or in a function never called. A requirement could be "Verified · tested" by a test that checks nothing. | Fixed: such assertions earn no credit (`src/analyzer/inert.rs`). See the limits below. |
| S6 | medium | Skips under a constant condition (`skipif(True)`, `it.skipIf(true)`, `{ skip: true }`, Go `if true { t.Skip() }`) were not reported. | Fixed, except the shapes listed below. |
| S7 | medium | One construct the Kotlin grammar cannot parse lost a whole test class without a word. | Fixed for Java, Kotlin and C#: the file is reported as not fully analysed, naming the line. |
| S8 | medium | A test file that is a symbolic link was dropped without a word. | Fixed: a link to a file inside the project is covered by its target; one that leaves it is reported as not analysed. |
| S9 | medium | Assertions of common libraries were not recognised, which blocked valid tests: `pytest.warns`, `numpy.testing`, MockMvc, REST Assured, Awaitility, `assert_cmd`, mockall, gomock, quicktest, Vitest `expect.poll`, Cypress `.should`. | Fixed. |
| S10 | medium | JavaScript helpers in a package's `test/` directory were judged as production code. | Fixed. |
| S11 | medium | Comparisons that always hold, such as `len(x) >= 0`, were not CP004. | Fixed for lengths; see below. (Corrected by the [rc.3 audit](AUDIT_1.0_RC3.md): this line also named `is_ok() \|\| is_err()`, which was not reported until rc.4.) |
| S12 | low | An added source line `++ b/other.py` made the hunks after it count for another file. | Fixed: hunks are read by the lengths they state. |

Closing the audit turned up one more defect: `eval dataset` passed the
contamination check when items were too short to be checked. They now make it
inconclusive, unless `--max-overlap` allows for them.

## Review of the fixes

Before release, two independent reviewers (agents, like the auditors) attacked
the fixes above: one the gate and git handling, one the static analysis. They
found 24 more defects, six of them high. Some were the audited defect in
another form. Others were valid work that a fix now refused, and those existed
only on the release branch. All are fixed, each with a `review_*` regression
test (`tests/v100_rc2_review_tests.rs` and `tests/v100_rc2_static_tests.rs`).
The reviewers' reproductions were re-run against the corrected build.

**High**

- *Approvals and submodules.* An approval of a submodule passed although its
  work tree had uncommitted edits, which nobody had approved. A submodule with
  such edits can no longer be approved or gated under an approval.
- *Remediation.* A failing report could still be left out by giving a passing
  one twice, or by a report on something else. Reports are now counted by
  content, and each check that failed must be judged as often as before.
- *Valid tests called assertionless* (four causes). A caught assertion was
  taken for dropped when the handler stored it for later, or handed it to a
  promise or callback. Playwright `setup` projects were taken for tests. In
  Rust, `#[cfg(..)] return;` was taken for the end of the test.

**Medium and low, gate and reports**

- Another spelling of a key's PEM text still gave it another id.
- In a container that owns the checkout but not its submodules, the gate
  refused to run.
- Build output in a submodule made evidence stale.
- A protected submodule could be removed or replaced by a link unseen.
- `docs` protected a submodule named `docs-theme`, and a clone without its
  submodules could not use an approval.
- Honest remediations failed when a finding or a resource was gone.
- A repository layer could stand in for the correction its organisation asked
  for.
- `compare` took a new timestamp in a contract's message for a regression.
- `fleet report` counted the gate's own decision files as unreadable reports.
- `doctor` could run a program the repository chose. A changed file mode put a
  whole file into `--diff` scope. An edited submodule beside the project was
  not recorded.

**Medium and low, static analysis**

- Polling helpers whose handler returns `false`, and tests that expect the
  assertion to fail, lost credit.
- `t.skip()` was taken to end a test under node:test, tape, tap and AVA.
- `@Test` in a comment or string was reported as a lost test.
- A route such as `pages/test/` was taken for test code.
- gomock `MinTimes(0)` over several lines, `.Maybe()`, and a Go mock whose
  expectations nobody asserts earned credit; so did mockall `times(0..)` and
  any call named `compile_fail`.
- A project's own `test()` that does the asserting earned none, nor did a
  `catch_unwind` whose result is used.
- NUnit was not recognised through a global `using`. A comment in a numpy
  import hid the names after it. A link to an ignored file was not reported.

The corpus check then found one more, which rc.1 had too: CP009 reported
`assert(false)` in a callback that must not run, and values read from an import
after one of its properties was set. Both are fixed, and CP009 false positives
in the accuracy suite fell from 28 to 16.

CI then showed a fault of its own: a Windows self-verification that ran out of
time was accepted as if only Unix-only tests were missing. It no longer is
(`scripts/windows-inconclusive.sh`), and the time limit is doubled.

## Known limitations

- **A6.** A decision does not record which run a report describes. A passing
  report about another run, with the same check ids, can stand in for the
  failing one. Pin the producer and the subject in the policy.
- **S5.** Read from the syntax alone. Not seen: a failure swallowed inside a
  helper, an `async` block nobody awaits (Rust, C#), a table test over a table that is
  empty at run time, and code removed by the build (`//go:build ignore`,
  `#[cfg(any())]`, `#if NEVER`).
- **S6.** Not reported as skipped: `@pytest.mark.xfail`, `it.failing` and
  `it.fails` (the test runs, and passes when it fails), JUnit `@EnabledIf…` with
  a constant, and a test declared inside `if (false)`. JUnit `assumeTrue(false)`
  and mocha's unconditional `this.skip()` are reported, but as CP003 (no
  assertion that can fail) rather than CP002.
- **S7.** For the languages that mark a test by a name or a call (Python, Go,
  JavaScript, Ruby), a test lost to a syntax error is not detected.
- **S8.** A symbolic link to a *directory* outside the project is not reported.
- **S11.** Comparing the results of two identical calls is not a tautology:
  the calls may differ.
- **S1.** Files a submodule tracks but its ignore files match are not looked for.
- **A5.** A pattern that some file inside a submodule could match protects
  every change of the submodule, whatever changed inside it. `*.lock` matches
  at any depth, so it protects every submodule.

## Summary

| Area | Distinct findings | High | Fixed | Limitation |
| --- | ---: | ---: | ---: | ---: |
| Execution (E) | 3 | 2 | 3 | 0 |
| Acceptance (A) | 14 | 4 | 13 | 1 |
| Outputs (O, with S2) | 7 | 1 | 7 | 0 |
| Static (S) | 11 | 4 | 11 | 0 |
| **Total** | **35** | **11** | **34** | **1** |
