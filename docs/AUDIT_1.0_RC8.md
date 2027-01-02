# 1.0.0-rc.9: follow-up audit of rc.8

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.8. **rc.8 did not meet the criterion:** nine high-severity defects were
confirmed, and the reviews of the fixes found more that rc.8 has too (below).
rc.9 fixes them. The fixes are new code, so the criterion stays open until an
audit of rc.9 finds no high-severity issue.

The number of highs from audit to audit is 7, 11, 19, 17, 17, 11, 9. That is no
trend to rely on: eight of the nine were in earlier versions already, and
earlier audits missed them. One (O1) came with the fixes in rc.7.

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.8 (`5be56a9`) and a binary built from it, with
  binaries of rc.6 and rc.7 beside it to tell old defects from new ones.
- **Severities fixed first.** The definitions are those of the
  [audit of rc.3](AUDIT_1.0_RC3.md#method), given to everyone unchanged.
- **Find.** Six auditors worked independently: execution surfaces (E), the
  acceptance layer twice (A, B), outputs (O), and static analysis in two
  parts, the assertions (S) and what surrounds them (T). Every finding needed a
  reproduction next to a control that behaves correctly.
- **Verify.** A second agent per area, which had not taken part, got the claims
  in neutral words and wrote its own reproductions. **The severities below are
  the verifiers'.** Parts that were refuted are left out here.
- **Close.** Each finding is fixed with a regression test tagged
  `@req(CP-76)`, or listed as a limitation. The tests are in
  `tests/v100_rc9_{log,accept,exec,match,static,tags}_tests.rs`.
- **Review.** Each set of fixes was attacked by an agent that had not written
  it, in two to seven rounds.

**Two departures from the rules.** One auditor (S) cloned about 40 public
repositories from GitHub to have real code to try; the instructions had only
forbidden writing there. They now forbid any access. Another (E) wrote a test of
HTTP contracts against internal addresses; it was blocked before it ran, so
HTTP contracts and the host checks of `remote` were not audited this time.

## Findings

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A4 | high | `.gitattributes` could disable a protected file: `*.sh text eol=crlf` turned a protected check script into one that always succeeds, and a strict gate accepted the change. | Fixed: git is asked how each protected file is checked out at the base and now; a difference is a change of that file. |
| A1 | medium | A policy could satisfy the layer above that asks for a statistical correction without correcting anything. | Fixed. |
| A2 | medium | A tool call that OpenTelemetry had dropped passed if the span looked like something else. | Fixed: only spans known to be something else are exempt. |
| A3 | medium | `--revoked` and the keyring's roles and dates were not applied to `--log-key`. | Fixed. |
| B1 | medium | An append that ran into a file-size limit was ended by the signal and left half an entry, although rc.8 was meant to repair that. | Fixed: the signal is handled, and interrupts wait for the write. |
| B2, A5 | medium | A gate that could not write its decision after logging said nothing about the entry; it could also leave a decision that was never logged. | Fixed: the output is prepared first and put in place after logging. |
| B3 | medium | One witness key in two spellings counted as two witnesses. | Fixed: counted by key id. |
| B4 | medium | A revocation record in an unusual form was logged and revoked nothing. | Fixed: refused, and the message says what to write. |
| B5 | medium | Limits outside their range (`--max-overlap 5`) were accepted and never failed. | Fixed: checked in one place. |
| B6 | medium | Evidence at a low confidence level counted like any other. | Fixed: a warning, and unresolved in strict mode, without `min_confidence`. |
| A6 | low | An AegisQ report that only counts exits 0, which the documentation did not say. | Documented, and the message says that it is an inventory. |
| A7 | low | The documentation claimed more of Kubernetes' Pod Security rules than is checked. | Documented. |
| B7 | low | OPERATIONS described `rollback` wrongly. | Documented. |
| F1 | low | The message was wrong when taking back an entry failed. Found before the audit. | Fixed. |

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high (low end) | Runs whose own output says that nothing ran passed: `make` with "is up to date", pytest with `--co` in a configuration file. The changelog of rc.7 claimed the second was caught. | Fixed for what the runner says, the command, pytest's `addopts` and `package.json`; the rest is documented. |
| E3 | high (low end) | `codeproof remote` never looked at the command, so a run that only listed tests passed. | Fixed: the same decision as in `verify`. |
| E2 | medium | Test commands inherited stdin and could hang or read from it. | Fixed: it is empty. |
| E4 | medium | A linked directory below `.codeproof/aside` led writes out of the checkout. | Fixed. |
| E8 | medium | A requirement whose `files` match nothing kept its verdict, so a rename turned FAIL into PASS. | Fixed: inconclusive. |
| T8 | medium | A contract with an expectation of another kind ignored it. | Fixed: it fails its requirement. |
| E5 | low | In the Buildkite hook a tag named `origin/x` was taken for the branch. | Fixed. |
| E6 | low | Short tags that begin a commit id were refused. New in rc.7. | Fixed. |
| E7 | low | A closed pipe on stdout ended some commands with a panic. | Fixed: the verdict's exit code stays. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | high | JavaScript results that name no file: a skipped test was credited with the pass of a test of that title in another file. New in rc.7. | Fixed: a result credits a test only if nothing else in the project can have made it. |
| O2 | high | Python: a result was credited to a class of the same name, or to a file whose path ends alike. | Fixed: by the same rule; bases are followed from the class named. |
| O3 | high (borderline) | A Rust file that is not compiled was credited with the result of another. | Fixed: the module tree is followed. |
| O4 | high | A test that failed as expected (`xfail`, `expectedFailure`, `test.failing`) verified its requirement. | Fixed: it is no evidence. |
| O5 | medium | Titles from constants and tables were not read, so a skipped test kept its credit. | Fixed. |
| O6 | low to medium | A skip whose title nothing in the source has was ignored. | Fixed: inconclusive. |
| O7, O9 | low | Wording of the summary; a requirement that began to fail was listed as improved. | Fixed; `compare` exits 1 for it. |

### Static analysis: assertions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S3 | high (low end) | A test that replaces its own subject was seen only in one spelling: `patch.object`, `mocker`, a patch over several lines and `spyOn` were silent. | Fixed: read from the syntax tree. |
| S1 | medium | A long receiver was taken for none, and a valid check was refused. New in rc.7. | Fixed. |
| S2 | medium | Overloads that call each other took memory without bound. New in rc.7. | Fixed. |
| S4 | medium | Checks in a pool or in `Promise.allSettled` counted although nobody read the result. | Fixed. |
| S5, S6 | medium | Checks handed over by reference were not resolved. | Fixed. |
| S7 | medium | Playwright fixtures and Cypress commands were not followed. | Fixed. |
| S8, S9 | medium | `MockedStatic`, `ErrorCollector` and star imports were misread. | Fixed. |
| S10 | medium | A Python function with only a docstring was no placeholder. | Fixed where something says that it should do more. |
| S11, S12 | low to medium | Long skip reasons, page objects without `await`, emptied local `expect`. | Fixed. |

### Static analysis: tags, skips and suppressions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| T1 | high | A tag on a subtest whose body is a named function that checks nothing was verified. rc.7 had fixed only bodies written in place. | Fixed: the body is followed; what cannot be followed is said. |
| T6 | medium | `scan --diff` judged the base by the new configuration, so a change could call its findings old. New in rc.7. | Fixed. |
| T2, T3 | medium, low to medium | One skipped row of a Go table, or one ignored `rstest` case, parked the whole test. | Fixed. |
| T4 | medium | testify's `Fail` under a condition was refused. | Fixed. |
| T5 | medium | Rust tests that fail by returning `Err` were refused. | Fixed; a test that only succeeds is still flagged. |
| T7 | medium | Go harnesses of another package were not followed. | Fixed. |
| T9 | medium | Rust helpers reached through two modules were not found. | Fixed. |
| T10 | low to medium | Smaller misreadings in C#, Go, Rust and Ruby. | Fixed; the rest is in RULES.md. |

## What the reviews of the fixes found

| Area | Rounds | High-severity defects that a fix brought in | High-severity defects that rc.8 has too |
| --- | --- | --- | --- |
| Acceptance layer | 2 | none | none |
| Transparency log | 2 | none | none |
| Execution surfaces | 2 | none | 2 (siblings of O4) |
| Static analysis | 3 | none | none |
| Test results | 4 | 3 | 1 |
| Tags and subtests | 5 | 2 | 1 |
| The joined branch | 7 | 4 | 1 (O4 in a subtest, in several forms) |

The nine that came with a fix never left the branches: a crash on a Python file
with non-ASCII text; two ways for a test that never ran to pass when the command
names its directories by a pattern or through a script; Rust tests that only
succeed taken for checks; a subtest whose only check cannot fail; and, with
pytest-xdist, a subtest credited with the pass of another test's, and one that
failed as expected credited in three cases: the command runs pytest twice; the
line of another test is cut off by what that test prints; or the second run
hides subtests and a helper runs them. The last
corrections of the acceptance layer, the execution surfaces and the log came
after their second round and were only looked at in the review of the joined
branch.

Two independent reviewers read the joined branch. One had the acceptance layer,
the execution surfaces and the log, and found nothing above low. The other had
the static analysis, the tags, the results and the places merged by hand. It
found the high in the table, and one medium that a fix had brought in: a Kotlin
failure that only goes to `logger.error { }` counted as a check. Its second round
found that the fix of the high missed subtests in a helper of another file and
the output of pytest-xdist. The third found that following helpers by name
missed some and refused others, and that reading pytest-xdist had brought in the
sixth of the highs above. The fix now goes by what pytest names and counts, and
gives a note where that does not tell. The fourth round found that it took
several runs of pytest for one, which was the seventh, and refused projects
without subtests. Each run is now judged by itself. The fifth and the sixth found
more output in which pytest does not show such a subtest: lines that a print
cuts off, and a run that hides subtests after one that shows them. rc.8 credits
these too. A test that such output leaves open is now inconclusive if it must
have been in the run, and has a note if it may have been. The seventh asked for
two corrections of that rule. They were made as proposed, and the reviewer's
cases were run again; there was no eighth round.

**In rc.8 too, and missed by the audit:**

- `unittest -v`: a skipped test was credited with the pass of a test of that name
  that another class has from a mixin (high).
- Two more ways for a test that failed as expected to verify (siblings of O4):
  a bare `OK` in the output, and Playwright's `test.info().fail()`.
- A subtest that failed as expected (pytest's `xfail`) left its test verified,
  also with `-v` (high; sibling of O4).
- Wrappers round an empty subtest body in Java and Kotlin (sibling of T1).
- A protected file changed in the commit and put back in the work tree before
  the gate ran (medium). A deletion hidden the same way under an approval (medium).

**The same mistake in four areas.** The first fixes refused valid work, because
"no check was recognised" was treated as "there is no check", and "no run was
recognised" as "nothing ran". The rule is now the other way round: refused only
when it is certain; credit without a remark only when a check was found; anything
between keeps its credit and says so. The Makefile reader that caused most of the
false refusals was removed.

## Accuracy figures

The figures are in [ACCURACY.md](ACCURACY.md). Over all rules true positives went
from 696 to 706 and false positives from 126 to 128, on 2,017 cases. CP013 finds
35 of 54 cases (25 in rc.8) and reports 6 wrongly (2 in rc.8). Three gaps were
found and closed through the accuracy corpus itself (cp001-python-n08, cp008-javascript-p06, cp013-javascript-p07), so
the figures in ACCURACY.md are optimistic for these rules. The external
held-out corpus is still empty, so there is no figure from code that the authors
did not choose.

## Not covered

HTTP contracts and the host checks of `remote`; isolated and brokered runs; real
ComputeMesh; Windows and macOS other than in CI; other versions of git than 2.43;
real Maven, Gradle, .NET, RSpec and Jest for part of the forms (their output was
written by hand); network file systems and a real power cut.

## Known limitations

Those of the [audit of rc.6](AUDIT_1.0_RC6.md#known-limitations) still hold
unless a finding above closes them. New or more exactly known:

**Execution**

- Whether tests ran is read from what the command printed, from `package.json`
  scripts and from pytest's `addopts`. Not read are shell scripts, Makefiles,
  `MAKEFLAGS`, `GOFLAGS`, `SPEC_OPTS`, `MAVEN_ARGS`, an exported
  `PYTEST_ADDOPTS`, the settings files of the other runners, and files above
  the project. A recipe that is only `@true`, or a command that only builds, is
  believed.
- For runners other than pytest an expected failure under a condition is not
  counted as one.
- Playwright's `fail()` is not seen through another variable, in a helper, taken
  apart from `test`, or in a body declared elsewhere, among others.
- Without the name of an expected failure (`pytest -q`) the mapped plain tests
  are inconclusive. `-v` or a JUnit file names it.

**Acceptance**

- An approval binds the text of a file, not its executable bit.
- `core.autocrlf`, `.git/info/attributes`, attributes of the user and the
  program behind a filter are not checked. Neither are DVC, git-annex and
  `export-ignore`/`export-subst`. A partial clone exits 2.
- A list given with `--changed-files` is taken as it is.
- An uncommitted edit that keeps a file's size and time is as invisible as it
  is to git.
- A lower policy layer with a tiny `min_confidence` silences one warning when
  only `require_all_checks_pass` is set.

**Transparency log**

- A kill, a CPU limit or a power cut during a write can leave half an entry.
  [OPERATIONS.md](OPERATIONS.md) has the repair. A kill can also leave a
  `.codeproof-*` file, as, rarely, can an interrupt (an empty one).
- `verify`, `scan` and others do not refuse to write a report over the
  `codeproof.toml` that they found by themselves.
- `verify-log` calls an empty log valid. Use a checkpoint to notice one that was
  emptied.
- A gate that is killed between logging and writing its decision leaves the
  decision in the log only.
- On a read-only mount an older decision stays at `--decision-out`. The gate
  exits 2 and logs nothing.
- Two gates that write to one path are not told apart.
- A key named in a field CodeProof does not know is reported, not refused.

**Static analysis.** Still credited, though the test cannot fail. (1.0.0-rc.15 closes the
local check under `gather(return_exceptions=True)`.)

- a subtest that only compares values it wrote itself, compares a value with
  itself through a helper (`n != n` too), or checks only behind an environment
  variable; whole tests of these kinds are credited or flagged under CP009;
- a loop over `as_completed` without `result()` when the check is a function
  inside the test, Java's `invokeAll`, and a local
  check under `gather(return_exceptions=True)`;
- tests that a `conftest.py` removes or marks while it collects them;
- doubles of Go's `testing.TB` with its exact signatures and empty bodies;
- a helper that asserts, where a parameter, a patch or a later assignment gives
  its name to something that does not;
- Kotlin's `runCatching { … }` whose result is kept and never read, or used in
  `map`;
- a check that a subtest gives to a thread pool without reading its result, and
  one that a row of a Go table runs in a goroutine;
- an empty `check` in a Python test file that a star import also brings in.

Still refused, though valid:

- Python, JavaScript and TypeScript subtests that can fail only by an expression
  on what the tested code gave (an index, a key, unpacking, a member of `null`);
- a subtest that gets its check from another test file, by an import that is
  not found there, through a global or by a change to the tested code;
- Playwright's `mergeTests`, fixtures from another file that give an object of
  page objects, `Cypress.Commands.addAll`, custom Chai assertions;
- a Go harness whose maker declares an interface as its result; a Rust
  `ExitCode`; a C# test that throws its own exception;
- a test that puts a stand-in in place and takes it out again by
  `s["swap"]()`, `f = s.swap`, `{ svc }` or a `@contextmanager` of its own.

Not flagged: stand-ins from another file, patchers started in a loop,
flexmock and mockito-python; a function that is only a docstring without a sign
that it should give something back. [RULES.md](RULES.md) has the rest.

**Outputs.** Credited, though that test may not have run:

- a test whose twin at the same path stands in a directory that git ignores,
  when a script or `make` starts the run;
- with node's `spec` reporter, whose output names no file, the exit code alone:
  such a test is `traced`, not `tested`;
- a merged report that has exactly the form and the counts of one run;
- a pytest subtest that calls `pytest.xfail()`, without `-v`, `-q` or JUnit XML:
  pytest then prints that the test passed.
- A subtest that failed as expected is not seen with `pytest -n 2 --dist=each -v
  -o verbosity_subtests=0`, which prints each test more than once.

Inconclusive, though the test ran:

- through `make`, `npm` or a script, a run that reports only paths that a
  package has too; a project that stands at a path like `/app` whose root test
  has such a twin; several packages in one `pytest` command, each with a
  configuration of its own. Name the package's path in a results file, or run
  the root from a command that says so;
- a pytest test that is marked `xfail`, names `subtests` or `subTest` and passes,
  if pytest's output shows no subtests, as without `-v`;
- titles that are put together by `concat`, `join`, `replace`, an enumeration or
  a table from a package; Rust modules that a macro or a feature declares;
- an xunit1 report without files where a class of the same name exists twice.

Said to be "never observed running", though it ran: a constant title with
subtests while tests of the same title are skipped elsewhere; and, with
`pytest -q -ra`, every test beside a skipped subtest. Use `-v`.
