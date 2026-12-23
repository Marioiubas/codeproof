# 1.0.0-rc.6: follow-up audit of rc.5

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.5. **rc.5 did not meet the criterion:** 17 high-severity defects were
confirmed. rc.6 fixes them. The fixes are new code, so the criterion stays
open until an audit of rc.6 finds no high-severity issue.

The number of highs from audit to audit is 7, 11, 19, 17, 17. That is not a
trend towards none, and nobody should read this record as evidence that few
are left. Most of the findings are older than rc.5; earlier audits missed them.

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.5 (`17f3220`) and a binary built from it.
- **Severities fixed first.** The definitions are those of the
  [audit of rc.3](AUDIT_1.0_RC3.md#method), given to everyone unchanged.
- **Find.** Five auditors worked independently: execution surfaces (E), the
  acceptance layer (A), outputs (O), and static analysis in two parts, the
  assertions (S) and what surrounds them, such as tags, changes and
  suppressions (T). Every finding needed a reproduction next to a control that
  behaves correctly.
- **Verify.** A second agent per area, which had not taken part, got the claims
  in neutral words and wrote its own reproductions. **The severities below are
  the verifiers'.** Every claim was confirmed at least in part; the parts
  refuted are left out here. A verifier added one finding (V1).
- **Close.** Each finding is fixed with a regression test tagged
  `@req(CP-74)`, or listed as a limitation. The tests are in
  `tests/v100_rc6_{execution,acceptance,outputs,static,static1,tags}_tests.rs`.

What was run for real: Python, node (Jest, Vitest, Mocha, tsx), Go, Java with
Maven, Minitest, Dafny and TLC. C#, Kotlin, RSpec and Rust output was written
by hand in the form those tools are known to print, or only CodeProof's own
verdict was measured. The outputs that were recorded from real runners are
kept in `tests/data/rc6_outputs`.

## Findings

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high | V8 coverage of a file that a loader had rewritten (tsx, `--experimental-transform-types`) was read at the offsets of the file on disk: a changed function no test calls stood there as executed. | Fixed: mapped back through the source map that Node keeps; without a usable one, an error. |
| E2 | high (low end) | A run in which no test ran passed, for node, Minitest, Mocha, Jest, Vitest, Maven, Gradle and pytest behind `\|\| true`. Only Cargo, Go and plain pytest were known. | Fixed: any runner's explicit zero makes the run inconclusive. |
| E3 | high (low end) | `verify --affected` passed with nothing run when the change was in a file no member owns: shared data, `pytest.ini`, a lock file. | Fixed: such a change reaches every member. |
| E4 | medium | With several merge bases, the Buildkite plugin and the Action compared with one that could hide what the change brings back. New in rc.5. | Fixed: then the base itself is used. GitLab chooses its own; documented there. |
| E5 | medium | HTTP and SQLite contracts ran on the host in brokered mode. | Fixed: skipped, as in isolated mode. |
| E6 | medium | Requirements, thresholds, contracts and a test command beside `[workspace]` were dropped without a word. | Fixed: an error. |
| E7 | low to medium | Of two coverage runs at once in one directory, one used the report that the other put back. | Fixed: the second one ends with an error. |
| E8 | low | A run that was killed lost the coverage report it had set aside. New in rc.5. | Fixed: it stays on disk, and the next run puts it back. |
| E9 | low | A `coverage/` directory with only an HTML report gave "0 of 0 lines". | Fixed: an error that says what to set. |
| E10 | low | An HTTP contract waited for its whole time limit on an open connection, and took `100 Continue` for the answer. | Fixed. |
| E11 | low | `scan --diff HEAD`, which the pre-commit hook runs, failed before the first commit. | Fixed: everything is new then. |
| E12 | low | The GitLab, pre-commit and README examples pin v0.39.0. | Left until 1.0: a release candidate is no default. |
| E13 | low | The API ignored a misspelt parameter of `scan` and `verify`. | Fixed: refused. |
| E14 | low | A SQLite query that starts with `-` was taken for an option of `sqlite3`. | Fixed. |

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high | Tool calls and arguments of a trace were lost where common instrumentations keep them: OpenInference gives a tool's definition where its arguments were read, some models use one call id for every call, older layouts were not known. A forbidden call, or a canary in an argument, passed. | Fixed: read wherever the known ones keep them; what cannot be read makes the contracts it affects inconclusive. |
| A2 | high | A TLC log whose lines have a prefix, a colour or `-tool` marks was a proof although it reports a violation. | Fixed: a violation counts wherever it stands. |
| A3 | high | A firewall rule whose access, direction or source is known only after apply passed. | Fixed: judged at its worst. |
| A4 | high | A short question beside a shared system prompt was not compared with the corpus, although it stood there word for word. New in rc.5. | Fixed: the length that counts is the question's. |
| A5 | high (borderline) | A change could replace the key that approves it, a revocation list, the key ring or the log, when these are kept in the repository. | Fixed: those that the change touches are read from the base. |
| A6 | medium | Evidence about infrastructure, OPA and Kyverno names no commit, so old evidence passed a strict gate for new code. | Fixed: `--commit`; without it a strict gate leaves them unresolved. |
| A7 | medium | Dafny's `--json-diagnostics` lost the warnings that make its text output inconclusive. | Fixed. |
| A8 | medium (low end) | `--max-age-days` took the date a report was converted for the date of its scan. | Fixed. |
| A10 | medium | A misspelt `--slice-by` compared no slices, and passed. | Fixed: inconclusive. |
| A11 | medium | An empty OPA list of what is *right* was a pass. | Fixed: inconclusive. |
| A13 | medium | `evidence` and `seal` dropped the mark that a report was made with uncommitted changes. | Fixed: it is kept, and a strict gate refuses such a report for another tree. |
| A9 | low | `[protect]` missed a path in other letter case, which is the same file on macOS and Windows. | Fixed: letter case does not count. |
| A12 | low | Large numbers were compared after rounding; copies of one run counted as many; a quoted SMT symbol hid an answer; a Kyverno summary with failures and a list without; clouds that are not judged were not named. | Fixed. A Dafny log does not show `--filter-symbol`; documented. |
| A14 | low | `monitor` compared a second check of the same id with the first one's past. | Fixed: compared one by one. |
| A15 | low | A repeated report of one environment stood in for another one's when both use one subject name. | Fixed: each needs a report of its own, by name. |

In the tests, A13 to A15 are called S1 to S3.

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | high | As many passes as tests with a name was taken for each of them having run. One test can have them all: a suite shared by two stores, subtests, a repeated run. The one that was skipped, or never built, was verified, and a strict gate accepted it. | Fixed: results are never counted against tests. What the output does not tell apart is inconclusive; Cargo manifests, Go build constraints, declared packages and suites are read to tell more apart. |
| O2 | high | A test passed whose every subtest was skipped, in Go, node and pytest. | Fixed: not credited, unless the test asserts something itself. |
| O3 | high | A result of `mysql.StoreTest` counted for `mongo.StoreTest`, which was skipped. The same in C#, Ruby and pytest's XML. | Fixed: the package decides, also which class inherits a test. |
| O4 | high (low end) | With two reports of one run, the second one's result went to a test of the same name that did not run. New in rc.5. | Fixed with O1. |
| O5 | high (low end) | The result of a test CodeProof does not know, made by a macro or in an excluded file, went to the only known one with its name. | Fixed: crates, module paths and files are held against it. |
| V1 | medium | With a separator of its own in jest-junit, a pass and a skip were swapped between two suites. | Fixed: suites are compared part by part, whatever joins them. |
| O6 | medium | A test that prints `--- PASS: TestRefund` claimed a pass for another. | Fixed for Go, where the real result is there too. Elsewhere a test that forges its runner's lines can still do it; documented in the README. |
| O7 | medium | Credentials in the names of parametrised tests stood in the report. | Fixed: redacted; the names stay distinct. |
| O8 | medium | Two Maven modules with a class of the same name were not told apart. New in rc.5. | Fixed: by where the report lies. |
| O9 | low | What lies behind a symbolic link that leaves the repository is not in the input digest. | By design; now also said in EVIDENCE_INTEGRITY. |

### Static analysis

**Assertions**

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | high | A supertest request with `.expect(200)` that is neither awaited nor returned is never sent. The test passed and was verified. | Fixed: no credit, CP003. |
| S2 | high | Assertions in the callback of a `Mono`, a `CompletableFuture` or an Rx stream that nobody waits for were credited, though their failure goes nowhere. | Fixed: no credit. |
| S3 | medium | JUnit tests that never run, such as a Kotlin `= assertThrows { }`, a private method or an inner class without `@Nested`, were credited when there were no results. | Fixed: reported as skipped, CP002. |
| S4 | medium (low end) | The same for pytest classes with `__init__`, another name or `__test__ = False`. | Fixed: CP002. |
| S5 | medium | `from pytest import raises` and other imported names were not known as assertions. | Fixed: names are resolved by import. |
| S6 | medium | A correct test that notes in a flag that something was thrown was refused. | Fixed. |
| S7 | medium | Assertions of chai as a namespace, Testing Library, Cypress, Selenide, Kluent and others were not known. | Fixed. |
| S9 | medium | Checks that check nothing were credited: `assertTrue(x, 100)`, `pytest.raises(E)` as a statement, `raises(Exception)` around an assertion. | Fixed. |
| S8 | low | A helper that asserts, called without `await` in JavaScript, was no longer mentioned. New in rc.5. | Fixed. |
| S10 | low | Many tables in one file took time in the square of their number. | Fixed: linear. |
| S11 | low | A stub in `src/api/tests/route.ts` was taken for test code. | Fixed. |
| S12 | low | `assert ready()` was refused when a class in the file has an async method of that name. New in rc.5. | Fixed. |

**What surrounds them**

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| T1 | high | When a test is commented out or deleted and its `@req` line stays, the next test took over the requirement, and it was verified. In all eight languages. | Fixed: a tag belongs to the test that its comment touches. One that belongs to none is named. |
| T3 | high | A shared helper whose assertion was commented out, or that returns at once, still gave its callers credit. | Fixed: a helper is judged by the assertions that can be reached in it. |
| T4 | medium | `scan --diff` said that findings of a moved submodule were there before. | Fixed: compared with the files it had. |
| T5 | medium | Go subtests given as functions, `t.Run("a", testA)`, were taken for empty. | Fixed. |
| T6 | medium | testify's `ErrorAssertionFunc` and the like, as gotests writes them, were not known as assertions. | Fixed. |
| T7 | medium | `req: REQ-1.2` was cut to `REQ-1` and verified that. | Fixed; `doctor` names an id that no tag can hold. |
| T8 | medium | A Go table filled through a pointer in another file was taken for empty. New in rc.5. | Fixed. |
| T13 | medium | A package whose `TestMain` never calls `m.Run`, or drops its result, was credited. | Fixed. |
| T15 | medium | Rust join handles and C# exceptions that are caught and not looked at were credited. | Fixed. |
| T16 | medium | wiremock, mockito, expect-test, goldie, httpexpect and others were not known as assertions. | Fixed. |
| T9 | low | A misspelt rule in `codeproof:ignore(…)` without brackets silenced every rule. | Fixed. |
| T10 | low | A method or closure with the name of a helper that asserts got its credit. | Fixed for the forms reported. |
| T11 | low | `#[cfg(all(test, …))] mod checks;` was taken for production code. | Fixed. |
| T12 | low | One skipped subtest beside one that asserts gave "assertions: 0". | Fixed: the text and the count. |
| T14 | low | Thousands of empty tables in a Go file took more than linear time. | Fixed. |

T2 is E3, found by both auditors and counted there. T15 and T16 were
suspicions of an auditor that the verifier confirmed.

## Review of the fixes

Before release, six independent reviewers (agents: one each for execution and
outputs, two for the acceptance layer, two for static analysis) attacked the
fixes above, with rc.5 for comparison. Together they confirmed 69 more defects:
13 high, 36 medium and 20 low. Many were in the fixes themselves; the others
are older than rc.5 and had been left open by them. All are fixed with
regression tests; what a fix does not reach is listed below as a limitation.
Most of the reproductions were re-run against the corrected build. **No
reviewer has looked at the corrections.**

**Execution** (12: 2 high, 7 medium, 3 low)

- *Coverage that a source map hides.* A line inside one long token, and a
  one-line function that no test calls, still counted as executed under tsx.
- *Runs over several packages* were called empty when one of them has no
  tests, and long Maven output lost the count.
- A TypeScript module with types alone made the whole coverage report an
  error. Reports that were set aside were merged by `c8 report`; they now lie
  below `.codeproof`.
- `verify` through the API or MCP passed for the root of a workspace while a
  member failed. It is refused: name a member.
- A shared `.md` file that is data reached no member.

**Outputs** (13: 4 high, 6 medium, 3 low)

- *A build tag given to `go vet`* let `go test` have it too, and an
  integration test that was never compiled was credited.
- *One class in two source sets* of a Gradle or Maven module: the one that did
  not run got the pass.
- *Subtests all skipped* still passed when an assertion stood in a closure
  that only they call, or when pytest's lines for them were hidden.
- *Titles made in a loop* credited a file that never ran.
- Refused although valid: suites with computed names, Kotlin classes without a
  body, pytest files with `importorskip`. Matching 400 crates took more than a
  minute; it takes less than a second.

**Acceptance layer** (19: 2 high, 7 medium, 10 low)

- *A failing policy check could be hidden.* Adding `deploy_prod.yaml` gave the
  failing `deploy/prod.yaml` another check id, and a rule on the old id
  accepted the change. Checks whose names collide now share the id, so a rule
  judges all of them.
- *A tool call in LiteLLM's raw answer*, kept as Python text, was not read,
  and a forbidden call passed.
- *Keys and logs behind a chain of links or in a submodule* could still be
  replaced by the change under review.
- *Untracked source in a submodule* was not among the uncommitted files.
- Refused although valid: evidence from a tree in which a file was written
  after `verify`, live `kubectl get` output, the traces of OpenInference for
  Anthropic and for OpenAI's Responses API, and Google ADK's parallel tools.
- Comparing 800 reports for a remediation took 24 seconds; it takes a quarter
  of one.

While the corrections were checked, one more was found: a call that a trace
names by either of its two ids counted twice. The first CI round found one
too, on Windows: git did not see that a key in the repository had been replaced
by a copy of the same size and time, and the gate used it. With `--diff` the
gate now compares the content of such files itself. Both are fixed.

The fourth CI round found another, which neither the audit nor the reviews
had: since rc.5 each test lists what is around it in full, so a 900 KB file of
nested Rust modules took 17 seconds and 8.5 GB. The test for such shapes had
passed until the test build was optimised, because slower code hid the growth.
A look at the same shapes in the other languages found two more: many
requirements above one class or suite (also since rc.5), and Ruby examples at
every level of a deep `describe` (a documented limit until now). All three
are bounded, with tests.

**Static analysis** (25: 5 high, 16 medium, 4 low; one was found by both
reviewers)

- *A stub or a guard that throws an assertion's error* (`throw new
  AssertionError(…)` in a fake, a `catch` or a `default`) made every call of
  that name an assertion. Such a throw counts only when what the helper was
  given decides it.
- *The words* `setErrorHandler` anywhere in a file, even in a comment, turned
  off the rule for callbacks that nobody waits for.
- *A supertest agent assigned in `beforeAll`* was not followed to the request
  that nobody awaits.
- *A Go `TestMain` that exits before `m.Run`* runs no test, and was credited.
- *Commented-out tests on one line, loops of tests and table rows* still
  handed their requirement to the next test.
- Refused although valid: Angular's `waitForAsync` and `fakeAsync`, assertion
  messages that are tuples or lists, abstract inner classes of JUnit, a
  project's own `assert(actual, expected)`, `called_once` of requests-mock,
  Mockito's `verify` beside a method of that name, and tags in ordinary
  sentences ("Returns 401 when the header is missing").
- Two rules took cubic or square time on long files.

In the pinned corpus of twelve real repositories the fixes change two findings.
One in cobra is gone: the test asserts in a function it hands on. One in flask
is new and right: `assert f(), 42` compares nothing. An early build also had
one in gson that was wrong, from the stub rule above.

## Known limitations

Those of the [audit of rc.4](AUDIT_1.0_RC4.md#known-limitations) still hold
unless a finding above closes them. New or more exactly known:

**Execution**

- What a coverage tool calls executed is believed. A source map that says a
  line comes from elsewhere is, too.
- GitLab chooses the merge base itself when there are several.
- A runner that prints nothing about the number of its tests cannot be known
  to have run none.

**Outputs**

- A test that prints a line in the form of its runner's results can claim a
  pass for another, except in Go. Results files are harder to forge by
  accident.
- TAP names no files. Two node test files with the same title are
  inconclusive; so is a title that another file may compute.
- O9: what a link that leaves the repository points to is not in the digest.

**Static analysis.** Still credited, though the test cannot fail:

- helpers of another file or of an object (`page.check()`) that assert
  asynchronously and are called without `await`; `setTimeout` callbacks;
- JVM callbacks given as method references (`subscribe(this::check)`) or
  anonymous classes, and `subscribe` on a value whose type is not evident;
- `result && expect(…)`; `expect(() => { expect(…) }).toThrow()`; Kotest's
  `x.should { it == 99 }`;
- a method with the name of a helper that asserts, on an object of another
  type, and in Kotlin any `x.verify(…)`;
- a JUnit test whose tasks go to `invokeAll` and whose futures nobody reads;
  `new Promise(async …)`; fast-check's `asyncProperty` without `await`;
- a helper imported statically from another package after its check was
  removed, and one that hands the value to something that only sounds like a
  check;
- a Go function that is handed to a runner of the project's own which does
  nothing, a Kotlin helper that never calls its lambda, and
  `os.Exit(m.Run()*0)`;
- a check on an object whose type the file does not show, when the project's
  method of that name was emptied.

Tags: a comment that quotes test code (`// it "rounds"`, an example in a doc
comment) between a tag and its test ends the tag, as commented-out code does.
A tag above a loop of tests in JavaScript or Ruby binds to nothing. `scan` and
`verify` name both.

