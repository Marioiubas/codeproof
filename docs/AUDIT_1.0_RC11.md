# 1.0.0-rc.12: follow-up audit of rc.11

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.11. **rc.11 did not meet the criterion:** four high-severity defects
were confirmed. rc.12 fixes them. The fixes are new code, so the criterion stays
open until an audit of rc.12 finds no high-severity issue.

The number of highs from audit to audit is 7, 11, 19, 17, 17, 11, 9, 7, 8, 4.
None of the four came with rc.11; each is in rc.10 as well, and earlier audits
missed them. The verifiers put three of them at the lower edge of "high"; T1 is
the clear one. B8 stands just below the line and was fixed like a high.

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.11 (`f13b709`) and a binary built from it, with
  binaries of rc.9 and rc.10 beside it to tell old defects from new ones.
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
  `@req(CP-79)`, or listed as a limitation. The tests are in
  `tests/v100_rc12_{accept,log,runs,match,static,tags}_tests.rs`.
- **Review.** Each set of fixes was attacked by an agent that had not written
  it, in one to three rounds; then two agents attacked the joined branch, one
  the static analysis and one runs, evidence and the gate, each from start to
  finish and against rc.11.

**Departures from the rules.** Some agents ran read-only commands in the main
checkout or listed names in caches outside their folder; a few runs had no cache
folder of their own; one redirect wrote to a file in `/tmp`, which was deleted.
The permission rules refused a few commands that would have deleted or moved
files; none was run in another way.

## Findings

