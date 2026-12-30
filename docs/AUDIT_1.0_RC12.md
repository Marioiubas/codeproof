# 1.0.0-rc.13: follow-up audit of rc.12

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.12. **rc.12 did not meet the criterion:** five high-severity defects
were confirmed. rc.13 fixes them. The fixes are new code, so the criterion stays
open until an audit of rc.13 finds no high-severity issue.

The number of highs from audit to audit is 7, 11, 19, 17, 17, 11, 9, 7, 8, 4, 5.
None of the five came with rc.12; each is in rc.11 as well, and earlier audits
missed them. The verifiers put all five at the lower edge of "high". The review
of the fixes found another one that is in rc.12 as well: a `rootdir` of pytest
that is no longer there (O7 below). It is fixed, too.

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.12 (`7d95663`) and a binary built from it, with
  binaries of rc.10 and rc.11 beside it to tell old defects from new ones.
- **Severities fixed first.** The definitions are those of the
  [audit of rc.3](AUDIT_1.0_RC3.md#method), given to everyone unchanged.
- **Find.** Six auditors worked independently: execution surfaces (E), the
  acceptance layer twice (A, B), outputs (O), and static analysis in two
  parts, the assertions (S) and what surrounds them (T). Every finding needed a
  reproduction next to a control that behaves correctly.
- **Verify.** A second agent per area, which had not taken part, got the claims
  in neutral words and wrote its own reproductions. **The severities below are
  the verifiers'.** What was refuted is left out here.
- **Close.** Each finding is fixed with a regression test tagged
  `@req(CP-80)`, or listed as a limitation. The tests are in
  `tests/v100_rc13_{accept,eval,runs,match,static,tags}_tests.rs`. New in this
  round: a set of fixes may add about 600 lines of source, and a low finding
  that needs more than 40 is documented instead. Each earlier round brought in
  new defects with its own fixes, most of them where the fix was large.
- **Review.** Each set of fixes was attacked by an agent that had not written
  it, in at least two rounds; see [below](#what-the-reviews-of-the-fixes-found).

**Departures from the rules.** Three auditors ran their first, read-only commands
in the main checkout; one listed names in caches outside its folder. An early
fuzz run on rc.11 contained `npx mocha` and `npx jest`, which the brief forbade;
there is no sign of a download. One `codeproof verify` ran before its home folder
was set apart. The permission rules refused one removal of a reviewer's own
scratch files; it was not done in another way.

## Findings

"With a limit" means that the reported case is closed and that related forms
still pass, or have a note only.

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high (low end) | A signed remediation report was accepted for another change when a report about a model, an agent, a dataset or infrastructure stood before the one about the code. | Fixed: the report is bound to the commit of the code it judged. |
| B1 | medium | `codeproof monitor` on reports of `eval trials`: near a score of 100 % the rate of false passes was several times the promised one. | Fixed: the interval is made from the two intervals; it needs 5 to 22 % more items. |
| B2 | medium | Failed requests lowered the latency of `eval model` and `eval serving`, so a server that fails fast passed a rule on `p50_ms`. | Fixed: failed requests cannot lower it, and the report counts them. |
| B3, AX2 | medium | A data set made mostly of copies of one question passed, and the gate said nothing. | Fixed: `distinct_items`, and a limitation that the gate prints. |
| BX1 | medium | Calls of an agent in other fields than `tool_calls` were not seen by its contract. | Fixed, with a limit: by the names of fields. |
| A2 | medium | Errors of an OPA evaluation were ignored beside an empty `deny`. | Fixed: refused. |
| T4 | medium (low end) | A SQLite contract could read files with `fsdir` and `zipfile`. | Fixed. |
| BX2 | low to medium | A contract about a tool that nobody called passed without a word. | Fixed: a limitation. |
| AX1 | low to medium | Kinds of OTLP spans that are not known. | Fixed. |
| A3, B6 | low | The changelog of rc.12 said two things that are not so: that a cut Kani log is inconclusive, and that there is an `eval monitor`. New in rc.12. | The text is corrected. |
| AQ1, AQ2, AQ3 | low | `/0` as an address prefix; the name of a signer that is not signed; Kyverno reports of `openreports.io`. | Fixed. |
| B4, B5, BQ1 | low | `null` as an answer; a trial without answers; a checkpoint that this witness never signed. | Fixed. |

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high (low end) | `node --test`: a file whose tests failed and that then ended with `process.exit(0)` counted as passed when another file had a test. | Fixed, with a limit: a mapped test has to be in the list of Node; behind a script there is a limitation only. |
| E2 | medium | Brokered `pytest -v` was refused: paths of the container were taken for another project. New in rc.12. | Fixed: they are mapped back. |
| E3 | medium | `pytest -q a && pytest -qq b` was refused, and a crash there passed. New in rc.12. | Fixed. |
| E4 | medium (low end) | The limitation of a `-qq` run was missing beside another run. | Fixed. |
| E5 | low to medium | Go: a `TestMain` that drops the exit code. | Fixed, with a limit: the common forms. |
| E6 | low | `min_line_coverage = 0.9` was taken for 0.9 % without a word. | A remark. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O2 | high (low end) | A test script that is called with `ci`, `install`, `add`, `sync` or `build` was not read, so the pass of a namesake in the project beside was credited to a skipped test here. | Fixed: a script is read whatever it is given. |
| O3 | high (low end) | Prerequisites of a Makefile that a substitution or a static pattern makes were dropped, with the effect of O2. | Fixed, with a limit: the plain forms are followed, and the rest has a remark wherever it may lead to a project beside with the same test. |
| O4 | high (low end) | A mapped Python or Ruby test that is replaced later in the file by an assignment or an alias kept its credit. | Fixed, with a limit: any binding in the same scope counts; where it is not certain, the level is `traced` at most. |
| O7 | high (low end) | Found by the review: results of pytest whose `rootdir` is no longer there were taken for those of this project. | Fixed. |
| O1 | medium | `.ignore` files, hidden directories and tracked files that git ignores hid a rival test. | Fixed: the files that git tracks are read. |
| OQ1 | medium (at most) | A production name that the test file defines anew. | Documented. |
| O6 | low to medium | A block of `go test -v` that another test prints. | Fixed: a name with a skip and a pass in one package credits nobody. |
| O5 | low | Two Go modules of one path in a loop of the shell. | Fixed, with a limit: only when `go test -v` says that the test was skipped. |

### Static analysis: assertions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | medium (upper end) | `log.error` and other loggers in a `catch` around an assertion. | Fixed: every handler that only logs. A failure that is only stored earns `traced` at most. |
| S3 | medium | Python: an assertion under a constant that is `False`. | Fixed, with a limit: names of the file that nothing else binds. |
| S2 | medium (low end) | Time that grows with the square for very many mocks. New in rc.12. | Fixed: the time is linear. |
| S4 | medium (low end) | tape's `t['throws']` was refused. | Fixed. |
| S5, S6, S7a, S7e | low to medium | Kotest's `ExpectSpec` and `withData`; `NotImplementedException`; `Iterator.remove()`; `expectStatus()` with nothing after it. | Fixed, except `withData`: documented. |
| S7b, S7c, S7d, SQ1 | low | `future.get()`; `expectTypeOf`; an expected `AssertionError`; time on hostile input. | The time is fixed; the others are documented. |

### Static analysis: tags, helpers and valid tests

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| T3 | medium (upper end) | Rust: a macro of another crate of the repository that checks nothing was credited by its name. | Fixed: judged by its body, arm by arm. |
| T2 | medium | NUnit's `=> Assert.ThrowsAsync` was refused. New in rc.12. | Fixed. |
| T5 | medium | Rust: a helper module that is named like a declared dependency was trusted. New in rc.12. | Fixed. |
| T7a, T7c, T7g | medium | A Go row that is skipped with `continue`; C# `ForEach(async …)`; `assert.Equal` of gotest.tools under another name. | T7c and T7g fixed; the row is documented, for no result can show it. |
| T6 | medium (low end) | A tag on a row of `parametrize` was ignored without a word. | Fixed: a limitation. |
| T7h | low to medium | Helpers in a crate of the workspace named like a test tool. | As in rc.12: documented. |
| T1, T7b, T7f | low | A remark on a C# tag that was not needed (new in rc.12); a Go `check` that is never called; Rust tasks that nobody awaits. | T1 fixed; the others are documented. |

## Not covered

Real OPA, Kani, Prusti, Docker, ComputeMesh, Jest, Vitest, Playwright, .NET and
RSpec (their output was written by hand); AegisQ other than by reading; HTTP
contracts; PKCS#11; telemetry; Node 24 in the audit; killed writers on Windows;
Windows and macOS other than in CI.

## What the reviews of the fixes found

| Area | Rounds | High-severity defects that a fix brought in | Highs of rc.12 that a fix had left open or that the review found |
| --- | --- | --- | --- |
| Acceptance | 2 | none | none |
| Evaluation | 2 | none | none |
| Runs | 2 | none | none |
| Whose result it is | 4 | 1 | 3 |
| Assertions | 7 | 5 | none |
| Tags, helpers and macros | 4 | none | 2 |
| The joined branch | 1 | none | (counted above) |

None of them is left in the branch.

**All six that fixes brought in gave credit where none was due,** as in the
rounds before: a flag that nobody reads, a loop that gives up, a flag whose name
only occurs elsewhere in the file, a hook that names the flag and cannot fail, a
test that reads its own flag for something else (`self.failed`, and in the last
round `state["failed"]`), and a number behind `make -k`
that was taken for no goal. The rules were not extended by cases but narrowed. A loop around a
logged assertion is refused again, as in rc.12, and a failure that is stored
earns no more than `traced` now. (This said `whatever reads it`, which was not so in
rc.13: a test that read it again, if only to print it, had full credit. Fixed in
rc.14.)

**The highs of rc.12 that the reviews found** are the `rootdir` of pytest that is
gone (O7), more forms of a Makefile (O3), a second file given to `make` by `-f`,
a macro with an arm that only hands on, and a Rust panic that is caught and only
printed. For Makefiles the question was turned
round after the second review: what a Makefile can do is no longer worked out
beyond its plain forms. Instead there is a remark unless nothing that is read can
lead to the project beside. The price is a remark on many Makefiles that are
fine.

**The joined branch** was reviewed by the reviewers of two areas, each on the
points where its area meets another. One medium came from the join itself: a test
of Node that passed was called missing from the list when two projects ran in one
command. It is fixed. The two old highs of Rust were found there as well.

## Accuracy figures

Of 2,035 labelled cases ([ACCURACY.md](ACCURACY.md)):

| | rc.12 | rc.13 |
| --- | --- | --- |
| Defects found | 718 | 719 |
| Defects missed | 338 | 337 |
| Valid code flagged | 120 | 120 |
| Valid code passed | 898 | 898 |

In real code (packages on the machine: about 68,000 tests of Python, 23,000 of
JavaScript and TypeScript, 5,000 of Java, Kotlin, C# and Go, 1,500 of Ruby, and
the tests of 408 Rust crates) no finding is new against rc.12; 7 are gone in
JavaScript and 84 in Rust. In 6 of 3,042 Python files and 3 of 64 Ruby files a
test is said to be in doubt; the three are versions of one file whose test is
defined twice. The external held-out corpus is still empty, so there is no figure
from code that the authors did not choose.

## Known limitations

Those of the [audit of rc.11](AUDIT_1.0_RC11.md#known-limitations) still hold
unless a finding above closes them. New or more exactly known:

**Acceptance**

- A contract on an agent sees calls by the names of the fields in a trace;
  `prompt_messages` and `reference_run` are not read.
- A policy rule with `subject = "model"` on `remediation.*` does not match a
  report that also judges code.

**Execution**

- `node --test` behind a script (`sh ci.sh`) that loses a test only gets a
  limitation, and so does one where it is not sure that the list is whole. A test
  that no requirement maps, in a file that ended partway, is not seen. The `dot`
  reporter has no names.
- With TAP a mapped test that is called like a file is `not_tested`.

**Outputs**

- Makefiles: a link to a project beside that has another name is not seen when a
  variable that is set again leads to it. A target that uses `docker` and that
  nobody runs lets results of a directory that is gone count.
- Two programs that `go test -c` made, one of each project, with one module path:
  the results are told apart by `PASS` and `FAIL` only, and not even by these when
  a test of the other project starts its own binary with `-test.v` and that ends
  without a result.
- The remark that a result can be of the project beside is missing when the file
  there has a test of its own and takes others over in a rare way: an imported
  function called in a loop, an imported class decorator or metaclass, a base
  class of the project named `TestCase`. A `cd` in a file that `activate` sources
  is not seen. In the other direction, any class there
  with an unknown base keeps the remark: 72 of 150 files of Python libraries that
  were put beside a project had it. It does not lower the level.
- The remark on `make` is also there for the project's own results in a JUnit file
  that is written through a root Makefile.
- `go test -short -v ./... && go test -v ./...` is inconclusive when the first
  skips what the second runs.

**Static analysis**

- Python and Ruby: a test that is replaced through another name of its class
  (`T = TestA; T.test_x = …`), `type.__setattr__`, a metaclass, `operator.setitem`
  or Ruby's `prepend` keeps its credit. So does one with a decorator of the
  project that drops its failure.
- A handler that logs with `log.error`: honest loops that try again, a latch or
  future that is set behind the assertion, a flag that only a base class in
  another file reads, and a success flag are refused. So is a helper that stores
  the failure, in Ruby, JavaScript, Kotlin and C#; in Python and Java its tests
  are in doubt when a hook names what it stores. An
  assertion behind the loop, or raising the error again, is the way out.
- `if (STRICT):` and `if STRICT and …` with `STRICT = False` keep the credit of
  what is below them.
- Rust: a result of `catch_unwind` or a thread that a variable holds first
  (`let h = spawn(…); if let Err(e) = h.join() { … }`) keeps its credit when its
  failure is only printed. So does a closure that a helper catches.
- Rust: a macro of which some arms check nothing is credited with a limitation,
  which `strict` does not stop. A function of the project named `assert_valid`, or
  an `exit` of its own, is taken for a check in a macro. `$e.parse().unwrap()` on
  what cannot fail counts as one.
- C#: with TUnit's global usings, and in a file that has NUnit and xUnit under
  `#if`, waiting assertions can be judged wrongly.
- Go: a row that its loop leaves out with `continue` keeps the credit of its test;
  use `t.Run` with `t.Skip`.
- Kotest's `withData`, `expectTypeOf` of type tests, `future.get()` and a JUnit 4
  test that expects an `AssertionError` are judged as in rc.12.
