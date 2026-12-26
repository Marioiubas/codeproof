# 1.0.0-rc.10: follow-up audit of rc.9

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.9. **rc.9 did not meet the criterion:** seven high-severity defects were
confirmed. rc.10 fixes them. The fixes are new code, so the criterion stays open
until an audit of rc.10 finds no high-severity issue.

The number of highs from audit to audit is 7, 11, 19, 17, 17, 11, 9, 7. That is
no trend to rely on: four of the seven were in earlier versions already, and
earlier audits missed them. T1 and most of S1 came with the fixes in rc.9, and so
did a part of S2.

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.9 (`dac16b3`) and a binary built from it, with
  binaries of rc.6, rc.7 and rc.8 beside it to tell old defects from new ones.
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
  `@req(CP-77)`, or listed as a limitation. The tests are in
  `tests/v100_rc10_{accept,log,runs,match,static,tags}_tests.rs`.
- **Review.** Each set of fixes was attacked by an agent that had not written
  it, in two rounds; then two agents that had seen none of the code attacked the
  joined branch.

**Departures from the rules.** One auditor (E) wrote the word `pwn` to two files
outside its folder while it tried to leave a sandbox; they were removed and
checked. One (S) used the analysis cache in the home directory and read
documents in the main checkout. One (O) ran one read-only command there. While
the fixes were reviewed, one script of a reviewer was refused by the permission
rules (it tried runs that repeat failed tests); it was not run in another way, so
those set-ups are reviewed only in part.

## Findings

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high | A protected file or directory that is a link, or is reached through one, could be changed at the other end: the gate accepted it. An approval of a file that had become a link did not name the link, and covered every later edit of its target. | Fixed: links are followed on both sides and compared by what they reach; an approval names the link and binds the content. |
| A2 | medium | A lower policy layer could weaken `min_confidence`. New in rc.9. | Fixed. |
| A3 | medium | `git replace` could put another commit in the place of the judged one, also from a test that `verify` runs. | Fixed: git is told to ignore replacements. |
| A4 | medium | A report for a subdirectory passed as one for the whole repository. | Fixed: the report says which directory it covers, and the gate warns where none covers the top. |
| A5 | medium | A Kubernetes workload of a kind that CodeProof does not know was passed over beside one that it knows. | Fixed: named, and inconclusive if it holds a pod template. |
| A6 | medium | An approval of a file kept in git LFS was refused. | Fixed. |
| B1 | medium | A pass exported from a decision was bound to the commit at the time of the export, not to the judged one. | Fixed for every kind of subject; where no commit is known the export says so. |
| B2 | medium (low end) | A key's validity was checked against the date of another entry of the checkpoint. | Fixed. |
| B4 | medium | The fleet view did not notice a logged report that is missing from the directory. | Fixed: named; if the decision about it did not accept, an older pass is inconclusive. |
| B5 | medium | A share that is not a whole number of trials was rounded up. | Fixed; stricter than rc.9 (0.93 of 20 counts as 18). |
| B3, B6, B7 | low | A cut lock file under a tiny size limit; `--key` without `--checkpoint`; paths of older reports. | Fixed. |

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high (low end) | A command that hides its exit code (`\|\| true`, `\| tee`, `make -`) passed although the runner said that tests failed; the evidence contradicted itself. | Fixed: a failure in the output fails the mapped test, and any other makes the run inconclusive. |
| E2 | low | `remote --cmesh` with a relative path never started. | Fixed. |
| E3 | low | A line break in the method or path of an HTTP contract could add to the request. | Fixed: an error, and nothing is sent. |
| E4 | low | Remarks on contracts that name an unknown requirement were missing. | Fixed. |
| T1b | with T1 | The remarks on a requirement stood in the JSON only. | Fixed: every report, the evidence, the gate and the decision show them. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | high (low end) | `go test -json`, which CodeProof itself recommends, was not read, so a skipped test was credited. For other runners a skip that the output names or counts was passed over. | Fixed: a named skip refuses the test, and a counted one gives a note. |
| O4 | high (low end) | A test whose name in the report is computed (JUnit 5, NUnit, RSpec, Vitest) was credited with the pass of a case of that name while it was skipped itself. | Fixed. |
| O3 | medium | Lines that a test prints without a newline hid results of `cargo test`, so tests that passed were "never observed running". | Fixed. |
| O5 | medium | Tests that a helper package of the workspace makes were not seen, so a skipped test of the same name was credited with their pass. | Fixed. |
| O6 | medium | `@RepeatedTest` and inherited `@ParameterizedTest` in Gradle's reports. | Fixed, or a message that says what to write. |
| O2 | low | Three fields of a report were printed unescaped when it was rendered (`source_tree_hash`, `formats`, `diff_base`). | Fixed. |
| O7 | low | A test that passed only on a second try had no remark; a Vitest title that is a function was credited (as in O4). | Fixed. |