Not reported as never run: `suspend` tests, static nested classes, Kotlin
bodies of unclear type, Python classes whose base is not known. Still refused,
though valid: `StepVerifier v = …; v.verify()`; an assertion whose only
form is `cy.get(…)`; one in a promise that the test waits for with a helper
such as `flushPromises()`; a Kotlin test whose body is the project's own
`apply { … }`; a table of named Go functions in a package variable; a Java
helper that only calls a class the project does not define
(`Diff.eq(a, b)`); C# `Debug.Assert`; and checks that the compiler makes, such
as `fn assert_send<T: Send>() {}`.

**Acceptance layer**

- Traces: tool calls that stand as prose in a message, or only in the history
  of a later request, are not read. Tool calls that ran side by side may be
  recorded in another order, which a strict order contract refuses. Two or
  more visible calls are taken for all that Google ADK's merged span covers.
- An OPA list of what is right is known by words such as `allow` and
  `compliant`. `good_buckets` and `verified_images` are taken for lists of
  violations and pass when they are empty.
- Contamination: a question of a single word under a field name that is not
  known is not measured.
- Firewall rules are judged one by one, not as a set.
- A Dafny log does not show `--filter-symbol`. Entries dropped from the end of
  an evidence log are noticed only with `--log-checkpoint`.
