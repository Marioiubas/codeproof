# 1.0.0-rc.4: follow-up audit of rc.3

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.3. **rc.3 did not meet the criterion:** 19 high-severity defects were
confirmed. rc.4 fixes them. The fixes are new code, so the criterion stays
open until an audit of rc.4 finds no high-severity issue.

Most of the 19 are older than rc.1 and were missed by both audits before this
one. Several show that a fix of the rc.2 audit was too narrow (E1, E2, E6, E9,
S2). The number of highs has not fallen from audit to audit (7, 11, 19), and
nobody should read this record as evidence that few are left.

This is an internal audit: auditors and verifiers are agents run by the
project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.3 (`72ccb3e`) and the rc.3 release binary.
- **Severities fixed first.** What counts as high, medium or low was written
  down before the audit began and given to everyone unchanged. High: whoever
  can only write the change under review gets a bad change accepted, runs
  code or reaches files where CodeProof promises they cannot, or forges or
  strips evidence unseen; or an output calls something verified or proven that
  is not. A missed pattern in static analysis is high only when it is idiomatic
  and the whole test or file gets credit from it.
- **Find.** Four auditors worked independently, one per area: execution
  surfaces (E), the acceptance layer (A), outputs (O), static analysis (S).
  Every finding needed a reproduction next to a control that behaves correctly.
- **Verify.** A second agent per area, which had not taken part, got the claims
  in neutral words, without the auditor's severity, and wrote its own
  reproductions. **The severities below are the verifiers'.** All 49 claims
  were confirmed at least in part; the parts refuted are left out here. The
  verifiers added three findings of their own (X1 to X3). E2 was also claimed
  under static analysis, as S3.
- **Close.** Each finding is fixed with a regression test tagged
  `@req(CP-72)`, or listed as a limitation. The tests are in
  `tests/v100_rc4_{execution,acceptance,outputs,static}_tests.rs`; the static
  cases, 380 of them with controls and those of the review, are in `fixtures/static/rc4_cases.json`.
  The verifiers' reproductions were re-run against the fixed build.

IDs are new. They are unrelated to the same IDs in the records of
[rc.1](AUDIT_1.0_RC1.md) and [rc.2](AUDIT_1.0_RC2.md).

