# 1.0.0-rc.7: follow-up audit of rc.6

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.6. **rc.6 did not meet the criterion:** 11 high-severity defects were
confirmed. rc.7 fixes them. The fixes are new code, so the criterion stays
open until an audit of rc.7 finds no high-severity issue.

The number of highs from audit to audit is 7, 11, 19, 17, 17, 11. One lower
number is no trend, although this audit had one more auditor than the last:
ten of the eleven were in rc.5 already, and the audit of rc.5 missed them. One
(O4), and the Java form of another (O1), came with the fixes in rc.6.

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.6 (`0c503df`) and a binary built from it.
- **Severities fixed first.** The definitions are those of the
  [audit of rc.3](AUDIT_1.0_RC3.md#method), given to everyone unchanged.
- **Find.** Six auditors worked independently: execution surfaces (E), the
  acceptance layer twice (A, B), outputs (O), and static analysis in two
  parts, the assertions (S) and what surrounds them, such as tags, skips and
  suppressions (T). Every finding needed a reproduction next to a control that
  behaves correctly.
- **Verify.** A second agent per area, which had not taken part, got the claims
  in neutral words and wrote its own reproductions. **The severities below are
  the verifiers'.** Every claim was confirmed at least in part; the parts
  refuted are left out here. A verifier added one finding (X1).
- **Close.** Each finding is fixed with a regression test tagged
  `@req(CP-75)`, or listed as a limitation. The tests are in
  `tests/v100_rc7_{execution,acceptance,outputs,static,tags}_tests.rs`.

What was run for real: pytest, unittest, Node's own runner (22 and 24), Jest,
Vitest, Go with testify, Maven Surefire, Gradle, Minitest, RSpec and Cargo.
C#, Kotlin and NUnit output was written by hand in the form those tools are
known to print, or only CodeProof's own verdict was measured. Recorded outputs
are kept in `tests/data/rc7_outputs`.

## Findings

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high | A tag named `origin/main`, pushed by the author of a change, was taken for the branch: `--diff origin/main` compared the change with itself, found nothing, and a strict gate accepted a changed protected file. | Fixed: a name that can mean two commits, or that only a look-alike has, is refused. The Buildkite hook asks for branches in full. |
| E2 | high (low end) | Runs that only listed tests or found none to run passed: `pytest --collect-only` in `pytest.ini`, `jest --onlyChanged`, `vitest run --changed`, `node --test-name-pattern` with no match. | Fixed: by what the runner says and by what the command does. |
| E3 | medium | V8 coverage of a file rewritten by a loader that leaves no source map (jiti) was read at the wrong lines. Until now a documented limit. | Fixed: the length of the script that V8 measured has to be that of the file; else an error. |
| E4 | medium | `verify --affected`: a link from one member into another was no dependency. | Fixed. |
| E5 | medium | Mutation workers that use one port refused a valid suite, or counted a false kill. | Fixed: checked again alone. |
| E10 | medium | A results file in which every test was skipped did not count as a run without tests. | Fixed. |
| E6 | low | The API ignored `strict` beside `params`, and MCP unknown arguments. | Fixed: refused. |
| E7 | low | Some settings beside `[workspace]` were still dropped without a word. | Fixed: an error. |
| E8 | low | `verify --affected` that skipped every member did not say that nothing was verified. | Fixed: it does. |
| E9 | low | The end of an output above 1 MiB was cut, and the runner's sum with it. | Fixed: the beginning and the end are kept, and the middle is read for whether tests ran. |

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high | OpenTelemetry drops attributes and events above a limit (128 by default) and says so in the span. The count was not read: a forbidden tool call that had been dropped passed. | Fixed: what may have been dropped is inconclusive; a violation that is still visible fails. |
| A2 | medium | `[protect] paths = ["app/api/[id]/route.ts"]` was a pattern only, and the file of that name was not protected. | Fixed: it protects both readings, and a path that matches no file is named. |
| A3 | medium | Latency and cost were computed over the items that had a value, and the others left out. | Fixed: inconclusive; `n` and `missing` are recorded. |
| A4 | medium | `http://allowed\@evil.test/` was in scope for `allowed`, although curl goes to `evil.test`. | Fixed: a violation. |
| A5 | medium | The API took changed paths in forms that the CLI refuses, and they matched no protected path. | Fixed: one check for both. |
| B1 | medium | `export intelos` bound a report about one commit to whatever commit was checked out. | Fixed: it binds the commit that was judged; another one is inconclusive. |
| B2 | medium | `remediation --proposer-key` made a key id of any bytes, so an unreadable or a private key was "another key" than the approver's. | Fixed: public keys only. |
| B3 | medium | The key id that a report claims was kept although its signature did not verify, and `check-decision` went by it. | Fixed: `key_verified` tells them apart. |
| B4 | medium | `fleet report` took the report of another repository for this one's latest. | Fixed: subjects are shown and compared. |
| B5 | medium | `remediation` did not notice that the fresh decision had another base, so changed paths went missing. | Fixed: the commits are compared. |
| A6 | low | `eval model --model org/name --runner` failed over a missing directory. | Fixed. |
| A7 | low | `maximum` without `type` in an argument schema lets text pass, as in JSON Schema. | Documented. |
| A8 | low | Protected paths in another Unicode form were other paths. | Fixed. |
| A9 | low | An ICMP rule open to the internet was judged by the port allowlist. | Fixed: judged by itself; `--allow-open-icmp`. |
| B6 | low | The output of `policy resolve`, used as a policy, accepts what the layers escalate. | Documented, and the command says so. |
| B7 | low | `seal` signed over a broken seal; `monitor`, `compare` and `import aegisq` accepted margins and counts that make no sense. | Fixed. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | high | A test inherited by one class that passed was credited to the test of the same name in another class, which was skipped. For Java new in rc.6. | Fixed: a result of another class counts only if that class inherits the test. |
| O2 | high (low end) | Gradle's unnamed `[1] …` cases were counted against a class of the same name in another source set, or against a test that a tag excludes. | Fixed: the source set is read from the path, and what cannot be told apart is inconclusive. |
| O3 | high (low end) | A title computed in one file (`${op} works`) credited the literal title in a file that never ran. | Fixed: computed titles are followed; one that may be another's is inconclusive. |
| O4 | high (low end) | A Go file that Go leaves out (`_old_test.go`, a build tag, another system) was credited. New in rc.6. | Fixed: `go/build`'s rules are followed. |
| O5, X1 | medium | A testify suite run under another name than its own was never credited. New in rc.6. | Fixed. |
| O6 | medium | jest-junit: two suites in a file with a test of one name were inconclusive. New in rc.6. | Fixed. |
| O7 | medium | A guard such as `requireDocker(t)` before subtests that all skip counted as an assertion. | Fixed: a helper counts if its code can fail the test. |
| O8 | low | `compare` said nothing about fewer tests or lower coverage. | Fixed: noted, not a regression. |
| O9 | low | Vitest reports of two packages with equal relative paths were inconclusive. New in rc.6. | Fixed. |
| O10 | low | Credentials in test names were redacted in some places only. | Fixed. |
| O11 | low | RSpec's JUnit reports: computed titles and shared examples were not found. | Fixed. |
| O12 | low | A result line glued to printed text was lost. | Fixed for Go and Cargo. |
| O13 | low | Node's JUnit reports: a test with subtests was refused, and a failing `todo` was a failure. | The `todo` is fixed. A test with subtests is still refused, and documented: node's TAP names it. |
| O14 | low | Small things: a wrong schema version in a help text, an unsigned algorithm label, reports with fields that their digest does not cover. | Fixed; the README's Action example pins 0.39.0 until 1.0. |

### Static analysis: assertions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | high | An emptied helper was credited when another file, class or function had one of the same name that asserts. | Fixed: a call is judged by the definition it names. |
| S2 | high (low end) | A failing `expect` in an RxJS subscriber does not fail the test under Jest with jsdom. It was credited. | Fixed where the configuration shows jsdom. |
| S3 | medium | Tests that no runner runs were credited: `async def` without a plugin, files that pytest does not look for, a Kotlin `@Nested` class that is not `inner`. | Fixed (CP002), where the test command shows the runner. |
| S4 | medium | `assert send.called` beside a result was refused as testing the mock. | Fixed where it is read after a call into the code under test. |
| S5 | medium | Page objects outside a test directory were not test code. | Fixed for JavaScript and TypeScript: known by the test runner they import. Other languages: by path, as in rc.6. |
| S6 | medium | Spring's `MockRestServiceServer.verify()` was no assertion. | Fixed. |
| S7 | medium | Refused: JavaScript helpers that throw, default exports under another name, `orElseThrow(AssertionError)`, context managers that assert. | Fixed for default exports, for helpers whose name says that they check (`assert…`, `expect…`, `equal…`, `same…`) and for asserts in `__exit__`. The rest is documented. |
| S8 | medium | Credited: chains that only describe (`assertThat(x).as("price")`), Kotlin flows without a terminal step. | Fixed. |
| S9 | low | Further checks that cannot fail: `len(r) > -1`, `r in [r]`, a generator helper never run. | Fixed. |
| S10 | low | A Python class with thousands of bases took minutes. | Bounded; still not linear in the number of bases. |
| S11 | low | Every Java file of a package was judged against a copy of all the others. New in rc.6. | Fixed. |
| S12 | low | A secret behind U+2028 or a lone CR in a comment was missed. | Fixed. |
| S13 | low | An import of TestNG or JUnit 4 switched off the rule for private JUnit 5 tests. | Fixed. |

### Static analysis: tags, skips and suppressions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| T1 | high | A tag above a subtest (`t.Run("refund", …)`) bound to the whole test: the requirement was verified when that subtest was skipped or checked nothing. | Fixed: the tag is about that subtest, which has to run and to assert. |
| T3 | high (low end) | A set-up hook that always skips (`setUp`, `before`, a fixture, `SetupTest`) parked every test, and a requirement could still pass. | Fixed: each test it applies to is CP002, and the runner's own word on skips is read. |
| T2 | medium | Many requirements over many tests on one line took memory by the square. New in rc.6. | Fixed: bounded. |
| T4 | medium | Rust: results of several threads or tasks that are waited for and dropped kept their credit. | Fixed. |
| T5 | medium | testify's `AssertExpectations` and its like were no assertions. | Fixed where the test itself sets the expectations. |
| T6 | low | A `codeproof:ignore` behind code silenced the next line too, and prose that mentions one worked as one. | Fixed: `scan` names markers that cover nothing. |
| T7 | low | `proptest!` bodies were not looked into. | Fixed. |
| T8 | low | Go checks under conditions that never hold, on a `testing.T` made by hand, or in a suite without tests, were credited. | Fixed. |
| T9 | low | Assertion libraries that were not known: testscript, analysistest, go-testdeep, Roslyn's verifiers, RuboCop's, Playwright for .NET, and others. | Fixed. |
| T10 | low | A list of requirements that goes on over a second comment line was lost without a word. | Fixed. |

## What the reviews of the fixes found

Independent reviewers attacked the fixes in up to five rounds per area, each
against rc.6 as the measure. Their severities use the same definitions.

| Round | Execution, acceptance | Outputs | Tags, skips | Assertions |
| --- | ---: | ---: | ---: | ---: |
| 1 | 2 high | 2 high | 0 high | 1 high |
| 2 | 0 high | 1 high | 0 high | 2 high (both in rc.6 too) |
| 3 | | 1 high | 0 high | 2 high |
| 4 | | 2 high | 1 high | |
| 5 | | 3 high | | 4 high |

**The rounds did not run dry, and the cause was one kind of change:** rc.7 had
begun to credit evidence that rc.6 refused, and each round found another way to
earn that credit without a check, or for a test that did not run. After the
last round these credits were withdrawn, not guarded once more. rc.6's answer
is back for:

- node's tests beside another runner that names its own, tests with subtests in
  a JUnit file of node, and tests whose innermost subtests were all skipped;
- a testify or gomock mock on which the test itself expects nothing, and checks
  in the hook of a base suite;
- Python asserts in constructors and `__enter__`; records of a mock that are
  read before the code under test ran; containers that only the test's own
  helpers filled;
- JavaScript throws in functions whose name does not say that they check;
- files known as test code only by what they import, except in JavaScript and
  TypeScript, and only by a directory that packages of a product have too
  (`testing`, and `spec` or `test` below the top);
- `orElseThrow(AssertionError)`.

So some valid tests are refused as they were in rc.6. [RULES.md](RULES.md) and
[RUNTIME_EVIDENCE.md](RUNTIME_EVIDENCE.md) say what to write instead.

The first fixes also refused valid tests: about 135 on 21 Python packages.
That was corrected. On 26 published packages rc.7 reports 31 findings that rc.6
does not, and 147 of rc.6's are gone; the gone ones were not read one by one.
Seven of the new ones are on valid tests of sqlalchemy, whose test helpers call
functions in a directory `testing`, or that carry very long decorators.

**Closure.** The reviewer of the outputs repeated the cases of the last round and
variants of them, with about 535 random projects, after the withdrawal. All are
closed, and no requirement was found that rc.7 credits and rc.6 refuses although
its test did not pass. Two valid cases that rc.6 credits are refused, and
documented: an heir and its base in one file beside a class of that name in
another, and, on node's console, a test with subtests whose name a skipped
subtest of another test has.

The reviewer of the assertions did the same, on 30 published Python and 10 Go
packages as well. The cases of the last round were closed but for one: a package
of the product called `spec`, `specs` or `test` still counted as test code
(medium). That is corrected, as is a JavaScript name that starts with `should`
(low). No reviewer has looked at these two corrections. The other ways found to
pass a check that says nothing are contrived or low, and documented in
[RULES.md](RULES.md): a Go `.On(…)` that never runs, or is taken back;
`AssertNotCalled` of a mock that the code never gets; an `__exit__` that asserts
its own state only; `!= None` said of a mock's record.

Tests that rc.6 did not see at all, because a decorator of theirs has `fixture`
in its text, are judged now, and a few valid ones are flagged as they would be
without that decorator (9 in those 30 packages). In alembic 29 findings are new
on valid tests: rc.6 credited them for a function of the same name in another
file.

## Known limitations

Those of the [audit of rc.5](AUDIT_1.0_RC5.md#known-limitations) still hold
unless a finding above closes them. New or more exactly known:

**Execution**

- Buildkite: when the branch that the `base` setting names is gone on the
  server and a tag of that name exists, the tag is used. `refs/heads/…`
  avoids it.
- Not seen as a run without tests: Node's `dot` reporter, a dry run set in
  `.mocharc` or `.rspec`, workspaces whose packages only run `node --check`, a
  Node test whose only subtest is skipped, and echoes of yarn 1, which prints
  no script names. `mvn -q -DskipTests` counts as one, even if another plugin
  ran tests without a word.
- V8 coverage of a loader whose output happens to have the file's length, and
  LCOV that `c8` made of such a run, are believed.
- Links that git does not track are no dependency between members.

**Outputs**

- Plain `go test`, Jest, Vitest and Mocha print at most a number of skips.
  When it does not show which test was skipped, the requirement stays
  `traced`. Use `-v`, `-json` or a results file.
- Node's spec reporter: a test that is not listed at all, or a skipped one
  with a line break in its title, stays `traced`.
- In a JUnit file from Node, a test with subtests is not credited, nor is a tag
  on one of them. TAP names it.
- Node's `spec` and `junit` output beside another runner that names its tests
  is no evidence. TAP, or a results file for each runner, is.
- A test whose innermost subtests were all skipped is not credited for an
  assertion in a subtest around them.
- When two classes of one name in different files have a test, the pass of a
  class that inherits it counts for neither.
- A Go subtest made inside a helper that the tagged line calls is judged by
  the whole test.
- Gradle classes that mix parameterised tests with `@RepeatedTest` or
  `name=` are inconclusive, and `@TestFactory` results that have display names
  only are not matched.
- Two Go files with one test name, of which the version of Go decides, are
  inconclusive when the version is not known.

**Static analysis.** Still credited, though the test cannot fail:

- a parameter or receiver of unknown type is judged by the name of what is
  called on it;
- a test under a decorator that swallows its `AssertionError`, and a generator
  helper whose result is kept and never iterated;
- an `expect` in an RxJS subscriber where jsdom is set in another way (an Nx
  preset, Karma, the default of Jest before 27), or in a `tap` of an
  observable that is kept in a variable;
- Rust join results of which only the number is read;
- some one-line checks of libraries that hold whatever is given to them, such
  as `be.Nonzero(t, 1)` or `td.Ignore()`, and a mock that only the test calls
  in Go ([RULES.md](RULES.md) lists them).

Still refused, though valid: mocks whose expectations a helper or `SetupTest`
sets, checks in a helper that is given the mock, asserts in `__enter__`,
JavaScript methods that throw, containers that a fixture or a test client
fills, and Rust helpers that take a type parameter. Set-up hooks that are not followed are listed under CP002 in
[RULES.md](RULES.md).

A file or package of unusual shape can still take time by the square: a class
of thousands of bases, chains of thousands of calls in one statement, and Go or
Ruby packages of thousands of files.

**Acceptance layer**

- Text that a length limit of OpenTelemetry cut leaves no mark in the trace.
- `remediation` in CI needs the commits that the original gate compared: with
  a shallow clone, or after a rebase or a forced push when the base has moved
  too, it is inconclusive until the gate runs with the original base. History
  shows commits, not contents: a base that holds a squashed or cherry-picked
  copy of the change still hides it if the original commit is in the clone.
- Without `--evidence-key` the gate checks no signature and records no key.
- `fleet`: a report of a repository that is not in the list is only shown.
- Keyrings and packs use the first key of a file only.

## Summary

| Area | Findings | High | Medium | Low |
| --- | ---: | ---: | ---: | ---: |
| Execution (E) | 10 | 2 | 4 | 4 |
| Acceptance (A, B) | 16 | 1 | 9 | 6 |
| Outputs (O, X1) | 15 | 4 | 4 | 7 |
| Static, assertions (S) | 13 | 2 | 6 | 5 |
| Static, the rest (T) | 10 | 2 | 3 | 5 |
| **Total** | **64** | **11** | **26** | **27** |