### Static analysis: assertions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | high (low end) | A test that asserts only what its own stand-in gives back was silent where the stand-in is an object. Mostly new in rc.9. | Fixed where it is certain; otherwise a note on the requirement. |
| S2 | high (low end) | One check that the stand-in was called silenced the rule for the whole test. Partly new in rc.9. | Fixed in the same way. |
| S5 | medium | Certain letters beside "return" in a docstring ended the scan of the file. New in rc.9. | Fixed. |
| S4 | medium | Type arguments (`expect<T>(…)`) hid checks and stand-ins. | Fixed. |
| S6 | medium | Checks taken from the test context of tap, tape and ava were not seen. | Fixed. |
| S3, S8, S9, S7 | medium to low | A callback handed over; Kotlin's `spyk`, `mockkObject` and Turbine; functions under `TYPE_CHECKING`; private constructors. | Fixed. |

### Static analysis: tags, skips and suppressions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| T1 | high | A tagged subtest that only calls the tested code and checks nothing was verified. New in rc.9. | Fixed: what a name stands for is followed; what cannot be followed is said. |
| T2 | medium | A name in `tests` that no test has was passed over beside others that match. | Fixed: inconclusive if it is certain that the test is gone, else a note. |
| T3 | medium | Helpers in directories such as `test-utils` or `test_support` were taken for product code. | Fixed. |
| T4 | medium | Rust tasks whose checks nobody waits for were credited. | Partly fixed. What is a finding is what it was in rc.9; where all checks of a requirement's test stand in tasks that nothing visibly waits for, there is a note. From the text it cannot be told whether a helper waits. |
| T5 | medium | A row that only the results show as skipped was credited. | Fixed. |
| T6 | medium | Time that grows with the square: Ruby contexts, JavaScript objects whose methods call each other (new in rc.9). | Fixed; growth is tested. |
| T7 | low | Loops over fixed arrays in Go; a qualified `AssertionScope`; `exclude` over a requirement's file. | Fixed. |

## What the reviews of the fixes found

| Area | Rounds | High-severity defects that a fix brought in | Medium |
| --- | --- | --- | --- |
| Acceptance layer | 2 | 1 | 7 |
| Transparency log and statistics | 2 | none | 7 |
| Runs and remarks | 2 | 2 | 5 |
| Test results | 2 | 2 (in the second version; rc.9 accepts them too) | 9 |
| Assertions | 2 | none | 9 |
| Tags and languages | 2 | 2 | 5 |
| The joined branch | 2 | 1, and 2 that rc.9 has too | 6 |

None of them left the branches.

**The review of the joined branch** found three ways in which a dead or skipped
test was verified without a remark. One was new: JavaScript tests that read back
their own stand-in passed when its class was written as an expression. Two are in
rc.9 as well and were missed by the audit: a tagged row that Gradle reports as
skipped, and skipped rows of `[DataRow]`, `[MemberData]` and `[ClassData]` in C#.
A part of the last was caught in one area and lost when the areas were joined.
They are the reason why this audit's count of seven is a lower bound for rc.9.
The mediums: a crashed runner behind `timeout` or `{ …; }` with a hidden exit code
passed (high by the letter of the definitions); the sums of a second runner
stood in for it; added links could use up what is looked at behind links; and
tests whose rows are all skipped under a condition only were refused. All are
fixed, and the same two agents attacked these fixes. They found nothing above
medium: one ordinary command was refused (`command -v pytest || pip install
pytest; …`), and so was `playwright install; playwright test`. These, and three
low findings, were fixed last; the reviewers' own cases were run again on them,
but nobody else has reviewed those few lines.

The tests on macOS found one more gap, which Linux has too: an absolute link that
names the repository by another way to it (`/var/…` for `/private/var/…`) was
reported as leading outside, and what it leads to was not protected. The
directory itself is compared now, not only its name. And one that only macOS has:
when the log was already beyond a limit on the size of files, a refused append
left its first bytes there, and the log was refused until that remnant was
removed by hand, as the error said. Nobody else has reviewed these either.

**The same mistake as in rc.9, in three areas.** The first fixes tried to
decide what cannot be decided from the text: whether a counted skip is that of the
mapped test, whether anything waits for a task, whether the tested code worked on
what a stand-in gave back. Each attempt refused valid tests or credited dead
ones. The answer is now a note on the requirement, which every report shows; a
finding or a refusal stays where it is certain.

## Accuracy figures

Of 2,017 labelled cases ([ACCURACY.md](ACCURACY.md)):

| | rc.9 | rc.10 |
| --- | --- | --- |
| Defects found | 706 | 708 |
| Defects missed | 341 | 339 |
| Valid code flagged | 128 | 128 |
| Valid code passed | 882 | 882 |

All of the change is in CP013 (35 of 54 found in rc.9, 37 now): three cases in
Kotlin were gained and one was lost.

The accuracy corpus was run while the rule for stand-ins was written, and one
rule for Kotlin was shaped by it (and dropped later). The figures are therefore
optimistic for CP013. The external held-out corpus is still empty, so there is no
figure from code that the authors did not choose.

## Not covered

