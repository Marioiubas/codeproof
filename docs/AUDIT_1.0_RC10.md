# 1.0.0-rc.11: follow-up audit of rc.10

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.10. **rc.10 did not meet the criterion:** eight high-severity defects
were confirmed. rc.11 fixes them. The fixes are new code, so the criterion stays
open until an audit of rc.11 finds no high-severity issue.

The number of highs from audit to audit is 7, 11, 19, 17, 17, 11, 9, 7, 8. None
of the eight came with rc.10; each is in rc.9 as well, and earlier audits missed
them. The verifiers put seven of them at the lower edge of "high"; O3 is the
clear one.

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.10 (`2bcf0c0`) and a binary built from it, with
  binaries of earlier candidates beside it to tell old defects from new ones.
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
  `@req(CP-78)`, or listed as a limitation. The tests are in
  `tests/v100_rc11_{accept,log,runs,match,static,tags}_tests.rs`.
- **Review.** Each set of fixes was attacked by an agent that had not written
  it, in two rounds; then three agents attacked the joined branch: the gate from
  start to finish, rc.10 against rc.11 for a user, and each of the 51 findings
  once more together with the documents. Three more attacked the corrections.

**Departures from the rules.** During the audit one script (E) ran `npx jest`,
which tried to reach registry.npmjs.org and failed; nothing was downloaded. One
auditor (B) wrote to `/dev/full`, which left a lock file beside it; it was
removed and checked. One verifier (E) ran once without its own cache folder. Some
agents ran read-only commands in the main checkout or listed names in caches.
While the fixes were written, a generator of random shell scripts started more
than 3,000 processes that called themselves; they were stopped, and the
generator was given limits before it was used again. One failed `cd` wrote three
small files to the main checkout; their author removed them. The permission rules
refused four commands (three deletions, one that combined a change of the
documents with a download); none was run in another way.

## Findings

