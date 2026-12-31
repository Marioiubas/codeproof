# 1.0.0-rc.14: follow-up audit of rc.13

The first 1.0 criterion asks for a follow-up audit, over the same four areas,
that finds no high-severity issue. This is that audit, run against
1.0.0-rc.13. **rc.13 did not meet the criterion:** three high-severity defects
were confirmed. rc.14 fixes them. The fixes are new code, so the criterion stays
open until an audit of rc.14 finds no high-severity issue.

The number of highs from audit to audit is 7, 11, 19, 17, 17, 11, 9, 7, 8, 4, 5,
3. One of the three (A1) came with rc.13; the other two are in rc.11 as well, and
earlier audits missed them. All three are at the lower edge of "high".

This is an internal audit: auditors, verifiers and reviewers are agents run by
the project, not an external review. The external review has not started.

## Method

- **Snapshot.** `main` at rc.13 (`c380759`) and a binary built from it, with
  binaries of rc.11 and rc.12 beside it to tell old defects from new ones.
- **Severities fixed first.** The definitions are those of the
  [audit of rc.3](AUDIT_1.0_RC3.md#method), given to everyone unchanged.
- **Find.** Six auditors worked independently: the acceptance layer twice (A, B),
  execution surfaces (E), outputs (O), and static analysis in two parts, the
  assertions (S) and what surrounds them (T). Every finding needed a reproduction
  next to a control that behaves correctly.
- **Verify.** A second agent per area, which had not taken part, got the claims
  in neutral words and wrote its own reproductions. **The severities below are
  the verifiers',** except that of E1: the verifier left high or medium open, and
  it is counted as high, because a strict policy written from the documentation
  was open to it. What was refuted is left out here. The findings with an X in
  their number come from the verifiers; unless an auditor's finding stands beside
  them in the table, one agent only has seen them.
- **Close.** Each high and medium finding is fixed with a regression test tagged
  `@req(CP-81)`, or listed as a limitation. The tests are in
  `tests/v100_rc14_{accept,agents,runs,match,static,tags}_tests.rs`.
- **Review.** Each set of fixes was attacked by agents that had not written it,
  in at least two rounds; see [below](#what-the-reviews-of-the-fixes-found).

**Departures from the rules.** Two auditors stopped a script of their own by its
name and not by its number. A verifier listed file names in `~/.m2`, `~/.gradle`
and `~/.cargo/bin`. An auditor made one file in `/dev/shm` and deleted it. An
`npm test` may have looked for an update. In the reviews of the fixes, one
reviewer stopped a script of its own by its name, and another emptied the shared build cache of Go, which Go fills again, let Cargo
write to the shared directory of its registry, and ran crates whose
`rust-toolchain.toml` made `rustup` update the machine's stable Rust from 1.100.1
to 1.101.0 over the network. That was left as it is, so later tests here ran with
1.101.0. One used more disk space than it was given. The permission rules refused
three removals of agents' own scratch files; they were not done in another way.

## Findings

"With a limit" means that the reported case is closed and that related forms
still pass, or have a note only.

### Acceptance layer

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1 | high (low end) | A tool call in a trace whose span is marked only by `*.span.kind` was counted under the name of the span, so a contract that forbids the tool passed. New in rc.13. | Fixed: another name on the span counts too, or the contract is inconclusive. |
| C1, BX1 | medium (upper end) | A tool call that is recorded only as an event or a log record was not seen by a contract. | Fixed, with a limit: such a record is asked what a call is asked; it fails a contract only where it is plain, else the contract is inconclusive. |
| C2, BX2 | medium | Any trace of one span counted as a run of the agent, so 49 health checks beside one run were 50 trials. | Fixed: a contract is judged with and without single requests, queries and connections, and the worse verdict counts; what may be a run makes it inconclusive. |
| C3, BX3 | medium (low end) | Log records that belong to no trace were dropped without a word. | Fixed: said, and inconclusive when one shows a call. |
| A2, E2 | medium | Evidence made on a work tree with uncommitted changes was accepted for the commit, by `gate` and by `remediation`. | Fixed: unresolved under a strict gate, a warning otherwise. |
| A3 | medium (low end) | An approval of a protected file also covers the same change in another repository, and going back to the approved content. | Documented: the signed message is as it was. |
| B1 | medium | Sixty identical runs without a `trial` number counted as 60 trials without a remark. | Fixed: a limitation that the gate prints. |
| B3 | medium (low end) | `fleet` left out reports named `*.JSON` or in a subdirectory without a word. | Fixed: read, or named. |
| AX1 | medium (low end) | A contamination report about another data set was accepted for the one that was measured on. | Fixed: compared by digest; unresolved under a strict gate, a warning otherwise. |
| A6 | low to medium | `attest eval-run` signed a report with a broken seal. | Fixed: refused. |
| A4, A5, AQ1, AQ2, B2, BQ1, BQ2 | low | A Kubernetes object with `generateName` in the drift check; a sentence in the changelog of rc.13; calls in fields of other names; the unwinding flag of Kani; the measured agreement of a judge has no interval; calls inside `multi_tool_use.parallel`; files left out of a pack. | AQ1, BQ1 fixed. A4, BQ2: counted, or documented. A5: corrected. AQ2, B2: documented. |

### Execution surfaces

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| E1 | high (low end) | With `codeproof.toml` deleted or emptied, no test ran, and a strict gate accepted. | Fixed: a report without a run of tests is unresolved under a strict gate; a change of that file that nothing protects has a warning, and the printed policies protect it. |
| E3 | medium (low end) | A SQLite contract could read a hash of an outside file through `sha1_query`. (With SQLite 3.51 the message held the content.) | Fixed: every `*_query` function is refused. |
| E4 | medium (low end) | Go: more forms of a `TestMain` that drops the exit code. | Fixed, with a limit: what a function that `TestMain` calls does is not followed; a remark names every other `os.Exit` that is not known to be right. |
| E5 | medium (low end) | `pack verify` followed names in the lock file out of the pack, and waited for ever on a pipe. | Fixed. |
| EX2 | medium (low end) | A source file that git ignores was in no report, although the tests used it. | Fixed: a limitation names it; a directory that is ignored as a whole is not named. |
| EX1 | low | The name of a contract could forge a line in the output of `doctor`. | Fixed. |

### Outputs

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| O1 | high (low end) | A runner that is told in its settings to plan or list the tests (`--setup-only`, `--dry-run`, the dry run of the JUnit Platform) and that writes a results file earned `tested`. | Fixed, with a limit: the settings of the runners are read; rare ways to start one are not. |
| OX1 | medium (upper end) | JavaScript: the titles of a loop were worked out from a list of the same name elsewhere, or as it was before a change. | Fixed: such titles count as unknown where anything in the file may change the list. A change by another file is not seen. |
| O2 | medium (low end) | Assertions that the build leaves out (`debug_assert`, Python's `-O` with plain assertions) counted. | Fixed: `traced` at most, with a limitation. Python where pytest prints its warning. |
| OX2, OQ1 | low | `mocha --dry-run=false` was taken for a dry run; a results file lifted the zero of Robot Framework. | Fixed. |

### Static analysis: assertions

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| S1 | medium (upper end) | A failure that a handler keeps in a variable, and that the test then only prints or returns, was credited. Counters are new in rc.13. | Fixed: what is kept is followed to what reads it. Printed, returned to nobody or left, it earns nothing; given to a function that is not seen to fail, `traced`. |
| S2 | medium (upper end) | `assert.ok(isAllowed())` on an `async` function that nobody awaits is always true. | Fixed, with limits: see below. |
| S3 | medium (low end) | "not yet implemented" and like words were not known as a stub outside Kotlin. | Fixed: one list for all languages, for a function that does nothing else. |
| S4 | medium | Python: a checked f-string was refused as a constant. | Fixed. |
| S7 | medium (low end) | An assertion in one handler was credited for another `fail` in the test that has nothing to do with it. | Fixed: the failure of each handler is followed by itself. |
| S5, S6, SQ1, SX1, SX2 | low | `del Base` after its subclasses (new in rc.13); `assertThat(x).equals(4)`; `.vue` and `.svelte` files; the last line of a Kotest leaf; a handler that builds an object to log. | S6, SX1, SX2 fixed. S5, SQ1: documented. |

### Static analysis: tags, helpers and valid tests

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| T1 | medium (upper end) | An emptied helper kept its credit when its old text stayed in a file or a branch that is not built. | Fixed: a definition that the run certainly leaves out gives no credit. |
| T2 | medium (low end) | Time that grew with the square for very many Rust modules (new in rc.13) and calls in a Go `TestMain`. | Fixed. |
| T3 | medium (low end) | Rust: more forms of a panic that is caught and only printed. | Fixed, with a limit: the forms that are still credited are listed in [RULES.md](RULES.md). |
| T4 | medium | Ruby and Python: more forms of a test that is replaced further down. | Fixed, with a limit: a test is in doubt, not refused, where names are computed. |
| TQ1, TQ2 | low; medium (low end) | A requirement that a change leaves with fewer tests had no note; C#: an emptied class that `global using Assert = Shop.Tests.Quiet;` names, or a helper under `[Conditional]`, kept its credit. | TQ1: fixed, `scan --diff` prints a note. TQ2: documented. |

## Not covered

Real tracers of agents, OPA, Kani, Docker, Jest, Vitest, Mocha, .NET, PHPUnit,
Kotest and MockK (their output was written by hand or from memory); macOS and
Windows other than in CI; bash 3.2.

## What the reviews of the fixes found

| Area | Rounds | High-severity defects that a fix brought in | Highs of rc.13 left open |
| --- | --- | --- | --- |
| Acceptance | 4 | 1: `[project] results` hid an edited source file | none |
| Agent traces | 6 | 7: failed trials were dropped, twice; a forbidden tool that only the span's name shows; names that match loosely; fields of `import otel` that were skipped; new fields in a file of runs that hid a call, or left out a failed run | 1, a form of C1 |
| Test runs | 3 | none | 1: a dry run in `.rspec` in other spellings |
| Result matching | 5 | none | none |
| Assertions | 4 | 3: helpers credited by their names; a stub that was not reported any more; a stored failure with full marks | none |
| Tags and helpers | 4 | 5: `cfg(test)` seen from outside; a logged panic; a Go test that skips; a library linked to itself, twice | none |
| The joined branch | 2 | 2, see below | none |

The two of the joined branch: tests behind `del Base` that a subclass had emptied
counted (S5, below), and a command that only sets up (`uv sync`) before the run made
a results file count of a run that had ended early.

The fix for the second one was then attacked with 107 forms of a command beside the
run, in 6 positions and 6 modes (3,852 comparisons with rc.13): none was judged more
kindly, and no healthy one was refused. The permission rules had refused these scripts
at first; they ran after the owner of the project allowed them. In them the run itself
was always a plain call of pytest. The last small changes, to Rust's `debug_assert!`
and to traces of one span, were made after the last reviews and not reviewed again.

All of these are closed. **Nearly every one was in code that judged something more
kindly than rc.13 did.** So from the middle of the work on, one rule held for all
areas: decide as rc.13 does first, and let new code only take credit away, refuse
more or say more. The one exception is a finding of this audit about valid work that
was refused: checked f-strings (S4). Two more were tried and taken back: that for
health checks in traces (C2) also dropped runs that failed, and that for `del Base`
(S5) credited tests that a subclass had emptied. One
review compared the areas that were joined before that rule with rc.13 in about
19,000 cases, and that is how three defects of the agent traces were found; three more
came up when their fix was reviewed.

The last small fixes in "result matching" and "assertions" were made after the
last round of their areas, and were reviewed with the joined branch.

## Known limitations

New ones, or ones that this audit changed. Those of
[the audit of rc.12](AUDIT_1.0_RC12.md#known-limitations) hold as well, unless a
finding above closes them.

**Acceptance layer**
- An approval covers a state of the protected files under a policy. Until it
  expires it can be used again: in another repository with the same policy, to
  delete, and to go back ([details](EVIDENCE_INTEGRITY.md#approvals-version-2)).
- Without `--strict`, evidence of a tree with uncommitted changes is accepted with
  a warning. An edit that is made and taken back while the tests run is not seen.
- The gate knows only two forms of a report of an earlier release that has no run
  of tests. Make reports again with this release.
- A rule with `kinds = ["static"]` now accepts a report that was made with
  `--skip-tests`, or whose command started nothing, which rc.13 left unresolved:
  that is what it asks for.
- Agents: a tool call that a trace shows only in a form that is not known has at
  most a remark. Tracers were read from memory of their output, not run.
- The agreement of a judge is compared without an interval (B2).

**Execution surfaces**
- A dry run inside a shell script, a Makefile, `.mocharc.js`, `conftest.py` or an
  unknown program is not seen, and neither is a `conftest.py` that replaces the
  call of every test. Protect these files
  ([list](EVIDENCE_INTEGRITY.md#what-to-protect)).
- `robot --dryrun --name --nodryrun` and `pytest --dry-run=false` are not taken for
  dry runs.
- **A test that writes the results file itself** and then ends the process with 0 is
  believed where the runner is alone in the command and prints no sum: the file is all
  there is. rc.13 did the same. Review changes of tests that write such a file, or
  leave out `[project] results` with pytest: then it has to print its sum.
- A project without requirements in which a program prints `3 passed` without a
  test counts as one in which tests ran.

**Whose result it is**
- JavaScript: a list of titles that another file, or an object that holds it,
  changes is not seen to change. A list whose name the file uses twice counts as
  unknown, and so its tests may be inconclusive.
- Also in doubt, though it is not said: the titles of a loop with a second
  variable (`let q, name`), a `for (… in …)` and nested patterns
  (`{ a: { name } }`).
- Python's `-O` is only seen where pytest prints its warning.
- Go: an `os.Exit(0)` in a function that `TestMain` calls is not seen.

**Static analysis**
- A promise that nobody awaits is not told for a default export, `export *`, a
  path alias of `tsconfig.json`, a method of an object, or a comparison.
- Valid tests may have `traced` only: where a caught failure is given to a helper
  that raises another error, or to one of another file. Raise the error again, or
  assert behind the handler.
- Rust: `_ = catch_unwind(…)`, `if !r.is_ok()`, a thread that is started within
  the code and others are still credited; the whole list is in
  [RULES.md](RULES.md). A package that depends on itself: about 15 forms are
  credited as in rc.13.
- A helper that is real under `#[cfg(test)]` and empty without it is reported also
  for the crate's own unit tests, and so are two real helpers in a pair of `cfg`
  modules. Write one definition.
- Rust: a helper that `#[cfg(target_arch = …)]` has once real and once empty makes
  its tests `traced`, for the machine of the run is not looked up.
- `RUSTUP_TOOLCHAIN` in the environment, a tag that `go env -w` keeps and what a
  hook of `conftest.py` changes are not seen.
- C#: an emptied class that has its name by `global using Assert = …;`, and a
  helper under `[Conditional]`, keep their credit.
- Python: the tests of a base class behind `del Base` have `traced` at most, also
  where a class extends it. Write the base without `TestCase`, and extend both.
- An f-string counts like `str(…)`: one that contains a value of a helper of the
  project's own tests is taken for one of the code under test.
- TypeScript: a parameter that hides a constant is not seen in a generic function,
  nor in a method or arrow function whose return type has angle brackets.
- `.vue` and `.svelte` files are not read.