Brokered mode; real Docker and ComputeMesh; Windows and macOS other than in CI;
other versions of git; real Jest, Vitest, Playwright, Mocha, .NET, RSpec, Kotest,
nextest, pytest-rerunfailures and pytest-xdist (their output was written by hand);
KMS and PKCS#11; catalogues over https; `eval serving`; Backstage; source maps;
fuzzing; most of the mutation engine; OIDC and tenants; the language server;
the schemas of decisions and log entries; the export for audits. Reports on
agents, datasets, models, judges and contamination were tried only in part.

## Known limitations

Those of the [audit of rc.8](AUDIT_1.0_RC8.md#known-limitations) still hold
unless a finding above closes them. New or more exactly known:

**Acceptance**

- A file with `--skip-worktree` that is edited within the same second and keeps
  its size is not seen as changed.
- Links inside a submodule are not followed. One that leads out of a protected
  submodule is passed over silently.
- A nested repository that git does not track, and a link whose target is
  written in another Unicode form than the file's name, are not found.
- A list given with `--changed-files` without a base cannot say what a link led
  to before.
- For a protected pattern that would have to look at too much behind links none
  are followed; the gate warns, also in strict mode. A change that brings a
  pattern to that limit needs approval. Patterns without a fixed beginning cost
  time in large trees with many links (30,000 files, 20,000 links and 100
  patterns: 7 s, 1 s in rc.9).
- Approvals of links, and of names with control characters, given with rc.9
  have to be renewed.
- The containers of kinds that CodeProof does not know (Argo, Tekton) are named
  as not judged.
- A decision made before rc.10 with `--changed-files` does not record a commit.
  Edits that were not committed when the gate ran are not recorded.

**Execution**

- If the runner stands inside a script, a Makefile, an `if`, a loop, `$(…)`,
  `xargs` or `find -exec`, its exit code is hidden there and it ends without a
  summary, the run passes. Name the runner in `test_command`.
- Node's `dot` reporter prints no summary, so with a hidden exit code it is
  inconclusive also when all tests passed.
- Summaries of Ginkgo, gotestsum, WebdriverIO, Cypress, sbt, Flutter, Pester,
  Catch2, Zig and Foundry are not read, nor those of .NET in languages other than
  English and German.
- Under a command that does not name its runner, a complete green results file
  does not outweigh a failing summary of another runner.
- There is no setting for a suite whose failures are known and accepted.
- Playwright with nothing but a reporter of the project's own is inconclusive.

**Outputs**

- A test may print a line that looks like a result of its own runner; where the
  runner gives no other sign (a Go test that prints its own pass), it is believed.
- Two Vitest projects in one report, of which only one skips a test, are
  inconclusive.
- For pytest, unittest and Minitest a count that covers every test that can skip
  refuses them; for the other runners it gives a note.
- Skips of Jasmine, AVA and Karma, and those in output with a prefix by turbo or
  `pnpm -r`, are not seen. Deno and nextest are not read by name.
- `go test -v` followed by `go test -json` in one command: the second is not
  read.

**Static analysis**

- Silent without a note: stand-ins from `conftest.py`, a base class or a helper;
  patches started in a loop; `patch.multiple` with `DEFAULT`; objects that a
  function of the project makes; `match` in Python; a function that is called
  where it is written (JavaScript); a call whose name some file of the project
  defines, although it is one of the stand-in.
- In Kotlin the note on stand-ins also stands at some tests that call the code
  themselves.
- Noted only, where rc.9 had a finding: stand-ins made by an old-style
  constructor (`function Shop(n) {…}`).
- Flagged though valid, as in rc.9: a function changes the object before the
  stand-in returns it (JavaScript, TypeScript).
- A test that only calls a constructor or reads a property of the project on what
  a stand-in gave has the note although it checks something.
- Rust: a task whose handle is bound to a name that is not used again
  (`let _res = h.await`), and tasks of runtimes in a variable, async-std and smol
  are silent. The note is wrong for tasks that are waited for by a channel's loop,
  a field's `join()` or `FuturesUnordered`. A project's own `fn spawn` that waits
  is flagged, as in rc.9.
- Checks bound inside a subtest, re-exported by an index file, or taken by
  another name from the test context or in Go (`eq := assert.Equal`) keep the
  note. Jest's set-up files are read only where the configuration names them.
- Directories named `shop-testing`, `test-kit`, `test-lib` or `test-data` are not
  taken for test code.
- CommonJS product code that asserts with its own `assertValid` is inconclusive
  for a tag on a subtest; rc.9 gave a note.
- A row whose values the results write in another way (`2.5` for `2.50`) is
  inconclusive when a row was skipped.
- Two rows of one table with the same values, written in two ways (`1000` and
  `1_000`), of which both were skipped: the tagged one is credited without a
  remark.
- A tag on the only source of a test's rows (a lone `[MemberData]`) is about the
  whole test: one skipped case does not refuse it, and with a results file nothing
  in the report mentions that case.
- A test or row with `SkipUnless` or `SkipWhen` that ran without a results file
  and without a count of skips is credited by the exit code, with the general note
  on that.
- Gradle: when the first case of a class was skipped, a tagged row that ran is
  inconclusive.
- An empty `assert` of the project is still credited when it comes as a
  parameter, from `module.exports = new A()`, or from a second binding.