"With a limit" means that the reported case is closed and that related forms
still pass, or have a note only. Each such limit is named under
[Known limitations](#known-limitations).

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high (low end) | A signed report made where git was not usable names no commit. The strict gate accepted it for other code if `codeproof.toml` differed too, or if only a file that is no source code had changed. | Fixed, with a limit: a strict gate accepts such a report only where the files are seen to be the same. The default gate warns. |
| B1 | high (borderline) | The contamination check passed word-for-word copies in a corpus that writes characters as HTML references. | Fixed, with a limit: both sides are also compared as a reader sees them. |
| A2 | medium | Links that could not be read without a usable repository were passed over silently (a gap in what rc.10 added). | Fixed: a warning, and no strict acceptance. |
| A3 | medium | `verify` called a tree clean although a file marked `skip-worktree` or `assume-unchanged` was edited. | Fixed; files left out by a sparse checkout are counted in a limitation. |
| B2 | medium | The bootstrap interval stopped widening above 0.9998. | Fixed together with B8. |
| B8 | medium | `eval compare` passed a loss equal to the margin in 3 to 6 % of cases; 2.5 % is stated. | Fixed: an interval from a restricted estimate, 1.7 to 2.0 % in the check. |
| B4 | medium | A second `golden lock` with another name dropped the first set. | Fixed: refused. |
| B5 | medium | A judge could be calibrated against its own answers. | Fixed: the same file twice is refused, there and in `eval trials`. |
| B7 | medium | The fleet view took the trend from reports that nothing anchors. | Fixed: only anchored reports count, the others are named. |
| A4, A5 | low | A change of the executable bit after an approval; a link through another name of a subdirectory. | Documented, not fixed. |
| B3, B6, B9 | low | The name of a missing report; percentages such as 99.95; a lock file cut off by a crash. | Fixed; what a lock must show to be taken over is documented. |

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high (low end) | `$(…)` or a backtick anywhere in the test command turned off the check for a hidden exit code, so a crashed run passed. | Fixed: a run without a summary is credited by its exit code only if the command was read to its end and cannot lose it. |
| E2 | high (low end) | The same where npm, yarn or pnpm prints several scripts or none (`pretest`, `--silent`, nested scripts). | Fixed: the scripts are read. |
| E3 | medium | Forms of the shell that were read as "the exit code is passed on". | Fixed by the same rule. |
| E4 | medium | ctest, rake, dotnet, mix, swift, ava, prove, bats and others were not known there. | Fixed, with a limit: unknown runners are listed. |
| E5 | medium | A healthy `go test \| go-junit-report -set-exit-code` was refused. New in rc.10. | Fixed where the results file is configured. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O3 | high | Colour codes (`--color=yes`) hid skipped tests. | Fixed: one clean text for every reader. |
| O1 | high (low end) | `1 deselected` and `1 filtered out` were passed over, so a test that did not run was credited silently. | Fixed, with a limit: a note, because a count does not say which test it was. The strict gate refuses. |
| O2 | high (low end) | With Gradle's `ignoreFailures` the first run was inconclusive and the second, which runs nothing, passed. | Fixed: Gradle's own results count against a test, and a cached pass has a note. |
| O3b, O3c | medium | Coloured output of `cargo test` was misread the other way, too (O3c new in rc.10). | Fixed. |
| O4 | medium | Skips in Vitest's, Mocha's and .NET's newer reporters. | Fixed; tried on saved output. |
| O5 | medium | The report on a workspace did not show the reasons and limitations of its members. | Fixed. |
| O6 | medium | A finding hit a test of the same name elsewhere. | Fixed. |
| O7, O8 | low | A repeated Go test; a skip that only the total of a results file shows. | Fixed. |

### Static analysis: assertions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | high (low end) | A test of nothing but its own stand-in had full credit when a fixture or a set-up method made it. | Fixed, with a limit: a note on the requirement. |
| S2 | medium | A crafted Python file of a few hundred kilobytes ended the whole run, and one request the API server. New in rc.9 or rc.10. | Fixed; the work for one file is bounded. |
| S3, S4 | medium | Checks and tests of tape, tap, `node:test` and Deno in common forms. | Fixed. |
| S5 | medium | Checks that cannot fail, as an unawaited `expect(async …).not.toThrow()`. | Fixed, with a limit: `assert obj.method` without its brackets is not reported. |
| S6 | medium | Java executors were told by their name. | Fixed: by their type where the file shows it. |
| S7b | medium | Tests of Express middleware were flagged as mocking too much. | Fixed. |
| S7a, c, d, e | low | Test directories without a manifest; a note on a token; test tokens; time on chained names. | Fixed. |

### Static analysis: tables, tasks and valid tests

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| T2 | medium | Valid Go and Rust tests were flagged as checking only their own values. | Fixed. In Go's standard library the findings of CP009 went from 181 to 9. The price stands under the limitations. |
| T1 | medium | A tagged row whose function checks nothing was verified. | Fixed, with a limit: followed where it can be, else a note. |
| T5 | medium | A tagged row that is missing from the results was verified. | Fixed; the review of the joined branch found the first row still open, and that is fixed too. |
| T3 | medium | Minitest's message in the place of the expected value (`assert v, 99`). | Fixed. |
| T4 | medium | Nested tagged subtests took minutes. Since rc.9. | Fixed; growth is tested. |
| T6 | medium | Go's fuzz targets and examples were not seen as tests. | Fixed. |
| T10 | medium | Results dropped inside Rust's `thread::scope`. | Fixed. |
| T7, T8, T11 | low | NUnit fixtures with `Ignore`; constants in Ruby and C#; an empty `Skip`. | Fixed. |
| T9 | low | A sentence on `f() == f()` was untrue. | The sentence is corrected; it is not reported. |

## What the reviews of the fixes found

| Area | Rounds | High-severity defects that a fix brought in | Medium |
| --- | --- | --- | --- |
| Acceptance layer | 2 | 1 | 6 |
| Transparency log and statistics | 2 | none | 3 |
| Runs and remarks | 2 | 3, and 6 that rc.10 has too | 13 |
| Test results | 2 | 3 | 7 |
| Assertions | 2 | 1 | 12 |
| Tables, tasks and valid tests | 2 | 2 | 9 |
| The joined branch | 3 | 2, and 2 that rc.10 has too | 14 |

None of them left the branches; one more was found in the pull request, below.

**The two that only the joined branch showed** are older and were missed by the
audit, so its count of eight is a lower bound for rc.10. A member of a workspace
whose own test was skipped, or never ran, was credited with the pass of a test
of the same name in another member. And a run that printed the failure of one
test and then crashed without a summary passed, if the crash ended with 0.

**The corrections of those two brought in more.** The first version of them
refused healthy commands in which something else runs behind the tests
(`rspec && rubocop`), and a loosening that was to spare healthy projects brought
in two high-severity defects: a runner that a script only mentions counted as
having run, and one pass of another member excused every missing test. Both came
from one rule, which was replaced: only a summary in the output, of a finished
run for that language, now shows that a test may have run. A last review of that
rule found no high, and one regression with Go's fuzz targets, which is fixed.
Its own correction was checked with the reviewers' scripts, by its author.


**What only CI on Windows showed,** in the pull request. A writer that waits for
the transparency log kept others from reading the lock file while it looked at
it; an older release that cannot read its file leaves it for good. One of the
fixes above had brought that in. And a result whose path is written `C:/…` was
not found for its test, which is in rc.10 too. Both are fixed, and were seen to
fail and then pass under Wine. Neither was reviewed again. Three expectations of
new tests did not hold on Windows and were corrected.

**What was thrown away.** Two first versions were taken back. One followed the
whole test command like a shell, in 2,700 lines, and each review found another
form that it got wrong; the rule is now that a summary counts, or that the
command can be read to its end. The other tried to tell in which cases tested
code can change a value it was given; about 20 made-up wrong tests are no longer
reported because of what was cut, and no real one of those that were compared.

## Accuracy figures

Of 2,017 labelled cases ([ACCURACY.md](ACCURACY.md)):

| | rc.10 | rc.11 |
| --- | --- | --- |
| Defects found | 708 | 709 |
| Defects missed | 339 | 338 |
| Valid code flagged | 128 | 120 |
| Valid code passed | 882 | 889 |

One case (`cp016-typescript-p04`) now counts against CP004 although the finding
is right: the case has two defects and one label. The label was left alone.

In real code (about 10,850 files of Go, JavaScript, Python and Rust) no finding is
new against rc.10. The external held-out corpus is still empty, so there is no
figure from code that the authors did not choose.

## Not covered

Brokered mode; real Docker and ComputeMesh; Windows and macOS other than in CI;
other versions of git; real Jest, Vitest, Playwright, Mocha, .NET, RSpec, Maven,
Turborepo, Nx, rstest and Node 24 (their output was written by hand); Gradle's
`FROM-CACHE`; KMS and PKCS#11; catalogues over https; `eval serving`; Backstage;
fuzzing; most of the mutation engine; OIDC and tenants; the gate through the API
and MCP; a log whose writer is killed.

## Known limitations

Those of the [audit of rc.9](AUDIT_1.0_RC9.md#known-limitations) still hold
unless a finding above closes them. New or more exactly known:

**Acceptance**

- The default gate accepts a report without a commit for changed code with a
  warning. A strict gate cannot tell a change of the executable bit, or of
  tracked files in `.codeproof/`, when the report names no commit (A4).
- A link that leads through another name of a subdirectory is accepted with a
  warning (A5).
- The contamination check does not undo JSON inside JSON, percent encoding,
  quoted-printable, LaTeX, `\xNN` in source code, or words divided at a line end.
- A lock file that another host wrote, or that a crash cut off within the name of
  its process, has to be removed by hand.
- `eval compare` is slightly above its stated rate for very small samples; the
  range is in the README.

**Execution**

- A run without a summary is inconclusive when the command is anything that
  CodeProof does not read to its end: containers, `ssh`, loops, functions,
  workspaces. Of 273 common commands of healthy projects 158 pass without a
  summary (rc.10: 236) and 249 with one (rc.10: 253).
- Runs of one kind are counted against their summaries, not matched to them. If
  one of several runs is silent, that is said, or refused where its exit code is
  lost.
- A run that ends so abruptly that its output is lost passes by the exit code,
  at the level `traced` (`exit!(0)` in Ruby, about every second time).
- A log that the command shows twice counts as two summaries, so a crash of
  another run of the same runner is not noticed by its lines.
- A crash with exit code 0 behind a shell script or a Makefile that names the
  runner is seen for unittest and Minitest only.
- Where one run names its tests and another only prints a summary, a mapped test
  that neither names has the level `traced` if the summary is for its language.
  A summary does not say which tests it counts, nor whose they are when nx,
  docker, a loop or `python3 ci.py` starts the run; rc.10 refused these cases.
  The strict gate refuses them still.
- Where a run starts is not seen for tox, just, nx, Turborepo, docker,
  `python3 ci.py`, `cd $D` and loops. If a directory beside the project has the
  same test file, a note says so; the level can still be `tested`.
- A healthy run with a reporter without a summary that only a configuration file
  sets is refused behind another run of the same runner.
- `eval compare` of a file with itself passes.
- A command named only by a variable (`$TEST_CMD`) does not say which runner it
  starts; a crash behind it passes by the exit code.
- Without `sh` on Windows, `cmd` runs the command, and nothing is credited by an
  exit code that cannot be read there.

**Outputs**

- What prints no count is not seen: `--ignore`, `collect_ignore`, `go test -skip`,
  Gradle's `excludeTestsMatching`.
- A test that prints `ok` itself, or whose line another text has split, has the
  level `traced` under `unittest -v`; `-b` helps. Parallel runs of Minitest name
  nobody.
- A cached pass has a note and is not refused.
- gotestsum's line on repeated tests is not read.

**Static analysis**

- Go: a test that hands its own value to the tested code and then checks only
  that value is not reported if the code could have changed it (pointers, maps,
  lists, structs). For a list, a check of nothing but its length still is. A
  fake that only the test itself calls is not reported either.
- A stand-in made by a set-up method of a base class in another file, in
  `conftest.py` by a patch, or by a factory is silent; so is one that is given to
  a constructor while the test asks only the stand-in.
- `assert obj.method` and `assert func` are not reported.
- A global `expect` that a set-up file replaces is not noticed; under Bun without
  an import, `expect(async …).not.toThrow()` is reported although Bun waits.
- An executor that the file does not declare is still told by its name.
- A file whose analysis would take too much work is named and not analysed; the
  run is inconclusive.