## Findings

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high | A `.gitignore` still hid tracked files from the scan: CodeProof expands `{a,b}.py` and follows a linked `.gitignore`, git does neither. | Fixed: git's list of tracked files decides. |
| E2 | high | When git refused the repository (another owner, as in many containers) or was not installed, that list was silently empty and an ignored tracked file was skipped with exit 0. | Fixed: the scan is inconclusive when something was left out and git cannot say what it tracks. |
| E3 | high | The HTTP API accepted `params` as a JSON list, past the check that keeps paths inside `--root`: it read files outside it and, with `--allow-exec`, ran commands there. | Fixed: `params` must be an object. |
| E4 | high | The GitLab template and the Buildkite plugin put a directory inside the checkout first on `PATH`, so a committed `.codeproof-bin/git` ran in the job. | Fixed: they install into a fresh directory outside it. |
| E5 | high | `remote` bundled with `git archive`, which obeys a committed `export-ignore`: a failing test could be left out of the run. Submodules arrived empty. | Fixed: the bundle is built from the commit's files, submodules included. |
| E6 | high | Tracked files under `build/`, `dist/`, `target/`, `node_modules/` and the like were not scanned, and nothing said so, though the documentation said they were. | Fixed: built-in excludes apply only to files git does not track. |
| E7 | high | `--output` wrote through a symbolic link the change had committed, to a file outside the checkout or to `.git/config`. | Fixed: a link in the repository is replaced, a linked directory refused. |
| E8 | high | Brokered execution left out every directory named `target`, so a failing test there vanished; a requirement could show as verified by a test that never ran. | Fixed: only untracked ones are left out. |
| E9 | high (borderline) | The API's `gate` did not protect the policy file itself unless the caller named its path, and followed a linked policy. | Fixed: it finds the path as the command does, and refuses a wrong one. |
| E10 | high (borderline) | Under the documented reference, the Buildkite plugin never saw its settings: `mode: verify` silently ran a scan. | Fixed: settings are read under the agent's names; an unknown one stops the step. |
| E11 | low | A project with only unsupported languages scanned as clean. | Fixed: the scan says that it checked nothing. The exit code stays 0. |

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high | `--changed-files` did not decode the way git quotes names outside ASCII, so a change to `golden/é.jsonl` was not seen as protected, also under `--strict`. | Fixed: quoted and NUL-separated lists are read. |
| A2 | high (borderline) | `eval model --scorer json`: when the expected value was not JSON, any answer that was not JSON either was correct. | Fixed: such a dataset is refused, and so is an empty `contains`. |
| A3 | high | A Dafny log with a warning that something was assumed (`{:verify false}`, `{:only}`, a missing body) was imported as proven. | Fixed: any warning not known to be harmless makes the result inconclusive. |
| A4 | high | The contamination check missed identical items when the corpus wrote them with JSON escapes. Corpora it could not read counted as clean. | Fixed: escapes are decoded; an unread corpus is inconclusive. |
| A5 | high (borderline) | A Terraform port open to `0.0.0.0/1` and `128.0.0.0/1`, or to `2000::/3`, passed as closed. | Fixed: the ranges are added up, over rules and resources of one group. |
| A6 | medium | An ordinary closed `aws_security_group` was inconclusive in every real plan. | Fixed. |
| A7 | high | `eval model --endpoint`: an answer from another model, or from an unnamed one, still counted for the requested model. | Fixed: inconclusive. |
| A8 | medium | A log with one finished and one crashed model-checker run was imported as proven. | Fixed, for TLC, Kani, Prusti, SMT and Dafny logs. The signs of a crash are a list of known messages. |
| A9 | medium | In agent contracts, a glob in `argument_scope` or `tool_order` matched nothing, and nothing said so. | Fixed: globs apply; a scope that tested nothing says so. |
| A10 | medium | A trace without `tool_calls` passed every contract that forbids calls. | Fixed: inconclusive. |
| A11 | medium | `pack install` deleted and wrote through links in the project. | Fixed. |
| A12 | medium | `monitor` passed a check that passed before and fails now, if the drop was within the margin, contrary to the README. | Fixed: a failure. |
| A13 | low | `eval trials` counted one predictions file given three times as three trials. | Fixed: refused by name. See the limits. |
| A14 | low | An AegisQ policy check that says it passed and lists violations was believed. | Fixed: inconclusive. |
| A15 | low | Under `--strict`, an empty list of changed files counted as supplied. | Fixed: a block. |
| A16 | low | An exclude the change itself adds to `codeproof.toml` hides a file, as documented, but the report did not mention it. | Fixed: the scan names what was left out. |
| A17 | low; medium when the layer is in the repository | `gate --log` accepted another layer signed by the same key in place of the usual one. | Fixed for a layer kept in the repository, which is now protected like the policy. Otherwise the gate warns; `--layer-key-for` or `--min-layer-version` prevents it. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | high | A changed file whose name is not valid UTF-8 did not change the input digest: `check-proof` called the tree fresh, a strict gate accepted, and a cached mutation result was reused, giving a wrong PASS. | Fixed: names are bytes. |
| O2 | medium | A results file (JUnit, TRX, CTRF, RSpec) that was cut short, or counted failures it did not list, still gave its tests as passed. | Fixed: from such a file only failures are read. |
| O3 | medium | `compare` saw no regression when evidence got weaker: per-test results gone, no mutation score, fewer mapped tests. | Fixed; what a narrower scope explains is a note (see the review). |
| O4 | medium | `gate`, `approve`, `attest` and other commands printed names raw, so a file name with a line break could forge a line. | Fixed: one line per statement, control characters shown. |
| O5 | medium | JSON on standard output was invalid when a name held a bidirectional or C1 control character. | Fixed: JSON's own escapes. |
| O6 | medium | Common token formats (GitHub `gho_`, `ghs_`, `github_pat_`; GitLab, Slack, Stripe, npm; passwords in URLs) were not redacted from captured output. | Fixed; [the list](THREAT_MODEL.md#2-subprocess--container-hardening). |
| O7 | medium | A field added to a signed decision or sealed report did not break the signature. | Fixed: refused by name ([EVIDENCE_INTEGRITY.md](EVIDENCE_INTEGRITY.md#fields-the-format-does-not-define-100-rc4)). |
| O8 | low | The markdown report printed "Behavioral Contracts" twice. | Fixed. |
| O9 | low | `render` crashed on a report with a non-ASCII digest. | Fixed. |
| O10 | low | Raw bidirectional characters in HTML; GitHub annotations altered file names; the README contradicted itself on when a requirement is verified. | Fixed. |

### Static analysis

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | high | Kotlin: `@Disabled("…")` on a class was not seen when the class had a member on one line, such as `companion object { const val ID = 1 }`. | Fixed. |
| S2 | high | A test whose only assertion is in a `catch`, `except` or `rescue` got full credit, though it passes when nothing is thrown. All languages. | Fixed: no credit, unless the test also fails when nothing is thrown. |
| S4 | medium | A test that returns early when an environment variable is missing counts as verified. | Limitation, below. |
| S5 | medium | Python and Ruby: of two tests with one name only the last runs, but both were credited. | Fixed: the first is CP002. |
| S6 | medium | Valid tests called assertionless: `t.assert` with a plan, NUnit `ExpectedResult`, JUnit 4 `ExpectedException`, Mockito `InOrder`, BDDMockito `then`, type tests, `RaisesGroup`, googletest `expect_that!`. | Fixed. |
| S7 | medium | `assert!(r.is_ok() \|\| r.is_err())` was not CP004, although the rc.2 record said it was. | Fixed, and that record corrected. |
| S8 | low | A suppression marker counted when it stood in a string. | Fixed: only in a comment. |
| S9 | medium | A secret in a JavaScript private field (`#apiKey = "sk-…"`) was missed. | Fixed. |
| S10 | medium | A helper with assertions lent its credit to any method of the same name, imported or not. | Fixed for functions and imported modules. A test-side *method* still lends it; see the limits. |
| S11 | medium | Tests that never run got credit: an `Assert.ThrowsAsync` nobody awaits, a testify suite nobody runs, a skipped only data row, Kotest `enabled = false`, Playwright `test.fixme()` in a body. | Fixed. |
| S12 | medium | One Kotlin `when` guard or `context(…)` made the file unanalysable. | Fixed. |
| X1 | medium | After such a construct, a `TODO()` further down in Kotlin production code was lost without a word. | Fixed. |
| X2 | medium | A requirement mapped to a testify suite method could never be verified. | Fixed. |
| X3 | low | Rust `#[gtest]` alone was not taken for a test. | Fixed. |

## Review of the fixes

Before release, three independent reviewers (agents, like the auditors)
attacked the fixes above, with the same definitions of severity and rc.3 for
comparison. They found 35 more defects: 10 high, 19 medium and 6 low. About
half existed only on the release branch: valid work that a fix now refused, or
a fix that opened something new. The others are the audited defect in a form
the fix had missed. The highs and mediums are fixed with regression tests, in
the files named above, except for the two marked as limits below. The
reviewers' reproductions were re-run against the corrected build.

terraform, dafny, kani, z3 and cvc5 were not available. Plans and logs in this
part were written by hand in the form those tools are known to print.

**High**

- *`remote`* wrote its two scripts through a link the change had committed
  (`cp-command.sh -> ~/.bash_profile`), so the change chose a file on the local
  machine and what it said.
- *The API's gate* still followed a linked policy when asked over HTTP, and did
  not protect the policy when `repo_root` was a directory below the top of the
  repository. The second is now refused.
- *`--otel-file` and `audit append`* wrote through committed links.
- *`--changed-files` in UTF-16*, as Windows PowerShell writes it, was read as a
  list of single letters, so no protected change was seen, also under
  `--strict`. A byte order mark hid the first name. Both are read now.
- *Prefix lists.* A Terraform rule that names an AWS prefix list open to the
  internet passed. The list is read when the plan holds it; otherwise the rule
  is inconclusive.
- *Corpora in Latin-1, Shift-JIS and other encodings* still counted as clean.
- *Go.* A test that was skipped, or never compiled, showed as verified when
  another test had a subtest of its name. This came with the fix of X2. A suite
  method is now matched only under the test that runs its suite.
- *Rejection tests called assertionless.* `done(new Error())`,
  `Promise.reject()`, a flag set in the handler and tested after it, and
  similar forms do fail when nothing is thrown.
- *Any call whose name begins with `fail`*, and a `throw` inside a callback,
  gave a test that asserts only in its handler full credit.

**Medium and low, execution and outputs**

- Redaction took time in the square of the output, so a test's output could
  hold up `verify` far past its timeout.
- `compare` called an ordinary pull request a regression: one tested with
  `--diff` against a full report, one that leaves nothing to mutate, and two
  tests made into one. These are notes now.
- `--output` failed on a file mounted into a container, and did not keep a
  replaced file's owner and mode. A committed link to a device was followed.
- Findings in committed build output did not say how to leave it out.
- JUnit files with one document per test binary, or with a plain `<!DOCTYPE>`,
  were refused. `Bearer authentication-required` was redacted.

**Medium and low, acceptance**

- Kani's warning about unsupported constructs, printed for a whole crate,
  withdrew every proof in it. More kinds of crashed run are recognised, also in
  Dafny logs, and four harmless Dafny warnings.
- A Google firewall rule for a service account made in the same plan failed as
  open to all. Rules for outgoing traffic could be inconclusive.
- `agent.injection.*` passed on traces that record no tool calls, and the
  OpenTelemetry import wrote "none" for calls it did not recognise. It now
  reads OpenLLMetry, Vercel AI SDK and MCP spans too.
- `tool_order` failed when one call matched both globs.
- `claude-opus-4-1-20250805` counted as a dated `claude-opus-4`.
- IPv6 in pieces was measured against all addresses, not those handed out.
- `gate --log` did not warn when no base layer was given at all.

**Medium and low, static analysis**

- "Must not fail" tests lost credit when the handler fails in another way than
  `fail()`: `tt.Errorf`, `require.NoError(t, err)`, `return Err(…)`,
  `assertTrue(false)`, `expect(e).toBe(null)`.
- Helpers reached through a late `import()`, a fixture, a member assignment, a
  `Struct.new` block or `self: Arc<Self>` lost credit.
- Testify suites run through a wrapper, or judged one file at a time (MCP),
  were CP002.
- Kotlin guards with a lambda or on a line of their own, and `context(…)`
  in more places, were not parsed; a `TODO()` after a guard could still be
  lost.
- C# rows from a custom data attribute, and a test kept under another name
  before its redefinition, were CP002. A skipped `DataRow` was credited.

The corrections had a defect too, which the existing scaling tests found before
release: two of them took time in the square of the nesting (Kotlin lambdas,
Ruby blocks; 4,000 levels took 13 s instead of 0.6 s in a debug build). Reading
the corrections for the same pattern found five more places. All are linear
now, with scaling tests for them.

CodeProof's scan of its own tests found one more, older than the audit: a Rust
test that checks through a closure it keeps in a local (`let check = |x|
assert_eq!(f(x), 1);`) was CP012. That is fixed too. In the pinned corpus the
fixes add three findings, in requests (2) and HTTParty (1). Each was read: all
three tests pass when nothing is thrown (S2).

One form was judged otherwise than the reviewer proposed: a handler that
asserts and then rethrows (`except E: assert …; raise`) earns no credit. Such a
test passes exactly when the plain call would.

## Known limitations

- **S10.** A *method* of a test-side class that asserts still lends its credit
  to a production method of the same name: with a `Page.validate()` in the
  tests, `order.validate()` counts as an assertion. Telling them apart takes
  types. Helper methods a Rust macro generates earn no credit.
- **A6.** A new AWS or Azure group whose rules are resources of their own is
  inconclusive in the plan that creates it. The plan marks its inline rules as
  not known, and does so for a `dynamic` block that is really open as well.
- **A6.** A prefix list that the plan neither makes nor reads with
  `data "aws_ec2_managed_prefix_list"` makes its rule inconclusive.
- **X2.** A testify suite run by a helper in another package, or from inside
  `t.Run`, is not matched to its results: not tested, never verified.
- **S11.** pytest's `pytest.param(…, marks=pytest.mark.skip)` as the only row is
  still credited.
- **S2.** A handler that can only run because of the line itself (`1 / 0`,
  `int("x")`) earns no credit, so such a test is CP003.
- **O2.** From a results file that counts an inconclusive test as an error, as
  the NUnit stylesheet for JUnit does, only failures are read.
- **E7.** A `.codeproof` directory, or an output directory below the current
  one, that the user has linked elsewhere is refused as well.
- 20,000 tests in one Python file take minutes, in every release.
- **S4.** A test that ends early under a real condition (`if (!process.env.DB) return;`)
  is credited: whether the condition held in the run is not in the source.
  Use the runner's own skip, which shows in its output.
- **S2, S5.** Read from the syntax alone. An assertion that is only inside an
  ordinary `if`, a loop over a possibly empty list, or a `match` arm is still
  credited.
- **A13.** Copies of one predictions file under other names count as separate trials.
- **A5.** Network ACLs and resource types the README does not list are not judged,
  and an Azure rule that names the source `0.0.0.0` without a prefix passes.
- **A4.** Texts that differ in Unicode normalisation (é as one character or two)
  do not match.
- **O6.** Only tokens with a known shape are redacted.
- **A2.** With `--scorer normalized`, an item whose expected value and answer
  are both empty is correct; `contains` finds `4` in `14`.

## Summary

| Area | Findings | High | Medium | Low | Fixed | Limitation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Execution (E) | 11 | 10 | 0 | 1 | 11 | 0 |
| Acceptance (A) | 17 | 6 | 6 | 5 | 17 | 0 |
| Outputs (O) | 10 | 1 | 6 | 3 | 10 | 0 |
| Static (S, X) | 14 | 2 | 10 | 2 | 13 | 1 |
| **Total** | **52** | **19** | **22** | **11** | **51** | **1** |

The review of the fixes adds 35 (10 high, 19 medium, 6 low), counted apart
because most were never in a release.
