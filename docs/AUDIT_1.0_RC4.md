# 1.0.0-rc.5: follow-up audit of rc.4

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.4. **rc.4 did not meet the criterion:** 17 high-severity defects were
confirmed. rc.5 fixes them. The fixes are new code, so the criterion stays
open until an audit of rc.5 finds no high-severity issue.

Two of the 63 findings came with rc.4 (A3, S5); the others are older. The
number of highs from audit to audit is 7, 11, 19, 17. That is not a trend
towards none, and nobody should read this record as evidence that few are
left.

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.4 (`a1820d3`) and the rc.4 release binary.
- **Severities fixed first.** The definitions are those of the
  [audit before](AUDIT_1.0_RC3.md#method), written down before the audit and
  given to everyone unchanged. In short, high: whoever can only write the
  change under review gets a bad change accepted, runs code or reaches files
  where CodeProof promises they cannot, or forges or strips evidence unseen;
  or an output calls something verified or proven that is not.
- **Find.** Four auditors worked independently, one per area: execution
  surfaces (F), the acceptance layer (A), outputs (O), static analysis (S).
  Every finding needed a reproduction next to a control that behaves correctly.
- **Verify.** A second agent per area, which had not taken part, got the claims
  in neutral words, without the auditor's severity, and wrote its own
  reproductions. **The severities below are the verifiers'.** Every claim was
  confirmed at least in part; the parts refuted are left out here. The
  verifiers added four findings (F21, F22, V1, V2) and one false alarm (X-a).
  F2 was also claimed under outputs and is counted there, as O1.
- **Close.** Each finding is fixed with a regression test tagged
  `@req(CP-73)`, or listed as a limitation. The tests are in
  `tests/v100_rc5_{execution,acceptance,outputs,static}_tests.rs`; the static
  cases, 497 of them with controls and those of the review, are in
  `fixtures/static/rc5_cases.json`.

What was run for real: Python, node, Go, Java with Gradle, TLC, z3 and Dafny.
What was not available: Terraform, C#, Kotlin and Ruby test runners, a real
broker, a real ComputeMesh. There the inputs were written by hand in the form
those tools are known to print, or only CodeProof's own verdict was measured.

## Findings

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| F1 | high | A coverage report committed with the change was used instead of the one the coverage command wrote: 40% became 100%. | Fixed: reports that were there before the command are set aside, and put back if it writes none. |
| F3 | high | V8 coverage counts UTF-16 units and CodeProof counted bytes. One comment line with an umlaut above the code moved the uncovered lines, so a changed line nobody ran passed. | Fixed: offsets are converted. |
| F4 | high | In a monorepo, coverage of a neighbouring package counted for the one being verified, in Istanbul and per-test reports. | Fixed: only files inside the project count. |
| F5 | high | A mutant that does not compile counted as killed by the tests, for Go and for Java with Gradle: a test that checks nothing scored 100%. | Fixed: the compilers' own lines are recognised, for C# and Kotlin too. |
| F6 | medium | Brokered runs read a committed coverage report, never the one the command wrote. | Fixed. |
| F7 | medium | A directory made to look like a git repository was left out of a brokered run, with the failing test in it. | Fixed: only a real repository that ignores everything in it is skipped. |
| F8 | medium | A broker's answer that contradicts itself, or belongs to another command, passed. | Fixed: refused. |
| F9 | medium | What one mutant's run changed in a tracked file made every later mutant "die". | Fixed: each mutant starts from the same tree. |
| F10 | medium | A signed `remote` report named no commit, so an old one passed a strict gate for a new commit. | Fixed: the report names it; a strict gate leaves software without a commit unresolved. |
| F11 | medium | The Buildkite plugin compared with the base branch as it is now, and blamed the build for what others had changed there. | Fixed: compares with the merge base. |
| F12 | medium | An HTTP contract crashed on an absurd chunk length and could be held up for ever by a slow server. | Fixed: an error, within the time limit. |
| F22 | medium | A coverage report with relative paths, taken from another package, is counted for this one. | Limitation: the file does not show where it is from. |
| F13 | low | A branch name that starts with `-` reached `git fetch` as an option. | Fixed, in all three integrations. |
| F14 | low | `remote` failed without a reason on file names with a backslash or a line break. | Fixed: refused by name. |
| F15 | low | MCP read its default report through a linked `.codeproof`. | Fixed. |
| F16 | low | A line that is not UTF-8 ended the `mcp` and `api` servers. | Fixed: it is answered with an error. |
| F17 | low | An interrupted brokered or remote run left its copy of the project behind. | Fixed; also on SIGHUP and SIGQUIT. |
| F18 | low | A second step of the GitHub Action that failed showed the first one's result. | Fixed: old files are removed first. |
| F19 | low | The API server holds finished answers in memory until slow clients have read them. | Limitation: bounded by `--per-ip` and `--max-connections`. |
| F20 | low | A request that names a pipe blocked an API worker for good. | Fixed: only regular files are read. |
| F21 | low | The Action took `fail-on: Fail` for "do not fail". | Fixed: an unknown value stops the step. |

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high | A TLC log was a proof although TLC warned that it may have missed violations, or was given nothing to check. | Fixed: inconclusive unless the warning is known to be harmless. |
| A2 | high | Opening an AWS prefix list to the internet passed when the rules that use it did not change. | Fixed: they are judged with the list. |
| A3 | high | In a Google firewall policy rule, a private range hid every other source beside it. New in rc.4. | Fixed: a source that is not understood is inconclusive. |
| A4 | high (low end) | A canary was not found in a response, a message or a tool call's arguments. | Fixed: what the agent wrote is searched there too; a canary in a field that is not read is inconclusive. |
| A6 | high | Contamination was only looked for in the main field of an item, not in its context, choices or messages. A corpus that is not UTF-8 was read with gaps. | Fixed: every field is compared; such a corpus is refused. |
| A9 | high | Tool calls that a trace records inside messages were not imported, so a forbidden call passed. | Fixed: read, and a span that cannot be read makes the calls incomplete. |
| A10 | high (rare) | A Dafny run with solver exceptions was a proof. | Fixed: only "verified" counts. |
| A5 | medium | OPA's `deny: true` passed. | Fixed: a boolean is read by the name of its rule, or is inconclusive. |
| A7 | medium | `min_n`, `min_confidence`, `min_trials` and `min_agreement` did nothing in a rule without `metric`. | Fixed. |
| A8 | medium | `--changed-files` read `git status`, a patch or a JSON list as odd file names, so no protected change was seen. | Fixed: refused. |
| A11 | medium | An AegisQ finding with an unknown status or priority was in no count. | Fixed: the inventory is partial. |
| A12 | medium | A corpus vector of zeros counted as compared. | Fixed: inconclusive. |
| A13 | medium | A Terraform plan that failed, or leaves changes for later, was judged as complete. | Fixed: inconclusive. |
| A14 | medium | Parallel Kani harnesses were mixed up. | Fixed: told apart by thread. |
| A15 | medium | An SMT script could print `unsat` itself. | Fixed: answers are held against the script's queries. |
| A16 | medium | `min_checks` was met by one report given twice. | Fixed: a report counts once, also under another name. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | high | A mapped test that did not run was shown as verified when a test of the same name ran elsewhere: another file, package, class or suite. A strict gate accepted it. | Fixed: results are matched by where they are from, and are inconclusive when that is not clear. |
| O12 | high (borderline) | `charge (sandbox)` and `charge` were one test in results files. | Fixed. |
| O2 | medium | In a signed report, `confirmed` could be changed to `proven` and the signature still held. | Fixed: a signed file must use the current name. |
| V1 | medium | A signed file with a struct written as a list, or an extra field, was accepted by some commands. | Fixed: every reader checks. |
| O3 | medium | Tests that ran were not recognised under names their runners print. | Fixed for the common ones; others are listed below. |
| O4 | medium | `compare` called a finding that only moved a regression, and did not mention new suppressions. | Fixed. |
| O5 | medium | A results file written just before the run counted as its result. | Fixed: a file that did not change is refused. |
| O6 | medium (low end) | A JUnit status nobody knows was a pass. | Fixed. |
| O8 | medium | Results files of a brokered run were never found. | Fixed. |
| V2 | medium | One Go package without tests hid all the others' tests. | Fixed. |
| O7 | low | A changed executable bit does not change the input digest. | Limitation, now documented: adding it would change every digest. |
| O9 | low | Credentials in several header forms were not redacted. | Fixed; leftovers below. |
| O10 | low | Characters of no width were printed as they are. | Fixed: shown as an escape. |
| O11 | low | A field repeated in a signed file was not noticed. | Fixed: refused. |

### Static analysis

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S2 | high | An `async` test in a plain `unittest.TestCase` never runs its body, passes, and was shown as verified. | Fixed: CP003. |
| S3 | high (borderline) | `scan --diff` said nothing when a change disarmed tests in files it did not touch, by emptying the helper they call. | Fixed: findings the change causes elsewhere are shown, and older ones are counted. |
| S6 | high | A test that raises its own failure and catches it was credited. | Fixed: CP003, unless the handler can tell the two apart. |
| S7 | high (borderline) | A table test whose table is empty, as `gotests` writes it, was credited. | Fixed: CP003. |
| S4 | medium | A Kotlin file that ends in an annotation after a declaration made the parser spin for ever. | Fixed. |
| S5 | medium | A testify suite declared with `var` was reported as never run. New in rc.4. | Fixed. |
| S8 | medium | Assertions of Gomega, Angular, Playwright, PyTorch, fast-check, sinon, ArchUnit and others were not recognised. | Fixed, except `#[cfg_attr(miri, ignore)]`, below. |
| S9 | medium | `@req` was lost above a class, a `describe` or the first method of a Python class. | Fixed. |
| S10 | medium | Assertions nobody waits for or concludes: a goroutine or thread, `StepVerifier` without `verify`, soft assertions never collected, an `await` left out. | Fixed: CP003. |
| S12 | medium | Stubs in several forms were not reported: a C# property, a Go error, and others. | Fixed: CP001. |
| X-a | medium | Test helpers exported through `module.exports` were not followed. | Fixed. |
| S11 | low | A misspelt `codeproof:ignore(rule)` silenced every rule. | Fixed: it covers the rule it names, or nothing. |

## Review of the fixes

Before release, four independent reviewers (agents, one per area) attacked the
fixes above with rc.4 for comparison. They found some 50 more defects. About a
third came with the fixes and were never in a release; most of the rest are the
audited defect in a form the fix had missed. All those that let something false
pass are fixed with regression tests in the files named above, except where a
limit is listed below. The reviewers' reproductions were re-run against the
corrected build. **No reviewer has looked at the corrections.**

Two of the reviewers rated severity (execution: 4 serious, 4 medium, 5 low),
two did not, so there is no total by severity.

**Execution**

- *Coverage rose by being out of date.* Lines past the end of a file were
  dropped, those that had not run as well. Now only lines called executed are.
- *Mutation workers lost tracked files* below `dist/` or `build/`, so the tests
  failed for that and every mutant "died". Every tracked file is copied.
- *`go vet` and `go build` before `go test`* print compile errors in another
  form, which still counted as kills. Untracked leftovers and changed
  permissions still let one mutant's run decide about the next.
- A directory could still pose as a repository, by a file named `commondir`.
- `fail-on: ""` let a file that could not be analysed pass.
- SIGHUP and SIGQUIT during the coverage command lost the user's own report.
- An interrupted `remote` left its job running. A cut-off HTTP answer passed a
  contract. A pipe in a coverage directory still blocked. A broker's
  `succeeded` with a bad exit code passed.
- A deleted file in a shallow clone was refused as unknown. It still is, and
  the message now says to fetch the history.

**Acceptance**

- *A copy of a report* under another name, reformatted or sealed, still counted
  twice.
- *OPA rules whose name contains a "bad" word* (`block_public_access`) were
  turned round. A name that says more than "deny" is inconclusive now, and so
  is a query that is more than a name.
- *A plan that is not complete* made only its own check inconclusive, which no
  policy asked about. Now the planned changes are inconclusive too, and so is a
  check of ports for what the plan leaves out.
- Tool calls in the layouts of Gemini, Bedrock and the first OpenAI API were
  not imported.
- Google sources known only after apply, or `UNSPECIFIED`, passed.
- Deleted files with names such as `M1 chip.md` were refused as `git status`
  lines. A list is now held against the repository's history. Paths with `..`
  are refused.
- Warnings behind a CI timestamp or a colour code were not seen in TLC logs.

**Outputs**

- *The edited signed report still verified* (O2): the check allowed the old
  name of the level.
- Results of files that are excluded, of Go packages in JUnit XML, of inherited
  methods and of repeated titles still went to a namesake.
- A Go run in which nothing ran passed.
- Names from libtest and cargo2junit XML, MSTest rows, dotted directories and
  crates with several binaries were no longer recognised.

**Static analysis**

- *A Playwright `expect` without `await`* had become an assertion with the fix
  of S8. It is one only when awaited.
- *A testify suite that is declared but never run* was no longer reported.
- *A discarded production call* was no longer reported when the test also had a
  closure that compares constants.
- Goroutines started in a loop, and two self-caught failures in one test, were
  still credited.
- Valid tests refused: handlers that compare the error with a value, a
  `TestMain` that skips without a database, tables another file fills,
  goroutines waited for through a channel or a helper, names such as `perr`.
- An integer underflow stopped the scan in debug builds, and two rules took
  time in the square of the file's length.

In the pinned corpus of real repositories the fixes remove eleven findings, all
CP012: ten in cobra and one in flask. Each was read: the tests check what the
production code did, in a subtest's function or in a handler it calls, so the
findings were false alarms. None is new.

CI found one more, which the audit and the review had missed: the GitHub Action's
main step stopped with an error under macOS's bash 3.2 when there was no base
commit, and in `verify` mode without `mutate`. The job failed; nothing passed
wrongly. rc.4 has the defect too. It is fixed, and was reproduced and
checked again with bash 3.2.57.

The project's own test of the interrupted runs had a fault that this work
brought to light: started from a background job, which ignores the signals, it
passed without interrupting anything. It now requires the process to have died
of the signal.

## Known limitations

**Static analysis.** Still credited, though the test cannot fail. (1.0.0-rc.15 closes the
two forms of `StepVerifier` and `SoftAssertions`, and the first two of the async ones.)

- a flag set in a handler and asserted afterwards when any error sets it;
- tables that are empty through a class attribute, a fixture's `params=[]`, a
  `parametrize` on a class or module, another module's list, a
  `@MethodSource`, a named Go slice type, or a `describe` that loops over them;
- `StepVerifier` kept in a variable, `SoftAssertions` kept in a field;
- async work nobody waits for in further forms: `asyncio.create_task` with a
  nested `async def`, a coroutine from another module, C# `async void` and
  `new Thread`, Kotlin's `runTest` as a statement, a JavaScript `forEach` with
  an async callback, an unused Rust `async` block;
- an async test in a plain `TestCase` below a class decorator that is not
  known.

Still refused, though valid: tests wrapped in a project's own function
(`it("…", withDb(fn))`), and `#[cfg_attr(miri, ignore)]`, which is CP002
although the test runs everywhere but under Miri. A discarded call next to
`sinon.assert` on a spy is not CP012.

**Outputs**

- **O3.** A test that ran but is reported under one of these names is "not
  observed", never credited wrongly: `describe` titles that are templates,
  constants or tables; rstest with several `#[values]`; `@DisplayName` built
  from parts or with escapes, `ReplaceUnderscores`, `@RepeatedTest`,
  `@ParameterizedTest(name = …)`; Surefire 2.22's `works{int}[1]`; an xUnit
  theory with a display name in the JUnit logger.
- **O9.** Credentials in escaped JSON, in tuples or lists, in `Digest` and AWS
  signatures are not redacted. Code such as `x-api-key = config.apiKey` is.
- **O7.** The executable bit is not in the input digest.

**Acceptance**

- **A3.** Google hierarchical policies with their rules inline, Azure Firewall
  and other clouds' firewalls are not judged.
- **A9.** A span in no known convention (`db.delete`) next to a known tool span
  is not taken for a call.
- **A15.** The answers are held against the script only when `--spec` names it.
- **A6.** Text in a JSON key is not compared.

**Execution**

- **F22.** A coverage report with relative paths is taken to be about the
  project it is given for. Do not concatenate the reports of several packages.
- **F19.** Finished API answers stay in memory until they are read: at most
  `--per-ip` for a client and `--max-connections` in all.
- `coverage_command` must write its report itself. One that only converts the
  report of the test run finds it set aside, and is told so.
- Compile errors are recognised by the compilers' own lines. A build tool that
  prints others makes such a mutant a kill.

## Summary

| Area | Findings | High | Medium | Low | Fixed | Limitation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Execution (F) | 21 | 4 | 8 | 9 | 19 | 2 |
| Acceptance (A) | 16 | 7 | 9 | 0 | 16 | 0 |
| Outputs (O, V) | 14 | 2 | 8 | 4 | 13 | 1 |
| Static (S, X) | 12 | 4 | 7 | 1 | 12 | 0 |
| **Total** | **63** | **17** | **32** | **14** | **60** | **3** |

The review of the fixes adds some 50, counted apart because about a third were
never in a release.