- Trust files in the repository: one that git ignores is not seen as changed,
  and without `--diff` nothing is compared. Keep them outside.
- The list of other changed files is git's. A step that runs before the gate
  can hide an uncommitted edit of a protected file from it.
- Uncommitted changes: a strict gate in a clean clone refuses a report made
  beside untracked source that no `exclude` names, such as `coverage/*.js`.
  Above 20 such files the list is compared, not the contents. The default gate
  accepts such evidence.
- The commit that an importer is given is its word. Manifests that keep their
  `uid` and `resourceVersion` count as live objects.
- Whoever names the files of a report can pass one environment off as another.
- Letter case in `[protect]` is ignored for ASCII letters only.

## Summary

| Area | Findings | High | Medium | Low |
| --- | ---: | ---: | ---: | ---: |
| Execution (E) | 14 | 3 | 3 | 8 |
| Acceptance (A) | 15 | 5 | 6 | 4 |
| Outputs (O, V) | 10 | 5 | 4 | 1 |
| Static, assertions (S) | 12 | 2 | 6 | 4 |
| Static, the rest (T) | 15 | 2 | 8 | 5 |
| **Total** | **66** | **17** | **27** | **22** |

64 are fixed. O9 is by design, and E12 (examples that pin 0.39.0) waits for
1.0. The review of the fixes is counted apart.