"With a limit" means that the reported case is closed and that related forms
still pass, or have a note only. Each such limit is named under
[Known limitations](#known-limitations).

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| B8 | medium (upper end) | `eval compare` and `codeproof monitor` counted an error of the baseline as its wrong answer, so 80 failed requests hid a real regression, without a word. Named in the [audit of 0.22](AUDIT_0.22.md) and built by half then. | Fixed: such an item is taken both ways, and the result is inconclusive where it decides. Also for empty answers that were cut off. |
| A1 | medium | A probe of `[infra]` was judged on what an earlier one, still running, printed. | Fixed: a file for each attempt; one that times out is stopped with its process group. |
| A2 | medium | A remediation report passed when neither decision was strict, and a strict gate took it. | Fixed: the report says it, and a strict gate that asks for remediation refuses it. |
| B3 | medium | `eval model` said that its settings were recorded; they were not, nor was a system prompt that held the answers. | Fixed: recorded, and the gate warns of a system prompt. |
| B6 | medium | `verify-log --witness-key` without `--witnesses` read no key and said `VALID`. | Fixed: each key is read, and the result says how many signed. |
| A3, AQ1–AQ4 | low | A `failures` field that is no list or is there twice; Terraform's `forget`; summaries that contradict their findings; look-alike names of tools; Prusti and Kani logs that were cut. | Fixed. |
| A4 | low | A document advised a rule on `static.*` that can never pass. | The document is corrected. |
| B1, B2 | low | At levels of 99.9 % and more with few items, the interval of rc.11 is off its rate by up to 1.3 % of it, and one more win can make a verdict worse. New in rc.11. | Documented with the worst cases; none at 80, 90, 95 and 99 %. |
| B4, B5, B6b, B7 | low | A line end in an API key; an older pack; an approval by nobody; `~/.curlrc` and proxies. | Fixed. |

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high (low end) | `pytest -q` that ends itself with exit code 0 after a failed test passed. It prints no header, so nothing showed that a run had begun. | Fixed, with a limit: a missing sum is told wherever the options and the configuration say that one is due. |
| E2 | medium | `codeproof remote` judges by the exit code alone, and a strict gate said nothing of it. | A limitation, and a warning of the gate. |
| E3 | medium | The MCP tool `suggest_fixes` was called read-only and could run tests. | Fixed. |
| E4 | medium | A mutant counted as killed by any exit code, so a score could be 100 % without a failed test. | Fixed: a kill needs a failed test or an error that ends a run. |
| E5 | low to medium | `exit $r &` and `py\test` were read as "the exit code is passed on". | Fixed. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | high (low end) | `pytest tests ../b`: the pass of a neighbour's test of the same file and name was credited to the skipped test here. The forms with `unittest -s ../b` are new in rc.11. | Fixed, with a limit: the name has to be the project's only, or enough tests have to pass under it. |
| O2 | low to medium | A test that printed what an inner `unittest -v` said gave credit to tests that did not run. The level is new in rc.11. | Fixed. |
| O5 | low to medium | An old copy of a test in a directory that git ignores, named by the command, was credited. | A remark. |
| O3 | low | The test command was shown with its passwords. | Fixed, with a limit: by the names of variables, options and headers. |
| O4 | low | A result with a whole path had a remark that was not needed. New in rc.11. | Fixed. |

### Static analysis: assertions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | high (low end) | JavaScript: `.catch(console.error)` and other named handlers drop the failure of an assertion, and the test had full credit. | Fixed, with a limit: a handler from another file is a limitation of the requirement. |
| S2 | medium (upper end) | A Java test of nothing but its own Mockito mock was not reported, against the README. | Fixed: `CP013` reads Java. |
| S3 | medium | Methods of a Python class that is a `TestCase` through another class were not seen as tests. | Fixed. |
| S4 | medium | Python overrides that call `super().test_x()` were refused. | Fixed: they earn what the test above does, where nothing around them replaces it. |
| S6j | medium | Java's keyword `assert` was no assertion. | Fixed: it is one where the build leaves it on, always with a limitation. |
| S5 | low to medium | A Kotlin mock of a set-up method that the test itself calls. | Fixed. |
| S6 | low | `{ only: true }`, `test.step`, `assert [x]`, `.exceptionally`, `not.toThrow` on an async function. | Fixed. |

### Static analysis: tables, tasks and valid tests

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| T1 | high | A mapped test that is skipped was left out of its requirement if another test has the same tag: `describe.todo` without any trace, any other skip with a suppression. The strict gate accepted. | Fixed: the requirement stays at `traced`, and names the test. |
| T2 | medium | A C# helper that gives a task was credited though nobody waits for it. | Fixed; tried on test cases only, as there is no C# code on the machine. |
| T3, T4 | medium | Valid Rust tests with helpers under `#[cfg(test)]`, and Go helpers named `Test…`, were refused. | Fixed. |
| T7 | medium (low end) | Assertions of `serde_test`, `itertools` and others were none. | Fixed: of declared dependencies, judged by what they are given. |
| T7b | low to medium | Go's `wg.Go(…)` without `wg.Wait()`. | Fixed. |
| T5 | low | Rust assertions on elements of a table. The verifier could not reproduce it; one of two forms does. | Documented; the first fix credited tests of their own values and was taken back. |
| T6 | low | A Rust field that the test has just set. New in rc.11. | Fixed. |

## What the reviews of the fixes found

| Area | Rounds | High-severity defects that a fix brought in | Highs of rc.11 that a fix had left open | Medium |
| --- | --- | --- | --- | --- |
| Acceptance and skipped tests | 2 | none | none | 6 |
| Transparency log and evaluation | 1 | none | none | 2 |
| Runs | 2 | none | 2 | 7 |
| Whose result it is | 2 | 1 | 2 | 6 |
| Assertions | 2 | 3 | none | 5 |
| Tables, tasks and valid tests | 3 | 3 | none | 8 |
| Speed of the test suite | 1 | none | none | none |
| The joined branch | 1 | none | none | 5 |

None of them is left in the branch. **All seven that fixes brought in gave
credit where none was due:** each rule that spares a valid test a finding is also
a way to pass for a test that checks nothing. The rules were narrowed to
what is surely right, so some valid tests are still refused.

**The corrections after the last round** of a set were read in the review of the
joined branch, and those after that review (about 600 lines of source) in one of
their own. It found no high and five mediums, all of them brought in by these
corrections: a suite of a wrapper that ran was refused, a call that declared no
test had the pass of its namesake, a directory that a Makefile sets under a
condition was taken for this one, a file that is sourced led to a refusal, and
Python classes that extend `dict` or `Generic[T]` were taken for mocks. All five
are corrected, with tests.

**A review of those five corrections** found no high and five mediums again: the
first four had been closed for the reported cases only, and one gave credit to a
suite that did not run when another of its name did. The four were then done
over by one rule each instead of by cases: suites of a wrapper go through the same
matching as those of `describe`; every other call of a title is one that can be
its test; and a directory is followed through functions, sourced scripts and `cd
-` instead of being guessed from the words of a text.

**A third review**, of these rules, found no high and five mediums. Three were
runs that were refused although they happened: two verbs of one path in RSpec, a
`describe` whose tests a shared function declares, and wrappers that change the
title of a suite. Two were credit that rc.11 gives as well: a shell function that
is declared twice, under a condition, and a suite with the same words as a test.
The first and the last two are corrected, with tests. A rule for the shared
function was written, and a fourth look found that it gave credit to suites that
did not run; it was taken back. That case and the wrappers that change a title
are among the limitations: both refuse, and neither gives credit. What the fourth
look found besides, on shell functions and on results that are there twice, is
corrected and was tested with its examples, and not reviewed again.

**What was thrown away.** A first version took an element of a table for a value
of the tested code (T5) and credited tests that compare their own tables. It was
taken back.

## Accuracy figures

Of 2,035 labelled cases ([ACCURACY.md](ACCURACY.md)); 18 of them, on Java mocks,
are new and were written together with the rule:

| | rc.11 | rc.12 |
| --- | --- | --- |
| Defects found | 709 | 718 |
| Defects missed | 338 | 338 |
| Valid code flagged | 120 | 120 |
| Valid code passed | 889 | 898 |

In real code (about 55,000 tests of Go, JavaScript, Python and Rust in the
packages on the machine) no finding is new against rc.11, and about 400 are
gone; those that were read are of tests that can fail. The external held-out
corpus is still empty, so there is no figure from code that the authors did not
choose.

**Speed.** Release builds, one after the other, processor time of `scan` on real
code: Python 5 % more than rc.11, Rust 0 to 21 %, Go 17 %, this repository 3 %.
The last check before the release found a case that rc.12 had brought in: with
more than 512 loops of one title in a file and many calls through a wrapper,
`verify` took minutes. It is fixed, with a test of its growth.

## Not covered

Brokered mode; real Docker and ComputeMesh; Windows and macOS other than in CI;
other versions of git; real Jest, Vitest, Playwright, Mocha, QUnit, tape, .NET,
RSpec, Maven, Gradle, Mockito, MockK, tox, nox, Turborepo and Nx (their output or
sources were written by hand); KMS and PKCS#11; catalogues over https;
`eval serving`; Backstage; `fleet`; fuzzing; OIDC and tenants; the gate through
the API; a log whose writer is killed.

## Known limitations

Those of the [audit of rc.10](AUDIT_1.0_RC10.md#known-limitations) still hold
unless a finding above closes them. New or more exactly known:

**Acceptance**

- An entry of `tests` that matches no test, beside one that does, and a tagged
  test in a path that is excluded, do not lower the level. Both are settings:
  protect `codeproof.toml`.
- What a probe starts in a session of its own (`setsid`) outlives its time limit.
- `gate --log-checkpoint` does not look at witnesses.
- Reports of `eval model` up to rc.11 do not say that an answer was empty or cut
  off. A system prompt that a runner sends by itself is not seen.
- A verdict of `eval compare` that an earlier release wrote stays as it is.

**Execution**

- A crash of a quiet run is not seen if the output goes to a file that is not
  shown or is added to, if a script or a recipe with `@` starts it, or if a tool
  glues the next line to the points (tox, nox). The level is `traced`, with a
  limitation except in the last case.
- Plain `go test` says `ok` of a package that ends itself with
  `syscall.Exit(0)`; `go test -v` shows it.
- A healthy run is refused if a `conftest.py`, a plugin or a configuration above
  the project takes the sum away, or for a loop over members.
- A mutant that a test notices only because the source is not as it was (a hash
  of the file) counts as killed.

**Outputs**

- Two remarks do not stop a strict gate: on a command that starts the tests
  through a program that is not read, and on one that is put together when it
  runs. An `eval "$(…)"`, or a file named
  `activate`, that changes the directory, leaves no remark at all.
- A plugin that runs a test several times, or a `conftest.py` that collects from
  elsewhere, is not seen where results are told apart.
- A secret under a name that does not tell, or given by its place
  (`curl -u user:pw`), is shown with the command.

**Static analysis**

- A stand-in from another file that a Python override hands on is seen only where
  its fixture is; one of a mixin, a double written by hand and an object with an
  attribute put in its place are credited, as in a direct test.
- A handler that a function makes (`.catch(logIt("x"))`) is credited.
- Java: patches of the build that turn assertions off are read from the files of
  Maven and Gradle only.
- Rust: an asserting closure that a helper puts in a list and gives back, or that
  another closure calls, is credited though the test drops it.
- Go: a struct with an embedded pointer that a helper fills is still refused;
  a chain of more than four functions is not followed.
- JavaScript: a call through a wrapper that declares nothing is credited with the
  pass of another test of the same title when the title stands in a variable
  (`now(T, …)`), when the other test stands in a loop inside a named function,
  and in a loop in another language.
- JavaScript: a call of the same title that declares no test (`log.group("pays",
  …)`) takes the credit from a wrapped test that ran. Two suites of one title in
  two files are not told apart by a result that names no file.
- JavaScript: a wrapper that changes the title of its suite
  (`forEachDb("store", …)` makes `store pg`) is not known by it, and a tag over
  it keeps the level at `traced`. So does one over a suite, also a plain
  `describe`, whose tests a function declares (`describe("store", () => {
  contract(); })`). Put the tag over the tests themselves.
- Many tests of one title under a tagged suite of a wrapper are matched twice, and
  the matching of one title grows with the square of its tests: some seconds for
  800 of them. A test with very many words in its name takes up to three times as
  long as in rc.11.
- Ruby: a shared example of another file is not looked at when a suite of a
  wrapper has the same titles.
- Ruby: a suite of a wrapper that did not run is credited when one of the same
  title, put together when it runs, has a test of the same name and passed. A
  tag on a call whose first text is not in the results (`response "201", …`), or
  that is around `run_test!` only, keeps the level at `traced`.
- A directory that is one or the other by a condition is inconclusive also where
  the run was here. One that comes from the output of a command or from the
  environment leaves a remark, as do results that name no file (TAP). An alias, a
  `trap` and a command that is named by a variable (`$GO ../b`) are not followed,
  and a run that they lead away has no remark.
- Makefiles: the lines of a recipe under `ifdef` are all taken to run, and a
  variable that is set without `export` before `make` is taken to reach it. Where
  one of them leads to a member beside with the same test, a run here is refused.
- A closure that a helper drops is not reported when Rust gives it in a struct of
  the project written as `crate::Plain { … }`, or when a parameter within a Go
  helper has its name.
