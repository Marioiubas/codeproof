# Changelog

## [1.0.0-rc.15] - 2027-01-01

Before another audit, two tests of the audits themselves. In one, defects were planted in a private copy of CodeProof and the internal auditors looked for them without knowing of them: **they found 3 of 20.** So a small number of findings in one of our audits says little about how many defects are left, and the next audit will use another method, with planted defects of its own. In the other, tests and code tried to forge the results of their own run; what CodeProof cannot prevent there is the limit that 1.0.0-rc.14 states. This release fixes what both found in CodeProof: **three serious defects, all older than rc.14,** twelve medium ones and the low ones. No audit has looked at it yet.

### Security
- **`gate --changed-files` could run a program that the settings of the clone name.** With `log.showSignature` and `gpg.program` in `.git/config`, git started that program when the gate asked the history for a file whose newest commit is signed. The settings of a clone do not come with a `git clone` or a pull request, so this needs someone who can write to `.git`, such as an earlier step of the same job. Git is now told not to check signatures there.

### Changed
These can change a verdict or an exit code. **After the upgrade, make a new baseline report for `codeproof compare`.**

**Whose result it is**
- **A subtest that a helper starts has to have run.** A tag above `integration(t, "partial", …)` was judged by the whole test, which also passes when that subtest is skipped, so a requirement whose check never ran was `tested`. This holds for Go, `node:test` and Python's `subTest`. **Action needed** where the requirement is not tested now: run the subtest, or put the tag where the check is. With `subTest`, tag the test itself: pytest and `unittest` do not name the subtests that passed, so a tag on one cannot be `tested`, as for a subtest that is written in the test. A tag on a call of a helper that has nothing to skip a subtest with counts as before.

**Static analysis**
- **Python: what a task keeps counts only where it is asked.** `gather(…, return_exceptions=True)`, `asyncio.wait(…)` and a task that nobody awaits keep a failed assertion to themselves. A test that did not look at it had full credit. **Action needed:** await the task, or read its `result()`.
- **Java:** soft assertions kept in a field of the class count only if something calls `assertAll()` (an extension or a rule does).
- **C#:** an `Assert.ThrowsAsync(…)` or `Should().ThrowAsync()` that nobody awaits is a finding. Not for NUnit, whose form does not return a task.
- **Go:** assertions given to a `testing.T` of their own (`assert.New(&testing.T{})`) fail nobody.
- **Rust:** threads that are collected in a `vec![…]` and never joined.
- **Python:** a handler that catches the failure by a name from a tuple or an alias.
- **Kotlin:** `return@runTest` before the assertions.

**Evaluation and imports**
- **An item of a data set that has several vectors is compared with all that may be of its text.** The last one stood for the item, and could hide that it is in the training corpus. Those that name another text are counted, and the item is in doubt if no vector names its own.
- **Items that a judge gives no label count as not agreed.** They were left out of κ and of the raw agreement, so a judge that fails on the hard ones looked better than it is.
- **One report from a cluster no longer makes the others `observed`** that `kyverno apply` wrote from files.
- **Coverage:** lines past the end of a file, and lines and branches of a file that is not there, count only where they were missed. Lines that an LCOV total (`LF:`) counts as missed and does not list count too.

### Added
- **A strict gate names a changed file that a test runner or a build tool loads by itself and that no path of `[protect]` covers.** It is a warning and changes no exit code. The known files are those under ["What to protect"](docs/EVIDENCE_INTEGRITY.md#what-to-protect), which now also has `Gemfile`, `mvnw`, `gradlew`, `gradle/wrapper/`, `buildSrc/`, `go.work`, `global.json` and `nuget.config`. **If you copied the list, extend yours.**
- Where only the first tests are measured one by one for coverage, `limitations` say how many were left out.
- Requirement CP-82, with its tests in `tests/v100_rc15_{exec,match,static,accept,forms,gate,outputs}_tests.rs`.

### Fixed
- **A report of JUnit 5 could end the run with an internal error** (exit code 2): one that has only the repetitions of a `@RepeatedTest` of a class without their test, where a tag is on a row of another test of that class. Since 1.0.0-rc.10. Nothing was accepted by it.
- **Fewer false findings:** AVA's `test.macro`, a `StepVerifier` in a variable that is verified later, an assertion of a promise in JavaScript that is awaited by its name, and a test helper under `#[cfg(test)]` that returns a `Result`.
- A signed report said among its `limitations` that it has no signature. The signature itself was right.
- `render --from` of a workspace report says on the terminal and in Markdown that nothing checks it: such a report has no digest. The reports of the members have one.
- The name of a file could forge a line in the output of `discover`.
- The advice for Mocha names its own reporter: `mocha-junit-reporter` does not run with Mocha 12.
- Two tests of CodeProof had a date in them that passed.

### Known limits
- **Results that the code under test forges** are not noticed, as in 1.0.0-rc.14. Neither is a results file that contradicts what the runner prints about skipped tests, nor one that the tests write over.
- The table of files that a runner loads has those known to us and is not complete.
- Python: what `gather(…, return_exceptions=True)` returns counts as asked where it is only printed or counted, and `assert not pending` for the result of each task. A test is refused wrongly where a function that is imported is handed to a pool, or the futures to a function that reads them.
- Python: a test that waits for an event, a queue or a future counts as waiting for the task that gives it. Which task gives it, and whether before its assertions, is not looked at.
- A helper that starts a subtest is found by its type, its package and its import. One that is held in a variable, a field or a column of a table is not, and the tag is then judged by the whole test, as before.
- Java: a `StepVerifier` and another variable with a `verify` of its own need different names in a file; of two with one name, neither counts.
- A Kotlin test whose `@Throws` names the exception in full, and not by an import, can still be refused.
- All others are in [docs/AUDIT_1.0_RC13.md](docs/AUDIT_1.0_RC13.md#known-limitations).

Test suite growth: 731 to @@N@@ tests (+@@P@@%) in @@B@@ binaries, almost all of it regression tests for the audits and the reviews of their fixes.

## [1.0.0-rc.14] - 2026-12-31

Twelfth audit closure. The follow-up audit of rc.13, over the same four areas and with every finding re-checked by an independent verifier, confirmed three high-severity defects. **rc.13 did not meet the first 1.0 criterion.** All three are fixed with regression tests; the medium and low findings are fixed or documented. One of the three came with rc.13. Findings, method and what is not covered: [docs/AUDIT_1.0_RC13.md](docs/AUDIT_1.0_RC13.md). The fixes are new code, so the criterion stays open until an audit of rc.14 finds no high-severity issue. The soak and the external review have not started.

### Changed
These can change a verdict or an exit code. **After the upgrade, make a new baseline report for `codeproof compare`,** for a test that is newly refused or in doubt can show as a regression although nothing changed.

**A project in which no test ran**
- **`verify` is `INCONCLUSIVE` where it saw no test run, also without `[[requirements]]`.** A pull request that deleted or emptied `codeproof.toml` passed, and a strict gate accepted it. This holds as well for a silent `make test`, tox, nox, sbt or `zig build test` in a project without requirements. **Action needed** there: let the command print its summary, or name its results file under `[project] results`. `scan` and `verify --skip-tests` still judge the source alone.
- **A strict gate leaves a report unresolved in which no test ran,** where a rule or `require_all_checks_pass` relies on it; any other gate warns. A rule that wants no more says `kinds = ["static"]`.
- **Protect `codeproof.toml`.** The policies in the documentation do so now, with the files that configure pytest, npm and make. **Action needed** if you copied one: add the new lines ([list](docs/EVIDENCE_INTEGRITY.md#what-to-protect)). A strict gate warns when a change edits a `codeproof.toml` that nothing protects.
- **In the GitHub Action,** `verify` mode stays green on `INCONCLUSIVE` unless you set `fail-on: inconclusive`.

**Evidence for the commit**
- **A report that was made with uncommitted changes does not speak for its commit.** A strict gate leaves it unresolved, any other warns, and a remediation is inconclusive. **Action needed** where a step of the pipeline rewrites tracked files before `verify` (a lock file, generated code, `chmod +x`): commit them. A tracked file of test results that the run rewrites is such an edit too: `git rm --cached` it and let git ignore it.
- **What was edited before the tests ran counts** although the test script takes it back, and so does another commit that it leaves checked out.
- **A source file that git ignores,** and that was there when the tests ran, is named as a limitation.
- **A data set report about other data** than what was measured on is unresolved under a strict gate, and a warning otherwise.

**Dry runs and lost assertions**
- **A run that is told in its settings to plan or list the tests is no run,** also if it writes a results file: `--setup-only`, `--dry-run` in `.rspec`, `SPEC_OPTS`, `.mocharc.*` or `package.json`, Robot Framework's `--dryrun`. The strict gate accepted such a file.
- **Assertions that a run leaves out** (`python -O` with plain assertions, `debug_assert!` in a build without them) keep the level at `traced`.
- **Go:** a `TestMain` that prints the failure and then ends with 0 is `CP003` in more forms; for others that may be right, `limitations` say so.

**Contracts of agents**
- **A tool call that a trace shows in an unusual form is not passed over.** One whose span has only a `*.span.kind` was counted under the name of the span, and a contract that forbids the tool passed. Now also events and log records that name a tool are asked what a call is asked. Where the name is not certain, the contract is inconclusive with the reason. **Action needed** then: record the tool as `gen_ai.tool.name`.
- **Health checks do not fill up the trials.** A contract is judged with and without the traces of a single request, query or connection, and the worse verdict counts. Forty-nine health checks beside one run were fifty trials. **Action needed** where completion or an `output_schema` fails because of them: filter them out of the export. Identical runs without a `trial` number get a limitation.
- **Log records that belong to no trace** are named, and leave the contract inconclusive if one shows a call.

**Whose result it is**
- **JavaScript: titles that a loop makes from a list** are only known when nothing in the file may change the list. A test of the loop could speak for one that did not run. **Action needed** where a run is inconclusive now: give the list a name of its own, and use `for (const … of …)`.

**Static analysis**
- **A caught failure that is kept is followed to what becomes of it.** When it is only printed, returned to nobody or left, the assertion earns nothing. When it is given to another function, the test is `traced` at most unless that function asserts. **Action needed:** raise the error again.
- **An `async` function that nobody awaits is always true.** `assert.ok(isAllowed("root"))`, `expect(load(2)).not.toBe(5)` and, in Python, `assert allowed("root")` are findings if the function is one of the project.
- **A helper counts by the definitions that the run has.** An emptied one kept its credit when its old text stood in a file or a branch that is not built (`#[cfg(any())]`, `//go:build ignore`).
- **"Not yet implemented" and the like** are known as unwritten code in every language, where a function does nothing else.
- **Rust: a caught panic** counts only where its result is judged, not where it is dropped (`.ok();`), logged or left in a variable.
- **Ruby and Python:** more forms of a test that is replaced further down.
- **One false finding less:** an f-string that contains a value of the code under test (`assert f"{refund(5, 3)}" == "2"`) counts like `str(…)`.
- **Rust:** beside a check that a `#[cfg]` may leave out, a `debug_assert!` does not vouch for the test in a build without debug assertions (`--release`).

**Other**
- **SQLite contracts** refuse every function whose name ends in `_query`: `sha1_query` could read an outside file. A column or a table may have such a name.
- **`pack verify`** opens nothing that the lock file names outside the pack, and no link or pipe there. If `.codeproof` itself is a link, it ends with 2.
- **`attest eval-run`** refuses a report that was changed after it was sealed.
- **`fleet`** reads `*.JSON` too, and names a subdirectory that has newer reports; the repository then counts as inconclusive.

### Added
- `scan --diff` prints a note when a change takes one of several tests from a requirement. It changes no exit code.
- Requirement CP-81: the fixes of this audit, with its tests in `tests/v100_rc14_{accept,agents,runs,match,static,tags}_tests.rs`.

### Fixed
- Time that grew with the square for very many Rust modules (new in rc.13), for calls in a `TestMain`, and for the tool calls of a long agent trace.
- **A report of JUnit 5 could end the run with an internal error** (exit code 2): one that has only the repetitions of a `@RepeatedTest` of a class without their test, where a tag is on a row of another test of that class. Since 1.0.0-rc.10. Nothing was accepted by it.
- The name of a contract could forge a line in the output of `doctor`.
- `mocha --dry-run=false` was taken for a dry run.
- A sentence in the entry for rc.13, on remediations that are about models only.
- **Install instructions:** the README, the documentation and the examples for the GitHub Action, GitLab and pre-commit named v0.39.0, which was never released. They name v1.0.0-rc.14.
- **"What to protect" names 15 more kinds of files** that a runner or its tools load by themselves (`vite.config.*`, `build.rs`, `junit-platform.properties` and others), and the printed policies protect those of Python and Node. **If you copied the older list, extend yours.** It has the files known to us and is not complete. The guide now also says to start pytest as `pytest`, not as `python3 -m pytest`.

### Known limits
- **Code that deceives its own test run.** CodeProof does not protect against code written to deceive its own test run. The code under test, the tests and their helpers run together with the test runner, usually in the same process, and can change what it reports, also at the level `tested`. Isolated mode does not prevent this. Review changes from people you do not trust, also when the gate accepts them. This was so in every release and is now stated.
- **A results file** that a test writes itself is believed where the runner is alone in the command and prints no sum (as in rc.13).
- **An approval** covers a state of the protected files, not one change: until it expires it can be used again. Keep `--valid-for` short.
- **A dry run** inside a script, a Makefile, `.mocharc.js` or `conftest.py` is not seen. Protect these files.
- **Agents:** tracers were tested with traces written from memory, not with their real output.
- **Some valid tests earn `traced` only,** such as those that give a caught failure to a helper that raises another error, or those of a base class behind `del Base` (since rc.13; write the base without `TestCase`, and extend both).
- All others are in [docs/AUDIT_1.0_RC13.md](docs/AUDIT_1.0_RC13.md#known-limitations).

Test suite growth: 731 to 2078 tests (+184.3%) in 121 binaries, almost all of it regression tests for the twelve audits and the reviews of their fixes.

## [1.0.0-rc.13] - 2026-12-30

Eleventh audit closure. The follow-up audit of rc.12, over the same four areas and with every finding re-checked by an independent verifier, confirmed five high-severity defects. **rc.12 did not meet the first 1.0 criterion.** All five are fixed with regression tests; the medium and low findings are fixed or documented. None of the five came with rc.12. Findings, method and what is not covered: [docs/AUDIT_1.0_RC12.md](docs/AUDIT_1.0_RC12.md). The fixes are new code, so the criterion stays open until an audit of rc.13 finds no high-severity issue. The soak and the external review have not started.

### Changed
These can change a verdict or an exit code. **After the upgrade, make a new baseline report for `codeproof compare`,** for a test that is newly refused or in doubt can show as a regression although nothing changed.

**Test runs**
- **`node --test`: a mapped test that is missing from Node's complete list did not run** (`not_tested`), as it already was with TAP. A file whose tests failed and that then ended with `process.exit(0)` counted as passed. This also holds for a test that a name pattern, `--test-only` or `--test-shard` leaves out. **Action needed** with shards: run all of them in one command, or name the results files of all under `results`. Where it is not sure that the list is whole, the report says so as a limitation.
- **`pytest -q a && pytest -qq b`** is no longer refused, and a run in it that ends early has its limitation.
- **`pytest -v` in the broker** works again: paths of the staged copy are those of the project.
- **Go:** a `TestMain` that ends with 0 although a test failed is found in more forms (`if code > 1 { os.Exit(code) }`).

**Whose result it is**
- **A script of the project is read whatever it is given.** `scripts/test.sh ci` (or `install`, `add`, `sync`, `build`) was taken for a program that installs something, and a skipped test could get the pass of a test of the same name in the project beside it.
- **Makefiles are followed in their plain forms only.** What leads to a project beside this one in these is refused as before, now also for `$(PKGS:%=test-%)` and static pattern rules. For everything else there is a remark: if a directory beside the project has the same test, and the result does not say where it was made, `limitations` names it when anything that `make` reads can lead there. **This remark is also there for many Makefiles that are fine.** `pytest -v` takes it away, and so does a `test_command` that calls the runner itself.
- **A name that has a skip and a pass credits nobody, now in all output that names what passed:** TAP, node's report, pytest and `go test -v`. **Action needed** where a run is inconclusive now: give the two tests names of their own, or a results file for each run.
- **Results of pytest whose `rootdir` is gone** (a copy in a directory for temporary files) are not those of this project, unless the command uses a container or another machine.
- **Test files that an ignore file or a leading dot hides** are read when results are told apart, if git tracks them.

**The gate and evaluation**
- **A signed remediation counts for the commit whose code it judged.** A report about a model, an agent, a data set or infrastructure that stood first in it could make it count for another change. A remediation that is about models only counts at another commit as well (corrected in 1.0.0-rc.14: this said the opposite), and a rule with `subject = "model"` on `remediation.*` does not match a report of mixed decisions any more. **Action needed:** gate each kind of evidence by a rule of its own.
- **`codeproof monitor` needs more items near 100 %.** With reports of `eval trials` it called a release good several times as often as it promises. With as many items on both sides it takes 5 to 22 % more; the message says when the baseline is what has too few.
- **Failed requests no longer lower a latency or a cost** in `eval model` and `eval serving`, and the report counts them.
- **Copies in a data set are counted:** the new `distinct_items`, with a limitation that the gate shows when much of the set is copies.
- **Contracts of agents** see calls in more fields than `tool_calls`; one about a tool that nobody called says so, and a call that is there twice under two ids is inconclusive.
- **OPA:** an evaluation that reports `errors` is refused, whatever its `deny` says.
- **Contracts on SQLite** cannot use `fsdir` and `zipfile`, which read other files, or `sha3_query`, which runs SQL out of a text.
- **`audit cosign --previous`** refuses a checkpoint that this witness never signed. `--former-key` names the public key that it had before.

**Static analysis**
- **A Python or Ruby test that something further down in its scope replaces** (`test_refund = lambda self: None`, `alias_method`, a loop, `setattr`) is reported and earns nothing; until now only a second `def` or `class` was seen. Where that cannot be told, the requirement is worth `traced` at most, also if other tests have it, and `limitations` name the line. A file that runs `exec` or writes to `globals()` puts all its tests in doubt.
- **A handler that only logs drops the assertion, whatever the logger is called** (`log.error`, `_logger.LogError`, `Sentry.captureException`). A failure that the handler only stores (`self.failed = True`, `self.errors.append(e)`) never earns full credit any more: where a hook that runs after the test names it, the test reads it again, or a fixture of another file is given it, the requirement is worth `traced` at most, with a limitation; else it is refused. The same holds for a helper of the file that stores the failure, in Python and Java; in the other languages its tests are refused. **Action needed:** raise the error again. A loop that tries again until an assertion holds, and logs with `log.error`, is refused as well; put the assertion behind the loop.
- **Weaker for a default gate:** a test whose handler prints and stores the failure was refused by rc.12. If a hook names what is stored, or the test reads it, `verify` now passes with a limitation and `gate` accepts with a warning; `gate --strict` and `min_level = "tested"` do not.
- **An assertion under a name that is always `False`** in Python, or under such a local of JavaScript or Java, earns nothing.
- **Rust macros are judged by what they expand to,** also those of another crate of the repository, and each arm by itself: a macro that checks nothing earned credit by its name. When some arms check and others do not, `limitations` say so. A module that is named like a dependency is no longer taken for it.
- **Rust: a panic that is caught and only printed** (`if let Err(e) = catch_unwind(…) { eprintln!(…) }`, the same with `spawn(…).join()`) drops the assertion, as a handler does in the other languages.
- **Fewer false findings:** NUnit's `Assert.ThrowsAsync` without `await`, `assert.Equal` of gotest.tools under another name, tape's `t['throws']`, Kotest's `ExpectSpec`. An `async` lambda in a C# `ForEach` is reported.
- **Unneeded remarks are gone** from tags of C# on a line of their own; a tag on a row of `parametrize` has one.

### Added
- `verify` and `doctor` point out a coverage or mutation floor between 0 and 1: `0.9` is 0.9 %.
- Kyverno reports of `openreports.io`.
- Requirement CP-80 and its tests: `tests/v100_rc13_{accept,eval,runs,match,static,tags}_tests.rs`.

### Fixed
- Time that grew with the square for very many mocks in one Java class (new in rc.12).
- Two sentences in the entry for rc.12, on Kani logs and on a command that does not exist.

### Known limits
- **Makefiles:** a link to a project beside this one that has another name is not seen when a variable that is set again leads to it.
- **`node --test` behind a script** (`sh ci.sh`) that loses a test only gets a limitation.
- **Rust:** a macro of which one arm checks nothing is credited with a limitation, and `strict` does not stop it.
- **Python and Ruby:** a test that is replaced through another name of its class (`T = TestA; T.test_x = …`), a metaclass or `prepend` keeps its credit.
- All others are in [docs/AUDIT_1.0_RC12.md](docs/AUDIT_1.0_RC12.md#known-limitations).

Test suite growth: 731 to 2000 tests (+173.6%) in 115 binaries, almost all of it regression tests for the eleven audits and the reviews of their fixes.

## [1.0.0-rc.12] - 2026-12-29

Tenth audit closure. The follow-up audit of rc.11, over the same four areas and with every finding re-checked by an independent verifier, confirmed four high-severity defects. **rc.11 did not meet the first 1.0 criterion.** All four are fixed with regression tests, and so is a fifth that the verifiers put just below "high"; the medium and low findings are fixed or documented. None of the four came with rc.11. Findings, method and what is not covered: [docs/AUDIT_1.0_RC11.md](docs/AUDIT_1.0_RC11.md). The fixes are new code, so the criterion stays open until an audit of rc.12 finds no high-severity issue. The soak and the external review have not started.

### Changed
These can change a verdict or an exit code. **After the upgrade, make a new baseline report for `codeproof compare`:** against one of rc.11, a skipped mapped test or a suite that failed can show as a regression although nothing changed.

**Skipped tests and evidence levels**
- **A mapped test that the source skips, and that no result shows passing, keeps its requirement at `traced`,** also when the skip is suppressed with a reason or within `max_skipped_tests`. Up to now the other tests of the requirement spoke for it. The strict gate then escalates, and so does a policy with `min_evidence_level = "tested"`. **Action needed:** run the test, take the tag away, or state `min_level = "traced"`.
- **`describe.todo` and `suite.todo`,** also `describe.todo('x')` without a function, are skipped tests (`CP002`). With a budget of 0, `verify` ends with 1.
- **A tag over a test that is commented out, or over a call with a title that is not read as a test** (`itIf(ci)("pays", …)`), keeps the level at `traced` unless a result shows that call passing. Another call with the same title, whatever it is, takes that away: write the test with `it` or `test`. A tag over a suite in which no test is written (`describe("store", () => { contract(); })`), or over a wrapper that changes the title of its suite, keeps the level at `traced` as well: put it over the tests.

**Test runs**
- **`pytest -q` that prints no sum is inconclusive.** It prints no header, so a run that ended itself with exit code 0 after a failed test passed. The verbosity is read from the command, `PYTEST_ADDOPTS` and the configuration files. A log file that is only shown on failure is no console, and the report says so. The same holds for `python -m unittest`, Bun's `dots` reporter, and several runs in one command. **Action needed** where a `conftest.py` or a plugin takes the sum away: write JUnit XML and name it under `results`.
- **A loop over the members of a repository** in which points follow the last sum is inconclusive. Write the runs out (`pytest a && pytest b`).
- **A mutant is killed by a test that failed or by an error that ends a run,** no longer by any exit code. A run that a checker in the same command refused (`mypy . && pytest`) is an infrastructure error, and a score that reaches its floor only without such mutants is `INCONCLUSIVE`. **Action needed:** run type checkers and linters apart from the tests that mutation starts.
- **`codeproof remote`** says as a limitation that it shows no single test, and the gate warns of it.
- **The MCP tool `suggest_fixes`** is no longer called read-only where the server may run tests (`--allow-exec`).

**Whose result it is**
- **One run that is given tests of two members** (`pytest tests ../b`) counts for the project only when the result cannot be the neighbour's. Before, the pass of a test of the same file and name in `../b` covered a skipped one here. The same holds for `unittest -s ../b`, `go test -C`, `cargo --manifest-path`, `mvn -f` and `gradle -p`. **Action needed** where such a run is inconclusive now: one command, with one results file, for each member.
- **Now inconclusive as well:** a crate or a module of one name in two members that one command tests, and a run that is given more than 64 directories outside.
- **A run in a directory that the command, a Makefile, a sourced script or a function can set to one outside the project** (`D=../b; cd $D`, `. ./go.sh`) is inconclusive where that one has the same test file. Before, it was credited with a remark. **Action needed** where the run is here: name the directory itself (`cd svc && pytest`).
- **A list of `unittest -v` on stdout** is no evidence when stderr has the sum of a run.
- **A test file that git ignores and that the command names** is credited with a remark.

**The gate**
- **A strict gate that asks for `remediation.*`** leaves a report unresolved when the fix was only judged by a default gate, or when the report is older than rc.12 and does not say. **Action needed:** gate the fix with `gate --strict` and run `codeproof remediation` again.
- **Probes of `[infra]`** are judged on their own output only; one that times out is stopped with what it started.
- **Results in a form that is not known** are refused: a `failures` field that is no list (conftest, OPA), a field that is there twice in a request, Prusti numbers that do not agree. A Kyverno summary of an unknown form is inconclusive. A Kani log without its closing `Complete - …` line keeps its verdict, and the report names that as a limitation, which the gate prints. (Corrected in rc.13: this entry said that such a log is inconclusive.)
- **`approve --approved-by`** refuses a name that is empty or cannot be read.

**Static analysis**
- **New findings:** `.catch(console.error)` and other handlers, whatever their name, that drop the failure of an assertion (`CP003`); Java tests of nothing but their own Mockito mocks (`CP013`); Kotlin mocks of a set-up method that the test itself calls; C# and Go tasks that nobody waits for; Vitest's `{ only: true }`; an unawaited `test.step` of Playwright; `assert [x]` in Python; `expect(() => load()).not.toThrow()` on an async function.
- **Fewer false findings:** Python overrides that call `super().test_x()`; Java's `assert` where the build leaves it on, with a limitation; Go helpers named `Test…` that take more than the handle; Rust helpers under `#[cfg(test)]`; assertions of `serde_test`, `itertools` and other declared dependencies.
- **Tests that were not found before:** methods of Python classes that extend a `TestCase` through a class of another file. The number of tests can change.

**Evaluation**
- **Errors of the baseline no longer hide a regression.** `eval compare` and `codeproof monitor` counted an item that the baseline could not answer as its wrong answer. Now it is taken both ways, and the result is `INCONCLUSIVE` where that decides. **Action needed:** run the baseline again for the items with errors, and make reports of earlier releases with `baseline_errors` above 0 again; their verdict stays as it was written.
- **A sliced baseline that records errors only for the whole** makes more slices inconclusive in `codeproof monitor`.
- **`eval model` records what it sent:** temperature, seed, token limit, and the SHA-256 and length of a system prompt. The gate warns of a system prompt.
- **`curl` is called without `~/.curlrc`,** and without a proxy for a server on this machine.
- **`audit verify-log --witness-key`** reads each key it is given: one that cannot be read is an error. Only `--witnesses N` asks for witnesses.

### Added
- **The test command is shown without its secrets** in reports, messages and `doctor` (`DB_PASSWORD=…`, `--api-key …`). What is run, and what is signed, is the command as it is written.
- Answers that a length limit or a content filter cut off are counted and named; `pack install` warns when it installs an older version.
- Fields in reports, all additive: `baseline_no_answer`, `baseline_empty`, `no_answer`, `empty`, `cut_off`, `fresh_strict`, `forgets`, and the settings of `eval model`.
- Requirement CP-79 and its tests: `tests/v100_rc12_{accept,log,runs,match,static,tags}_tests.rs`.
- **Library:** new public fields `Prediction.finish_reason` and `EndpointRun.sent`, and new fields in the analysis of a file. Code that builds these with a literal has to name them.

### Fixed
- **`X-Api-Key` headers and passwords in URLs** could stand in error messages.
- **`compare`** took another running time in a message for a regression.
- **The test suite** takes about 40 % less time on Windows by estimate; the same cases are judged.

### Known limits
- **A quiet run in a script or behind an echo-less Makefile** can still hide a crash, with a limitation; the strict gate refuses it (level `traced`).
- **Two remarks do not stop a strict gate:** a command that starts the tests through a program that is not read (tox, just, docker), and one whose arguments are put together when it runs, beside a member with the same test. They are in `limitations`.
- **A plugin that runs each test several times,** or a `conftest.py` that collects from elsewhere, is not seen when results are told apart.
- **A stand-in in a Python fixture of a mixin or of a class in another file** can be credited in an override that hands it on.
- **`gate --log-checkpoint`** does not look at witnesses.
- All others are in [docs/AUDIT_1.0_RC11.md](docs/AUDIT_1.0_RC11.md#known-limitations).

Test suite growth: 731 to 1920 tests (+162.7%) in 109 binaries, almost all of it regression tests for the ten audits and the reviews of their fixes.

## [1.0.0-rc.11] - 2026-12-28

Ninth audit closure. The follow-up audit of rc.10, over the same four areas and with every finding re-checked by an independent verifier, confirmed eight high-severity defects. **rc.10 did not meet the first 1.0 criterion.** All eight are fixed with regression tests, and so are two that the review of the joined fixes found in rc.10 as well; the medium and low findings are fixed or documented. None of the eight came with rc.10. Findings, method and what is not covered: [docs/AUDIT_1.0_RC10.md](docs/AUDIT_1.0_RC10.md). The fixes are new code, so the criterion stays open until an audit of rc.11 finds no high-severity issue. The soak and the external review have not started.

### Changed
These can change a verdict or an exit code.

**The strict gate**
- **A requirement counts only when each of its tests was seen to run** (level `tested`). Up to now a green exit code was enough (`traced`). `verify` and the default gate are unchanged. **Action needed:** let the runner name its tests (`pytest -v`, `python -m unittest -v -b`, `node --test --test-reporter=tap`, `go test -v`, `cargo test`, `ruby test_x.rb -v`) or configure a results file. If that is not possible, state `min_level = "traced"` in a rule about `requirement.*` of its own.
- **A report that names no commit** is accepted only where the files are seen to be the same. **Action needed:** where git refuses the checkout, set `safe.directory`.
- **A link that could not be read** blocks where paths are protected.

**Configuration**
- **`codeproof.toml` with two requirements whose ids are the same, or differ only in upper and lower case** (`R1`, `r1`), is refused with exit 2. The tests and contracts of one counted for the other. **Action needed:** give each its own id.

**Test runs**
- **A run that prints no summary passes by its exit code only if the command cannot lose that code.** `$(…)`, npm's `pretest`, `--silent`, `if`, loops, `eval` and others hid a crash. This also covers ctest, rake, dotnet, mix, swift, ava, prove and bats. **Action needed** where a quiet runner stands in such a command: let it print its summary, or name the runner alone in `test_command`.
- **A run that began and has no summary is inconclusive,** and a test that its output names as failed is failed, whatever the exit code. `verify` then ends with 1.
- **Gradle:** a failure or skip kept from an earlier run counts, and a pass kept from one has a note. `--rerun-tasks` runs the tests. Turborepo with `cache hit, suppressing logs` is inconclusive; use `--force`.
- **Skips in coloured output** and in the newer reporters of Vitest, Mocha, .NET and Bun are seen.
- **Tests that were left out** (`1 deselected`, `1 filtered out`) give a note.
- **A member of a workspace is not credited with a test of another member** that has the same name, when the command starts elsewhere.
- **A results file whose own time lies more than a day before the run** is stale, also when the command has just copied it.
- **A row of a table is not verified** when the results show the other rows and not this one, or when its function checks nothing. This now holds for a tag above the first row as well.

**Static analysis**
- **New findings:** `Ignore` and `Explicit` on NUnit fixtures, Minitest's message in the place of a value (`assert v, 99`), an unawaited `expect(async …).not.toThrow()`, `toEqual(expect.anything())`, asserted lambdas, results dropped in Rust's `thread::scope`.
- **Fewer false findings:** CP009 on Go and Rust tests whose values the tested code can change (Go's standard library: 181 to 9), CP008 on Express middleware, CP003 on tape and tap. A Go fake that only the test itself calls is no longer reported.
- **Tests that were not found before:** tape, tap, `nt.test`, `Deno.test`, Go's fuzz targets and examples. The number of tests can change.
- **A stand-in made in a fixture or a set-up method** gives a note on the requirement when nothing else is tested.
- **A file that would take too much work** is named and not analysed; the run is inconclusive. It could end the run, and the API server.

**Evaluation**
- **`eval compare` uses another interval** (`exact-paired-restricted-estimate`). Verdicts near the margin can change in both directions: the old one passed a loss equal to the margin too often. Few differing items no longer make it inconclusive by themselves; `--min-discordant 10` brings that back. `--seed` has no effect.
- **The contamination check also compares what a reader sees:** HTML references and tags, accents, full-width letters. A clean set can become inconclusive.
- **`eval judge` and `eval trials`** refuse the same file twice.
- **`golden lock`** refuses another `--name` in the same lock file. **Action needed:** one file per set.
- **`fleet report`** takes the trend from anchored reports only, when there is an anchor.

### Added
- **A workspace report** shows for each member how many requirements are verified, and their reasons and limitations.
- **`python -m unittest -v` and Minitest `-v`** name their tests, so they reach `tested`.
- The MCP tools `check_dataflow` and `discover_requirements` name files that were not analysed (`unanalyzed`).
- Requirement CP-78 and its tests: `tests/v100_rc11_{accept,log,runs,match,static,tags}_tests.rs`.
- **Library:** new public fields in `model::FileAnalysis`, `RunSkips`, `ResultHints` and `accept::policy_layers::LayerTrust`. Code that builds these with a literal has to name them.

### Fixed
- **An edit hidden by `skip-worktree` or `assume-unchanged`** was called clean by `verify`.
- **`go test | go-junit-report -set-exit-code`** was refused although all was well.
- **Coloured `cargo test`** with equal test names was inconclusive.
- **A lock file of the log that a crash left empty or cut off** is taken over after 5 seconds if its writer is certainly gone.
- **On Windows, results whose path is written with `/`** (`C:/work/tests/a.py`) were not found for their tests: a pass gave no evidence.
- **Time that grew with the square** of the size: chained names, nested tagged subtests, long call chains, and Kotlin and Go tests with many locals.
- Percentages such as 99.95 in messages, and the name of a report that is missing from a fleet.

### Known limits
- **Go tests that check only a value they handed over themselves** are not reported if the code could have changed it.
- **A quiet run in a container, over `ssh`, in a loop or a workspace** is inconclusive.
- **Runs started by tox, just, nx, Turborepo, docker or a script in another language:** where they start is not seen, so in a repository with several members a result can be that of a namesake. A note says so where another member has the same test file.
- **A summary without names** beside a run that names its tests gives a missing test of that language the level `traced`. The strict gate refuses it.
- **`assert obj.method`** without its brackets is not reported.
- **The default gate** accepts a report without a commit for changed code with a warning.
- All others are in [docs/AUDIT_1.0_RC10.md](docs/AUDIT_1.0_RC10.md#known-limitations).

Test suite growth: 731 to 1805 tests (+146.9%) in 103 binaries, almost all of it regression tests for the nine audits and the reviews of their fixes.

## [1.0.0-rc.10] - 2026-12-26

Eighth audit closure. The follow-up audit of rc.9, over the same four areas and with every finding re-checked by an independent verifier, confirmed seven high-severity defects. **rc.9 did not meet the first 1.0 criterion.** All seven are fixed with regression tests; the medium and low findings are fixed or documented. One of the seven came with the fixes in rc.9, two came with them in part, four are older. Findings, method and what is not covered: [docs/AUDIT_1.0_RC9.md](docs/AUDIT_1.0_RC9.md). The fixes are new code, so the criterion stays open until an audit of rc.10 finds no high-severity issue. The soak and the external review have not started.

### Changed
These can change a verdict or an exit code.

**Test runs**
- **A command that exits 0 although its runner says that tests failed is no pass** (`|| true`, `| tee log`, `-` in a Makefile, `testFailureIgnore`). The mapped test that failed is `Failed`; any other failure, a run without its last sum, and a known runner that printed no sum and whose exit code the command hides are inconclusive (exit 3). **Upgrade note:** let the command keep the runner's exit code (`set -o pipefail`, `|| exit 1`), and run a suite whose failures are known in a step of its own; there is no setting for one. [docs/EVIDENCE_MODEL.md](docs/EVIDENCE_MODEL.md) says what counts as run again.
- **A name in `tests` that no test has is told.** The requirement is inconclusive if the output names every test that ran and this one is not among them.
- **`go test -json` is read.** CodeProof recommended it and did not read it.
- **Skips count for every runner that is read.** A test that the output names only as skipped is not verified; one that may be among skips that are only counted has a note.
- **One name with a skip and a pass in one suite credits nobody.** Rows, repeated tests and computed titles can have the name of a test that was skipped. **Upgrade note:** a report that merges two projects or browsers into one suite is inconclusive when one of them skipped the test.
- **A tag on a row of a table is about that row,** in the source and in the results. A row that was skipped does not satisfy it.

**Static analysis**
- **A tag on a subtest that only calls the code and checks nothing** was satisfied when its body was imported, wrapped or a method. Names are followed now, and what cannot be followed is said.
- **CP013 sees stand-ins that give back objects,** and one check that a stand-in was called no longer silences it for the whole test. A test between certain and valid has a note and no finding.
- **Directories such as `test-utils` and `test_support`** beside the source are test code.
- **`expect<T>(…)`,** checks taken from the context of tap, tape and ava, and checks in a callback that is handed over are seen.
- **Rust:** a requirement whose checks all stand in tasks that nothing visibly waits for has a note.

**Acceptance**
- **A protected path stands for what it leads to.** A change behind a symbolic link, or behind a linked directory, is a change of the protected file, and an approval binds the content that was reached. **Upgrade note:** approve links again, and files whose names hold control characters. A pattern such as `**/???*` that would have to look at too much behind links gives a warning.
- **`git replace` and grafts in the clone are ignored.**
- **The gate says which directory a report is about,** and warns when none is about the top of the repository.
- **A policy layer cannot accept a confidence below 80%** where its base does not.
- **Kubernetes objects of other kinds that hold containers** (Argo `Rollout`, Knative `Service`, `PodTemplate`) are inconclusive. `--skip unknown_kind` leaves them out.
- **A share that is no whole number of items** counts as the next one down for a minimum: 0.93 of 20 is 18.
- **`eval sample-size`** gives the number that a Wilson interval needs.
- **`fleet report --log`** names a report that the log has and the directory has not. If the decision about it did not accept, an older pass is inconclusive.
- **`audit verify-log --key` without `--checkpoint`** is refused. It checked nothing.
- **A contract's `method` and address** may not hold control characters.

### Added
- **The limitations of a requirement stand in every output:** terminal, Markdown, HTML, SARIF, converted evidence, the gate and its decision. They were in the JSON only.
- Requirement CP-77 and its tests: `tests/v100_rc10_{accept,log,runs,match,static,tags}_tests.rs`.

### Fixed
- **`export intelos` bound a decision to the commit of the export** instead of the one that was judged. Where no commit is known, a limitation says so.
- **A test that passed was "never observed running"** when tests printed text without a line end (`--nocapture`), with `--include-ignored`, for Python mixins, and for two crates with a test of the same path.
- **Inherited `@ParameterizedTest` and `@RepeatedTest`** under Gradle; the message says what to write where its report cannot tell them apart.
- **Tests that a helper package of the workspace makes** are seen; their pass was credited to a skipped test of the same name.
- **An approval of a Git LFS file** was refused when the file was not fetched.
- **A witness's key was held against the time of another signature.**
- **Certain letters in a docstring** (`İ`) ended the scan of the file.
- **Time that grew with the square** of the size: nested groups in Ruby, Kotlin and C#, and JavaScript objects whose methods call each other.
- **Valid tests that were flagged:** Kotlin's `spyk`, `mockkObject` and Turbine, functions under `TYPE_CHECKING`, private constructors.
- A table test in Go over a fixed array, a qualified `AssertionScope`, and `exclude` over a file that a requirement names.
- **Three fields of a report were printed unescaped** when somebody else's report was rendered (`source_tree_hash`, `formats`, `diff_base`).
- **`remote --cmesh` with a relative path** never started.
- A test that passed only on a second try has a note.

### Known limits
- **A runner inside a script, a Makefile, an `if`, a loop or `$(…)`** whose exit code is hidden there and that ends without a sum still passes at the level `traced`: CodeProof does not read those. Name the runner in `test_command`.
- **Summaries that are not read:** Ginkgo, gotestsum, WebdriverIO, Cypress, sbt, Flutter, Pester, Catch2, Zig, Foundry.
- **Node's `dot` reporter behind a hidden exit code** is inconclusive, also when all is well.
- **Links inside a submodule** are not followed.
- **Stand-ins from `conftest.py`, a base class or a helper** are not seen.
- All others are in [docs/AUDIT_1.0_RC9.md](docs/AUDIT_1.0_RC9.md#known-limitations).

Test suite growth: 731 to 1679 tests (+129.7%) in 97 binaries, almost all of it regression tests for the eight audits and the reviews of their fixes.

## [1.0.0-rc.9] - 2026-12-25

Seventh audit closure. The follow-up audit of rc.8, over the same four areas and with every finding re-checked by an independent verifier, confirmed nine high-severity defects. **rc.8 did not meet the first 1.0 criterion.** All nine are fixed with regression tests, and so are those that the reviews of the fixes found in rc.8 as well. None of the nine came with rc.8: one came with the fixes in rc.7, eight are older. Findings, method and what is not covered: [docs/AUDIT_1.0_RC8.md](docs/AUDIT_1.0_RC8.md). The fixes are new code, so the criterion stays open until an audit of rc.9 finds no high-severity issue.

### Changed
These can change a verdict or an exit code.

**Test results**
- **A result counts for a test only when nothing else in the project can have made it.** JavaScript and Python results that name no file, or a path that fits several, are inconclusive; the reason names the test in the way. Use output with file names: JUnit, `pytest -v`, node's TAP.
- **A test that failed as expected is no evidence:** `xfail`, `expectedFailure`, `test.failing`, Playwright's `test.fail()`. Where `pytest -q` reports one and CodeProof cannot find its mark, the mapped tests are inconclusive; `-v` or JUnit output tells them apart. pytest also says that such a test passed (`XPASS`) when a subtest in it failed as expected. With `-v`, the test is no evidence then. If the output does not tell, a test that names `subtests` or `subTest` is inconclusive, and one that may reach a subtest through other code has a note. **Upgrade note:** so `pytest -q` with an `xfail` that has a condition or comes from `conftest.py` can now exit 3. With `pytest -q -ra` a test that was skipped or deselected without being named can be verified, as with `-q` alone; the report has a note on it.
- **The path in a result is that of the directory in which the run started.** When a script or `make` starts it and a package has a file at the same path, all paths of the run decide; when they do not, the result is inconclusive. **Upgrade note:** a root test with a twin in a package can lose its credit this way; [docs/RUNTIME_EVIDENCE.md](docs/RUNTIME_EVIDENCE.md) says how to tell them apart.
- **A Rust file that no `mod` declares is not compiled,** and gets no result.
- **A named skip is made up for only by a pass of the same test.** With `unittest -v`, a skipped test took the pass of a mixin's test of that name.
- **"Never observed running" is said only of a test whose reported name is known.** Computed titles and display names are inconclusive instead.
- **A run that says that nothing ran is no pass:** `make` with "is up to date" or "Nothing to be done", and `--co` in pytest's `addopts` or a `package.json` script. The same decision is now made for `codeproof remote`. A `make` target with a stamp file counts as a run without tests.
- **A requirement whose `files` match no file is inconclusive.** It kept its verdict, so a rename could turn a failure into a pass.
- **`--collect-coverage` with a run in which no test ran** is no coverage.
- **Test commands get an empty stdin.** Before, they inherited CodeProof's and could wait for it. **Upgrade note:** what is piped into `codeproof verify` no longer reaches them.

**Static analysis**
- **A tag on a subtest needs a check that can fail that subtest,** also when its body is a named function, a helper, a wrapper or a table row. The rule is that of whole tests. When it is certain that nothing in it can fail, the requirement is not verified; when CodeProof cannot tell, it is verified and the report says so. That goes for fakes and other objects that a subtest hands over, too.
- **CP013 is read from the syntax tree** (Python and JavaScript): `patch.object`, `mocker`, `monkeypatch`, `spyOn`, stand-ins over several lines. Reported only when it is certain that the asserted value is the test's own.
- **CP001: a Python function that is only a docstring** is a placeholder when something says that it should do more: a value it is annotated or described to return, or a use that `None` would break.
- **CP003:** checks in a pool or a future whose result nobody reads, page objects without `await`, and emptied `expect` wrappers are no checks. Playwright fixtures, Cypress commands and checks handed over by reference are followed.
- **Rust tests that fail by returning `Err`** are credited. A test that only succeeds is still flagged. `cfg_attr(miri, ignore)` is no skip.
- **One skipped row or `rstest` case** no longer parks the whole test.
- **`scan --diff` judges the base by the base's configuration.** A change could call its own findings old by changing it.

**Acceptance**
- **How git checks a protected file out is part of the change.** A line in `.gitattributes` can turn an unchanged script into another. (Settings outside the repository, such as `core.autocrlf`, are not looked at.) **Upgrade note:** adding `* text=auto` counts as a change of every protected text file.
- **A protected file that is changed in the commit and put back in the index or the work tree** is a change, and an approval covers a deletion only if it was given for one.
- **A keyring without the key of `--log-key`** is refused (exit 2), as is a revoked or expired one. **Upgrade note:** list that key in the keyring before you upgrade.
- **Limits outside their range are refused** (exit 2), for example `--max-overlap 5` or `min_mutation_score = -1`. Leave the key out for "no limit".
- **Evidence at a confidence level below 80%** gets a warning, and is unresolved in strict mode, unless the policy sets `min_confidence`.
- **An AegisQ report that only counts** still exits 0; the message now says that it is an inventory and neither pass nor fail.
- **A revocation that would revoke nothing is refused** by `audit append`: any 12 or more hexadecimal digits have to be in `revoked_key_ids`, or in a field for other things such as `note`. Logs with older records are read as before, and `audit verify-log` names what they mention and nobody revokes.
- **`gate` refuses a `--decision-out` that is one of the files it reads** (exit 2). Other commands refuse to write over keys, policies, logs, configuration, approvals and attestations that they are given by an option or an argument. A `codeproof.toml` that they find by themselves is not checked.
- **A gate that fails after it has decided leaves an empty file** where an older decision was, with the same mode and owner; a symbolic link inside the repository is removed instead. **Upgrade note:** a script that only looks whether the file exists has to look at the exit code. Every CodeProof command refuses an empty decision.

**Commands**
- **`compare` exits 1 for a requirement that went from inconclusive or not tested to failed.** It was listed as improved.
- **A contract with an expectation of another kind** (`expected_status` in a `cli` or `sqlite` contract), or a `sqlite` contract without any, fails its requirement (exit 1 with `--run-contracts`).

### Fixed
**Export to Intelligence OS** ([codeproof#66](https://github.com/Marioiubas/codeproof/pull/66))
- **A report exported with `export intelos --from` could never pass the Intelligence OS gate.** `detail.binds.files` held the digest of the report's canonical JSON, and Intelligence OS compares the SHA-256 of the file's bytes, so the record was stale as soon as it was made. The export now writes the SHA-256 of the bytes that were read and judged. This was so for every kind of report (`verification`, `model_evaluation`, `agent_contract`). The canonical digest still names a report in `sources`, in a decision and in the transparency log. Export again what was exported with an earlier release.
- **Reports that a saved report or decision was made from are no longer in `binds.files`.** Only their canonical digest is recorded (for the decisions in a remediation report, their own), so the same mix-up made these records stale. A limitation names each. Intelligence OS therefore does not mark a `release_policy` record stale when such a report is edited. `--bind <report>` compares the file with what was judged and binds it; if it holds something else, a pass is exported as `inconclusive`.
- **A decision over reports that judged one file with different contents** is exported as `inconclusive`, and a limitation names the file. The last digest won, which would now have passed for a file that one report never saw.
- **Base policies (`gate --base-policy`) are in `binds.files`.** An edited one did not make the record stale.
- **`--bind` no longer replaces the digest of a file that was judged** with that of what the file holds at the export: the verdict was not about that. Such a record is stale now, as it should be.
- **`eval judge` names its label files in the report,** so that an export can bind them. Their paths were empty.
- **The manifests of `eval dataset --manifest` and `infra manifests --live` are read once.** They were read again for their digest or for the comparison, and could have changed in between.

**Other**
- **A write that reaches a file-size limit** no longer ends CodeProof halfway through a log entry: the entry is taken back and the command exits 2. Interrupts wait for the write. rc.8 was said to do this and did not with the default signal action.
- **On Windows, an output file that another process holds or removes for a moment** (another gate, a virus scanner) made the command fail with "Access is denied". It is tried again for a third of a second.
- **One witness key in two spellings** counted as two witnesses.
- **A linked directory below `.codeproof/aside`** could lead writes out of the checkout.
- **A closed pipe on stdout** ended some commands with a panic. The verdict's exit code stays.
- **Memory without bound** on overloads that call each other, and with very long JavaScript titles.
- **Tags of up to six characters that begin a commit id** were refused as ambiguous. Longer ones still are.
- **The Buildkite hook** took a tag named `origin/x` for the branch.
- **`files`** takes globs with `{…}` and `[…]`, and `.`.

### Known limits
- **Subtests:** a helper that asserts counts under its name, also where the test replaced it by one that does not; a check that *another* test file puts into a shared object through an alias, a global or the tested code is not seen, and the subtest can be refused.
- **Results:** a script or `make` that reports only paths that a package has too leaves both tests inconclusive.
- **A kill or a power cut** during a write to the log can still leave half an entry ([docs/OPERATIONS.md](docs/OPERATIONS.md#a-log-that-is-refused)).
- All others are in [docs/AUDIT_1.0_RC8.md](docs/AUDIT_1.0_RC8.md#known-limitations).

Test suite growth: 731 to 1574 tests (+115.3%) in 91 binaries, almost all of it regression tests for the seven audits and the reviews of their fixes.

## [1.0.0-rc.8] - 2026-12-24

The transparency log under failures. `audit append` and `gate --log` no longer report success for an entry that breaks the log: the four defects that rc.7 listed as known are fixed, each with a regression test. They were found outside the audits, by tests with injected failures ([codeproof#63](https://github.com/Marioiubas/codeproof/pull/63)). rc.7 and rc.8 still need a follow-up audit. The soak and the external review have not started.

### Changed
- **An append or a gate whose clock is behind the log's last entry** waits for a small difference (up to `CODEPROOF_LOG_LOCK_WAIT_SECS`, 30 s, in all) and refuses a larger one (exit 2) before it writes. Before, it exited 0 and left the log invalid.
- **`gate` checks revoked keys and policy-layer serials again when it logs its decision.** When another gate has logged a newer layer meanwhile, the older one is refused (exit 2).
- **`gate --decision-out` is written after the log.** With `--log`, the file is emptied before the decision is logged and removed when that fails, so a decision that could not be logged is not handed out, nor is that of an earlier run in its place. (A gate that fails before it has decided leaves the file as it was, as before.) A file that cannot be written is refused before anything is logged.
- **`gate` refuses a `--decision-out` that is the log or its lock file** (exit 2), by whatever name. The decision replaced it. To find out, the gate makes the directory of `--decision-out`, and for a moment an empty file there, before it decides. Give gates that run at the same time different `--decision-out` files: with one file for two, a gate that fails can remove the file of the other. The log keeps both decisions.
- **`gate` refuses a log that was cut or exchanged while it ran** (exit 2).
- **The operating system holds the log's lock** and releases it when the writer ends, however it ends. `<log>.lock` is still there while a writer works, so older releases on the same log wait for it. The log must be on a file system that supports file locks. A link or a pipe at that path is refused. Writers that reach one log by several names (a link, a hard link, a file mounted on its own into a container on the same host) wait for each other now; for the last two on Linux and macOS only, and not on SMB file systems. Releases up to 1.0.0-rc.7 wait only for those that use the same name. `flock audit.jsonl codeproof …` holds the log against CodeProof itself: use another file.

### Fixed
- **Two writers could take over one dead lock at once** and both write the same entry. Both exited 0.
- **An entry after one without its newline** (its writer had died) was written on the same line, and nobody could read the log then. It starts a line of its own now.
- **An entry that is written in part** (a full disk) is taken back, and the command exits 2. It stayed in the log, and every later command refused it.
- **A lock file that names no writer** (its writer died before it had) no longer stops every writer until somebody removes it.
- **A reader that meets another writer in the middle of a line** waits for the rest instead of refusing the log.
- **`audit append` could log an approval in a newer format,** and no command read the log after that. It is refused.
- **`audit append` whose output cannot be written** (a closed pipe) exited 2 although the record was logged.
- **`gate --log` checked the signature of every decision in the log.** It checks only those that can raise the serial of a layer.
- **An interrupt (Ctrl-C) right after the test command had started,** or while a `command:` signer ran, could end CodeProof and leave that program running.

### Known defects
- **While a release up to 1.0.0-rc.7 writes to the same log,** two writers can still take over one dead lock at once, because the older one does it without the system's lock, and an older one that stalls for five seconds before it names its lock file loses the lock. Update all writers of a log.
- **A writer killed halfway through writing its entry** leaves a log that every command refuses until the incomplete last line is removed by hand: [docs/OPERATIONS.md](docs/OPERATIONS.md#a-log-that-is-refused).
- **An interrupt while a remote job is being submitted** (`--sandbox remote`) can leave the job running on the worker: CodeProof does not know its id yet. Found by reading the code, not reproduced.

Test suite growth: 731 to 1378 tests (+88.5%) in 85 binaries, almost all of it regression tests for the six audits and the reviews of their fixes.

## [1.0.0-rc.7] - 2026-12-24

Sixth audit closure. The follow-up audit of rc.6, over the same four areas and with every finding re-checked by an independent verifier, confirmed 64 findings, 11 of them high. **rc.6 did not meet the first 1.0 criterion.** All 11 are fixed with regression tests; the others are fixed or documented ([docs/AUDIT_1.0_RC6.md](docs/AUDIT_1.0_RC6.md)). Independent reviewers then attacked the fixes in up to five rounds. Each round found new ways to earn a credit that rc.7 had added, so those credits were withdrawn: there, rc.6's answer stands, and some valid tests are refused as before. rc.7 needs an audit of its own. The soak and the external review have not started.

### Changed
These are stricter than rc.6 and can change a verdict:
- **`--diff`, `--affected` and `gate` refuse a base that could mean another commit** (exit 2): a tag named like a branch (`origin/main`), a name that only a look-alike has, and message searches (`:/text`). The message names the refs. Give a full ref or a commit id where names clash. The Buildkite hook asks the server for branches only.
- **A tag above a subtest is about that subtest** (`t.Run`, `t.test`, `subTest`, `dynamicTest`, `s.Run`, table rows): it has to run and to assert something. Before, the whole test counted.
- **A result of another class, suite or build is no result of this test:** an inherited test counts only for the classes that inherit it, Gradle's unnamed `[1] …` cases only for the source set they ran in, and a Go file only when Go builds it.
- **A JavaScript title that code in another file may compute** is inconclusive when the output names no files.
- **A run that only lists, compiles or plans tests is a run without tests**, also when an `npm` script that npm printed says so (`pytest --co`, `jest --listTests`, `go test -c`, `mvn -DskipTests`, …). (Corrected in 1.0.0-rc.9: this entry also claimed configuration files, which rc.7 and rc.8 did not read), and so is a results file in which every test was skipped.
- **A set-up hook that always skips** (`setUp`, `before`, `[SetUp]`, a fixture, testify's `SetupTest`) skips every test it applies to: CP002 on each. Skips that Node's spec reporter, `unittest -v`, Minitest and RSpec print are read.
- **A call is judged by the definition it names,** not by any helper of that name: the innermost scope, the test's class and what it extends, the file, its imports, the package. A test is refused for it only when that definition is certain.
- **More tests that cannot fail are CP003 or CP004:** an `expect` in an RxJS subscriber under Jest with jsdom, chains that only describe, Rust task results that are waited for and dropped, `len(r) > -1`, `suite.Run` of a suite without tests. More tests that never run are CP002: `async def` without a plugin, files that pytest does not look for.
- **A `codeproof:ignore` behind code covers its own line only.** It also silenced the next one, so hidden findings may appear. **Upgrade note:** put the marker on a line of its own above the code. A marker also has to begin its comment, or follow a reason and `-`, `:` or `.`: `// @ts-ignore codeproof:ignore` and `# flaky codeproof:ignore` no longer suppress. `scan` names markers that cover nothing (`idle_suppressions` in JSON).
- **`[protect]` paths protect a file of exactly that name too** (`app/api/[id]/route.ts`), in any letter case and Unicode form. A protected path that matches no file is named in a warning.
- **Traces in which OpenTelemetry dropped attributes or events are inconclusive** for contracts about calls and disclosure. The reason names the limit to raise.
- **`model.latency` and `model.cost` are inconclusive when some items have no figure.** `n` and `missing` are recorded.
- **`remediation` compares the commits the two decisions were made against.** In CI it needs `fetch-depth: 0` when the base has moved, or a gate that runs again with `--diff <original base>`; for a rebased or force-pushed branch whose base also moved it is inconclusive until then. `--proposer-key` takes public keys only: PEM blocks, blank lines and `#` comments.
- **`export intelos` binds the commit that was judged.** With another one checked out, or uncommitted files, the record is inconclusive.
- **`check-decision` refuses evidence that names a key which did not verify.** An open ICMP rule is a violation of its own.
- **The API and MCP refuse unknown fields and arguments,** and the API refuses a changed path that the repository neither has nor had.
- **Settings beside `[workspace]`:** any but `name` and `exclude` is an error.
- **V8 coverage of a file that a loader rewrote without a source map** (jiti) is an error.

### Added
- Decision format 1.2.0: `changed_paths_base`, `changed_paths_head`, `changed_paths_parents`, and for each evidence `key_verified` and `uncommitted`. Older decisions are read as before; an older CodeProof refuses a newer one, by version.
- `--allow-open-icmp` for `infra` checks and `--repo` for `remediation`. `idle_suppressions` in the output of `scan`, `subject` and `other_subjects` in the fleet report.
- Requirement CP-75 and its tests: `tests/v100_rc7_{execution,acceptance,outputs,static,tags}_tests.rs`, with the recorded output of real runners in `tests/data/rc7_outputs`.

### Fixed (follow-up audit)
- **High, execution:** a tag that stands in for the base branch (E1); runs that list tests or find none (E2).
- **High, acceptance:** tool calls that OpenTelemetry dropped (A1).
- **High, outputs:** a pass inherited by another class (O1, for Java new in rc.6); Gradle's unnamed cases (O2); computed titles (O3); Go files that are never built (O4, new in rc.6).
- **High, static:** an emptied helper credited for its namesake (S1); RxJS subscribers under jsdom (S2); a tag on a subtest that did not run (T1); set-up hooks that always skip (T3).
- **Valid work that was refused:** testify suites run under another name and jest-junit suites with a test of one name (both new in rc.6), testify's `AssertExpectations` where the test itself writes `.On(…)`, Spring's `MockRestServiceServer`, JavaScript helpers that throw and are named `assert…`, `expect…`, `equal…` or `same…`, JavaScript page objects outside a test directory, `assert send.called` after a call into the code under test, assertions in a context manager's `__exit__`, the verifiers of Roslyn, RuboCop, testscript, analysistest and others, and Python tests with `@pytest.mark.usefixtures`, which were not seen as tests at all. Those are judged now, so findings on them may appear.
- Requests to `http://allowed\@evil.test/` are out of scope for `allowed`. A link from one workspace member into another is a dependency. Mutation workers that clash over a port are checked again alone. Credentials in test names are redacted everywhere. The middle of an output above 1 MiB is read for whether tests ran.
- **Release builds use a fixed version of Rust** (1.101.0). They took the newest one, so a tag that was pushed after a new version of Rust came out could fail in the lint step. The commits of 0.37.0 to 1.0.0-rc.6 do since 1.101.
- **A results file written right after a full second began** could be refused as older than the run, about once in several hundred runs.
- **Time and memory:** packages with thousands of Java or Kotlin files, Python classes with thousands of bases, and many requirements over many tests on one line no longer take time or memory by the square, or are bounded.

### Known defects
- **The transparency log can be broken by a command that exits 0:** two writers that take over one stale lock at once, a writer that died before its newline, or a clock that was set back. Two gates that run at once can log an older policy layer after a newer one. All four were in rc.6 too and are planned for rc.8. How to notice and repair it: [docs/OPERATIONS.md](docs/OPERATIONS.md#a-log-that-is-refused).
- **A scan without a cache takes longer than in rc.6:** 6 to 39% on the real projects measured, and up to 2.4 times as long on generated files with thousands of nested suites. It still grows in step with the size of those files, and needs about as much memory as before.

Test suite growth: 731 to 1347 tests (+84.3%) in 84 binaries, almost all of it regression tests for the six audits and the reviews of their fixes.

## [1.0.0-rc.6] - 2026-12-23

Fifth audit closure. The follow-up audit of rc.5, over the same four areas and with every finding re-checked by an independent verifier, confirmed 66 findings, 17 of them high. **rc.5 did not meet the first 1.0 criterion.** All 17 are fixed with regression tests; the others are fixed or documented ([docs/AUDIT_1.0_RC5.md](docs/AUDIT_1.0_RC5.md)). Before release, six reviewers attacked the fixes and confirmed 69 more defects, 13 of them high; all are fixed, but nobody has reviewed those corrections. rc.6 needs an audit of its own. The soak and the external review have not started.

**A correction.** The notes on rc.5 said "a test counts only by a result of its own". That was not so: in several common cases rc.5 counted the passes of a name against the tests that have it, and credited one that never ran. If you rely on rc.5 for tests that share a name, use rc.6.

### Changed
These are stricter than rc.5 and can change a verdict:
- **A result counts for the test that it names, never by counting.** When several tests have one name and the output does not say which of them ran, none is credited, even if there are as many passes as tests: one can have run twice. **Upgrade note:** TAP does not name files, so two node test files with the same titles are inconclusive now; so are Jest reports with titles alone. Name the file in the results (JUnit XML with `file` or `classname`), or give the tests different names.
- **A test whose subtests were all skipped is not credited**, unless it asserts something itself.
- **A result of a class that no file declares** (`com.acme.StoreTest`, made by a generator or a plugin) is no longer credited to a class of that simple name.
- **A run in which no test ran is inconclusive** for every common runner, when the runner says so: before, only for Cargo, Go and pytest. All tests skipped counts as none.
- **`verify --affected`: a changed file that no member owns reaches every member**, also one elsewhere in the repository, except documentation. Before, the workspace passed with nothing run.
- **Rules beside `[workspace]` are an error:** `test_command`, `[thresholds]`, `[[requirements]]` and others in the root file applied to nothing. Move them into the members.
- **V8 coverage of a file that a loader rewrote** (tsx, `--experimental-transform-types`) is mapped back through its source map. Without a usable map it is an error. Lines that were wrongly executed before are missed now.
- **Brokered mode skips HTTP and SQLite contracts**, as isolated mode does. They ran on the host, past the broker.
- **The API refuses unknown parameters** of `scan`, `verify` and `evidence`.
- **CI templates:** with several merge bases, the Buildkite plugin and the Action compare with the base itself.
- **A `@req` tag belongs to the test that its comment touches.** A blank line or commented-out code between them ends it, in every language, as it did in Python. **Upgrade note:** a tag that stands apart from its test binds to nothing now; `scan` and `verify` name each such tag.
- **A test helper is judged by the assertions that can be reached in it**, not by its name: `assertPaid()` with its check commented out asserts nothing.
- **Assertions whose failure nobody sees earn nothing:** a supertest request that is not awaited, callbacks of `Mono`, `CompletableFuture` and Rx streams that nobody waits for, Rust join handles whose result is dropped. JUnit and pytest methods that their runner does not collect are reported as skipped (CP002).
- **Trust files that a change touches are read from the base** (`--approver-key`, `--evidence-key`, `--keyring`, `--revoked`, `--log-checkpoint`, …). One that the change adds, or reaches through a link that it moves, is an error, and a `--log` must still begin with what it held at the base. Their content is compared with the base, whatever git says has changed. Keep them outside the repository.
- **Strict gates refuse a report made with uncommitted changes** to tracked or source files, unless it is about the very tree that is judged, and leave configuration evidence without a commit unresolved: `infra manifests`, `import opa` and `import kyverno` take `--commit`.
- **Traces:** a tool call or arguments that cannot be read make the contracts they affect inconclusive. A Terraform rule whose access, direction or source is known only after apply is judged at its worst. An OPA list of what is right (`allow`, `compliant_*`) is inconclusive, also when it is empty.

### Added
- `scan --diff HEAD` works before the first commit: everything is new.
- Requirement CP-74 and its tests: `tests/v100_rc6_{execution,acceptance,outputs,static,static1,tags}_tests.rs`, with the recorded output of real runners in `tests/data/rc6_outputs`.
- `--commit` for `infra manifests`, `import opa` and `import kyverno`. `unbound_tags` in the output of `scan`. `manifest.uncommitted` in verification reports (schema 0.8.3) and `scanned` in acceptance reports (schema 1.1.0). `doctor` names requirement ids that no tag can hold.

### Fixed (follow-up audit)
- **High, execution:** V8 coverage under tsx (E1); runs without tests (E2); `--affected` and shared files (E3).
- **High, outputs:** passes counted against namesakes (O1), also across two reports (O4, new in rc.5); subtests all skipped (O2); a class of the same name in another package (O3); a test CodeProof does not know (O5).
- **High, acceptance:** tool calls and arguments lost from traces (A1); TLC violations behind a prefix or colour (A2); firewall rules known only after apply (A3); short questions not compared for contamination (A4, new in rc.5); keys and logs in the repository that the change itself replaces (A5).
- **High, static:** supertest requests never sent (S1); JVM callbacks nobody waits for (S2); a requirement taken over by the next test (T1); helpers without a reachable assertion (T3).
- Medium and low: assertion APIs of chai, Testing Library, Cypress, Selenide, Kluent, testify's function types, wiremock, mockito, goldie and others are known, and Python names are resolved by import; valid tests with a `thrown` flag, named Go subtests and tables filled in another file are no longer refused; Dafny's JSON diagnostics, `--max-age-days`, `--slice-by`, large numbers, repeated trials and `monitor` with repeated ids are read correctly.
- Two coverage runs in one directory no longer mix, and a killed one loses no report. HTTP contracts end with the answer, not with the time limit. Credentials in test names are redacted.

- **Small files that took minutes or gigabytes.** Every test lists what is around it, so 12,000 Rust modules inside one another (900 KB) took 8.5 GB, and thousands of `@req` tags above one class or suite took a minute and 1 GB (both new in rc.5). Ruby examples at every level of a deep `describe` were slow before that, a documented limit. A test now lists at most the 100 innermost suites around it, below a `…`, takes over at most 200 requirements from them (`scan` names the others as tags without a test), and a Ruby example in more than 200 groups is not judged by data flow.

Test suite growth: 731 to 1143 tests (+56.4%) in 79 binaries, almost all of it regression tests for the five audits and the reviews of their fixes.

## [1.0.0-rc.5] - 2026-12-22

Fourth audit closure. The follow-up audit of rc.4, over the same four areas and with every finding re-checked by an independent verifier, confirmed 63 findings, 17 of them high. **rc.4 did not meet the first 1.0 criterion.** All 17 are fixed with regression tests, as are 43 of the 46 others; the last three are documented limitations ([docs/AUDIT_1.0_RC4.md](docs/AUDIT_1.0_RC4.md)). Four reviewers then attacked the fixes and found some 50 more defects, about a third of them only on the release branch; those are closed or documented too. rc.5 needs an audit of its own. The soak and the external review have not started.

### Changed
These are stricter than rc.4 and can change a verdict:
- **A test counts only by a result of its own.** Results are matched by file, package, module, class and suite, not by the name alone. A test that did not run is "not observed" even when one of the same name passed elsewhere, and a result that could belong to several tests is inconclusive.
- **A results file that the run did not write is refused**, however recent it is. An unknown JUnit `status` is not a pass.
- **Coverage: only what the run wrote, for files in the project.** Reports that were there before `coverage_command` are set aside while it runs, and put back if it writes none. **Upgrade note:** a command that only converts the report of the test run must now write its own. Lines past the end of a file that a report calls executed count for nothing.
- **Mutation: a mutant that does not compile is no kill**, also for Go (`go vet` and `go build` included), Gradle, Kotlin and .NET. Scores that counted those will drop. Each mutant starts from the same tree.
- **More tests that cannot fail are CP003:** an `async` test in a plain `unittest.TestCase`; async assertions without `await`; goroutines and threads nobody waits for; `StepVerifier` without `verify` and soft assertions never collected; a loop over a table that is empty in the source; a failure the test raises and catches itself; a testify suite that is built and not run; a `TestMain` that ends with `os.Exit(0)` whatever the tests did.
- **More stubs are CP001**, among them C# properties and Go functions that only return a "not implemented" error.
- **`scan --diff` also shows findings that the change causes in other files**, such as the tests a changed helper no longer checks anything for, and says how many older ones it leaves out. This is what the GitHub Action, the GitLab job and the Buildkite plugin run on a pull request.
- **A `codeproof:ignore` marker that names a rule in another form** (`codeproof:ignore(rule)`) covers that rule only. It used to silence every rule.
- **Formal logs:** a TLC warning not known to be harmless, or a run with nothing to check, any Dafny count besides "verified", and an SMT answer without a query in the script make the import inconclusive.
- **Terraform:** a change to an AWS prefix list is judged with the unchanged rules that use it, as `terraform.ingress.<list>`. A plan that failed or defers changes makes `terraform.changes` inconclusive and adds two inconclusive checks, `terraform.plan` and `terraform.ingress.unplanned`. Sources of a Google firewall policy rule that are not understood are inconclusive.
- **OPA:** `deny: true` fails. A boolean counts by the name of its rule; when the name says neither, or more than that (`block_public_access`), it is inconclusive. `count(data.main.deny) == 0` is still read.
- **Agents:** tool calls and text inside messages count, from spans too. A canary in what the agent said or passed to a tool fails, also inside a message; one in a field CodeProof does not read makes the run inconclusive.
- **`eval dataset`** compares every text field of an item, and refuses a corpus that is not UTF-8. Embedding vectors without a direction are inconclusive.
- **Policies:** `min_n`, `min_confidence`, `min_trials` and `min_agreement` hold without a `metric` too. One report given twice, also as a copy, counts once.
- **`gate --changed-files` refuses a line that is no path** the repository has or had, and paths with `..`. In a shallow clone, fetch the history first.
- **`gate --strict` leaves a report about software without a commit unresolved**, whatever made it.
- **AegisQ findings with an unknown status or priority** make the inventory partial.
- **A signed file must use the current names of the format**: `confirmed`, the old name of an evidence level, no longer verifies there. Structs written as lists and repeated fields are refused.
- **Brokered runs** read the coverage report and results files that were written in the copy they ran on, not ones that were in the repository before. A broker's answer that contradicts itself is refused.
- **The GitHub Action** stops on an unknown `fail-on`. It now works on macOS runners when there is no base commit, and in `verify` mode without `mutate`; before, macOS's bash 3.2 stopped the step with an error. **The Buildkite plugin** compares with the merge base and stops when there is none.
- **Verification report format 0.8.2:** a recorded test result may say its package, suites, line and count. Older reports are read as before; an older CodeProof refuses a newer report, by version.

### Added
- `import formal --commit <id>` states which commit a log is about.
- `import otel` reads the message layouts of OpenAI, Anthropic, Gemini and Bedrock.
- Assertions recognised: Gomega, GoConvey, Angular's `fakeAsync`, `waitForAsync` and `inject`, Playwright, `torch.testing`, fast-check, sinon, ArchUnit, jqwik, bUnit, `anyhow::ensure!`, `block_on`, `pytest.deprecated_call`, JUnit 4 `expected`.
- `@req` is read above a class, a `describe` and the first method of a class.
- `compare` follows a finding that moved, and notes a rise in suppressed findings.
- Requirement CP-73 and its tests: `tests/v100_rc5_{execution,acceptance,outputs,static}_tests.rs`.

### Fixed (follow-up audit)
- **High, execution:** a committed coverage report was used for the run (F1); text outside ASCII moved V8 coverage (F3); coverage of a neighbouring package counted (F4); mutants that do not compile were kills (F5).
- **High, acceptance:** TLC warnings (A1); opened prefix lists (A2); Google firewall sources (A3, new in rc.4); canaries outside the final output (A4); contamination outside the main field (A6); tool calls inside messages (A9); Dafny solver exceptions (A10).
- **High, outputs and static analysis:** results credited to a namesake (O1), also `charge (sandbox)` to `charge` (O12); `async` tests in a plain `TestCase` (S2); damage in files a change does not touch (S3); self-caught failures (S6); empty tables (S7).
- **Medium and low:** the record lists all 46. Among them: a Kotlin file on which the scan never ended (S4); a testify suite declared with `var` reported as never run (S5, new in rc.4); an old `remote` report accepted for a new commit (F10); HTTP contracts that never ended (F12); credentials in more header forms are redacted (O9).
- Interrupted brokered and remote runs remove their copies, also on SIGHUP and SIGQUIT, and `remote` cancels its job.
- The GitLab template works in images without bash.

Test suite growth: 731 to 1017 tests (+39.1%) in 73 binaries, almost all of it regression tests for the four audits and the reviews of their fixes.

## [1.0.0-rc.4] - 2026-12-22

Third audit closure. The follow-up audit of rc.3, over the same four areas and with every finding re-checked by an independent verifier, confirmed 52 findings, 19 of them high. **rc.3 did not meet the first 1.0 criterion.** All 19 are fixed with regression tests, as are 32 of the 33 others; the last is a documented limitation ([docs/AUDIT_1.0_RC3.md](docs/AUDIT_1.0_RC3.md)). Three reviewers then attacked the fixes and found 35 more defects, 10 of them high, about half of them only on the release branch; those are closed or documented too. rc.4 needs an audit of its own. The soak and the external review have not started.

### Changed
These are stricter than rc.3 and can change a verdict:
- **Files git tracks are scanned wherever they are**, also in `build/`, `dist/`, `target/` and `node_modules/`. The built-in excludes now apply only to untracked files. **Upgrade note:** if you commit generated or third-party code, list it in `[project].exclude`; the scan then says how many files that leaves out. `init` no longer writes an `exclude` list, and one it wrote before (`target/**`, `node_modules/**`, …) hides tracked files as it says.
- **A scan is inconclusive (exit 3) when git refuses the repository** and an ignore rule left source files out. In a container that does not own the checkout, set `safe.directory`.
- **Tests that check nothing in more ways are reported.** An assertion that runs only after something was thrown (in a `catch`, `except`, `rescue` or `.catch()`) earns no credit, so a test with no other is CP003, unless it also fails when nothing is thrown. An assertion in a helper function counts only where that function is really called, not wherever a method has its name.
- **Tests that never run are CP002**: a Python or Ruby test that a later one of the same name replaces, a testify suite nobody runs, Kotest `enabled = false` and `@Ignored`, a skipped only data row, `test.fixme()` in a body, and Kotlin's `@Disabled("…")` however the class is laid out. An `Assert.ThrowsAsync` that is not awaited earns no credit.
- **`codeproof:ignore` counts only in a comment**, not in a string.
- **Results files must be whole and agree with themselves.** From a JUnit, TRX, CTRF or RSpec file that is cut short, or that counts failures it does not list, only failures are read.
- **`compare` reports weaker evidence**: a requirement's evidence level dropped or it lost tests and assertions, mutation testing gives no score, tests are no longer found. A narrower scope (`--diff` against a full report) is a note, in a new `notes` field that is left out when empty. Findings outside a `--diff` report's scope are no longer called resolved.
- **A field the format does not define is refused** in sealed and signed reports, decisions and approvals: no digest covers it.
- **Formal logs**: any Dafny warning not known to be harmless, and any run that did not finish, makes the import inconclusive.
- **`eval model`** refuses a dataset whose expected value cannot be compared (`json` with text that is not JSON, an empty `contains`), and with `--endpoint` is inconclusive when another model, or an unnamed one, answered.
- **`eval agent`**: a trace that does not record `tool_calls` (an empty list will do) leaves contracts about calls inconclusive. **`eval trials`** refuses the same file twice. **`eval dataset`** is inconclusive about a corpus it could not read. **`monitor`** fails a check that passed and now fails, whatever the margin.
- **Terraform**: a port open to the internet in several pieces fails. Azure network security groups, Google firewall policies, the AWS default security group and DigitalOcean firewalls are judged too. Rules that name AWS prefix lists are judged by the list, or inconclusive when the plan does not hold it.
- **`gate --strict` blocks on an empty `--changed-files` list.** A base policy layer kept in the repository is a protected path.
- **The API** takes `params` only as an object, refuses a `policy_repo_path` that contradicts where the policy lies, and a `repo_root` that is not the top of the repository.
- **An output path that leads through a linked directory in the repository is refused** (exit 2). `--otel-file` and `audit append` refuse a linked file there.
- **`gate --changed-files` refuses a list that is not one path per line**, such as `git diff --name-status`.
- **The Buildkite plugin stops on a setting it does not know.**

### Added
- `gate --changed-files` reads NUL-separated lists (`git diff --name-only -z`) and UTF-16, as Windows PowerShell writes it.
- `import otel` reads tool calls from OpenLLMetry, Vercel AI SDK and MCP spans.
- A scan that finds something in committed build output says how to leave it out.
- `changed_submodules` in the API's `gate` params.
- Assertions recognised: node:test `t.assert` with a plan, NUnit `ExpectedResult`, JUnit 4 `ExpectedException`, Mockito `InOrder.verify`, BDDMockito `then`, Vitest type tests, pytest `RaisesGroup`, googletest `expect_that!`; Rust `#[gtest]`.
- Kotlin `when` guards and `context(…)` clauses are parsed.
- Results of testify suite methods are matched to their requirements.
- Requirement CP-72 and its tests: `tests/v100_rc4_{execution,acceptance,outputs,static}_tests.rs`.

### Fixed (follow-up audit)
- **High, execution:** tracked files hidden by ignore patterns git reads differently (E1), by git's refusal (E2) or by their directory's name (E6); the HTTP API read and ran outside `--root` when `params` was a list (E3); the GitLab and Buildkite integrations ran a `git` the repository had committed (E4); `remote` left out files marked `export-ignore` (E5); `--output` wrote through committed links (E7); brokered runs left out directories named `target` (E8); the API's gate did not protect the policy (E9); the Buildkite plugin ignored its settings (E10), and stopped with an error under macOS's bash when there was no base branch.
- **High, acceptance:** protected names outside ASCII in `--changed-files` (A1); the JSON scorer (A2); Dafny warnings read as proofs (A3); contamination through JSON escapes (A4); the internet in pieces (A5); answers of another model (A7).
- **High, outputs and static analysis:** changed files with names that are not UTF-8 (O1); Kotlin classes that are disabled (S1); assertions only in a handler (S2).
- **Medium and low:** the record lists all 33. Among them: file names that forged output lines (O4), invalid JSON on standard output (O5), tokens not redacted (O6), `pack install` through links (A11), a crash in `render` (O9).

### Fixed (review of the fixes)
- **High:** `remote` wrote through a committed link on the local machine; the API's gate over HTTP followed a linked policy, and missed it when `repo_root` was below the top; `--otel-file` and `audit append` wrote through links; UTF-16 lists of changed files hid protected changes; AWS prefix lists open to the internet passed; corpora not in UTF-8 counted as clean; a skipped Go test showed as verified through another test's subtest; rejection tests that do fail were CP003; and any call named `fail…` credited a test that asserts only in its handler.
- **Medium and low:** listed in [the record](docs/AUDIT_1.0_RC3.md#review-of-the-fixes), with the limits that remain.

## [1.0.0-rc.3] - 2026-12-22

Strict acceptance (#46). By default `gate` only warns when nobody pinned the policy, supplied the changed paths or signed the evidence. A pipeline or a policy can now make those mandatory. This changes two frozen formats, so it comes before the soak.

### Added
- **`gate --strict`**, `strict = true` in `[policy]`, and `strict` in the API's `gate` params. Each blocks without a pinned policy digest, the changed paths, and evidence signed by the evidence key, and refuses version 1 approvals. Any of them switches it on; none, and no policy layer, can switch another off. Use the flag in the pipeline: a policy that is not pinned can be edited by the change it judges.
- **`import aegisq --commit <id>`** records which commit was scanned, which AegisQ does not. The gate then treats a report for another commit as stale, and a strict gate accepts a scan, policy check or diff only for the gated commit.
- Requirement CP-71 and its tests: `tests/v100_rc3_strict_tests.rs`.

### Changed
- **Policy format 2** adds `strict`. A policy that sets it must state `schema_version = "2"`, so an older CodeProof refuses the file. A policy without it needs no change.
- **Decision format 1.1.0** adds `protection.strict`. Decisions written before are read and verified as before; **an older CodeProof refuses decisions written by this release**, by version. Upgrade whatever runs `check-decision`, `remediation` or `audit` together with the gate.
- **`remediation`** fails a fix that was gated less strictly than the original.

- **The gate says why on the terminal** for every reason it records. Unsigned evidence was named only in the decision file.
- **The API refuses a misspelt `gate` parameter** instead of ignoring it.
- A policy's `schema_version` must be a number (`2`, `2.1`), as the published schema says; `2.x` was read as 2.

### Fixed (review of this release)
An independent reviewer attacked the change before release. It found no way past the pinned policy, the changed paths or the signature. It did find one way, older than this release, for a strict gate to accept the wrong evidence:
- **A signed report for an earlier commit was accepted** where the clone did not contain that commit (a shallow clone), or where there was no repository to compare with. A strict gate now leaves such a report unresolved. **Without `--strict` the first case still passes**, because the commit may belong to another repository; fetch full history, or use `--strict`.
- The other findings were messages, help text and missing tests.

Test suite growth: 731 to 868 tests (+18.7%) in 65 binaries.

### Not included
- Verifying AegisQ's own report signatures (`aegisq attest`), which are still under review. #46 stays open for it.

## [1.0.0-rc.2] - 2026-12-22

Follow-up audit closure. The 1.0 criteria ask for a second audit that finds no high-severity issue. The second audit, of rc.1, found 11, so **rc.1 did not meet the criterion**. All 11 are fixed with regression tests, as are 23 of the 24 medium and low findings; the last is a documented limitation ([docs/AUDIT_1.0_RC2.md](docs/AUDIT_1.0_RC2.md)). rc.2 needs a follow-up audit of its own. The soak and the external review have not started.

### Changed
These are stricter than rc.1 and can change a verdict:
- **`gate` refuses its own signing key as an approver's key** (exit 2). `approve` always said they must differ; now the gate checks. **Upgrade note:** give the gate a key of its own.
- **An assertion that cannot fail its test earns no credit**, in every language: one whose failure is caught and dropped (`try`/`catch`, `contextlib.suppress`, a dropped `catch_unwind`, `.catch(() => {})`), though not one whose handler stores the error, passes it on or returns a result; one after an unconditional `return` or skip; one under `if false`; one in a function never called. A test with no other assertion is CP003. A constant is no condition either: `skipif(True)`, `it.skipIf(true)`, `{ skip: true }` and `if true { t.Skip() }` are CP002.
- **`scan` reads every file git tracks**, whatever `.ignore` or `.gitignore` say, and decodes UTF-16. Only `[project].exclude` hides a tracked file. A source file with NUL characters, a link with a source file's name that leads outside the tree, and (Java, Kotlin, C#) a file in which a syntax error swallowed a test are reported as not analysed.
- **`--diff` covers changes git would not print**: files marked `-diff` or binary, which count as changed in full, files not yet added to git, and submodules. A change of file mode alone is not a changed line.
- **`remediation` needs a new report**, and the fresh decision may not leave out one the original judged. The same report given twice counts once.
- **A submodule with uncommitted edits cannot be approved**, nor gated under an approval (exit 2): no commit describes it.
- **Multiplicity:** where a base layer asks for both a correction and `require_all_checks_pass`, the rule with the `metric` and bound must be in that layer.
- **A policy reached through a symbolic link is refused.** A protected file whose name is not valid UTF-8 cannot be approved.
- **`compare` reports lost evidence** as a regression: a test suite that now fails or no longer runs, a gate that now fails or is undecided, missing mutation or coverage evidence.
- **`render` refuses a verification report that does not match its own digest** (exit 2). It also renders workspace reports.
- **`fleet report` counts a repository as inconclusive** when a PASS sits beside a report that could not be read, and names the file.
- **An AegisQ run with incomplete coverage is inconclusive** (#48): when its `coverage` record says anything but complete, or lists coverage failures. Paths excluded on purpose are listed as not analysed. A document without the record passes as before, with a limitation saying so.
- **`eval dataset`:** items too short for the overlap check make contamination inconclusive when they could carry the share above `--max-overlap`.
- **CP009 no longer reports a line that must not be reached** (`assert(false)`, `assert False`, `expect(true).toBe(false)`), nor an import after one of its properties was set. Both were false positives in rc.1 too; analysing `test/` directories showed them on express.
- **JavaScript and TypeScript files in a `test/` directory** are test code, except below `src`, `app`, `pages`, `lib`, `components`, `routes` or `views`.

### Added
- `codeproof approve --base-policy`, `--layer-key` and `--layer-key-for`, as `gate` has them, so that a path only the organisation protects can be approved.
- **More assertion libraries recognised:** `pytest.warns`, `pytest.deprecated_call`, `numpy.testing`, pandas, polars, xarray and torch testing helpers; MockMvc, REST Assured and Awaitility; Vitest `expect.soft` and `expect.poll`, Cypress `.should`; `is`, quicktest and gomock (Go); `assert_cmd`, mockall `times` and trybuild (Rust).
- Test functions that are imported, renamed or extended (`import { test } from "./fixtures"`) declare tests.
- CP004 for a length compared with zero in a way that always holds.
- Workspace reports count the files of each member that were not analysed (`unanalysed`), and the GitHub Action fails on them.
- Requirement CP-70 and its tests: `tests/v100_rc2_{audit,accept,static,review}_tests.rs`.

### Fixed (follow-up audit)
- **E1 (high):** a git filter driver with a name that is not valid UTF-8, or one configured inside a submodule, ran during `verify` and `scan --diff`.
- **O1/S2 (high):** a pull request could hide its findings from `scan --diff` and the default Action.
- **A1–A4 (high):** an approval did not cover the content of a file whose name is not valid UTF-8; the policy could be replaced by a link to a laxer one; a repository layer could weaken a judge rule by adding a setting; a pack deleted from the lock escaped `pack verify`.
- **S1, S3–S5 (high):** ignore files hid tracked sources; UTF-16 files were read as empty; Playwright-style extended `test` functions hid whole files; assertions that cannot fail were credited.
- **Medium:** a repository's `rust-toolchain.toml` could choose the `rustc` that ran (E2); moved submodules under protected paths (A5); remediation by leaving a report out (A6); Kani `should_panic` and multi-run Dafny logs read as proven (A7, A8); tool calls dropped from OpenTelemetry traces (A9); multiplicity skipped under `require_all_checks_pass` (A10); unanalysed files in workspaces (O2); `fleet` (O3); raw names in `compare`, `mutate` and workspace output (O4); `compare` (O5); constant skips (S6); tests lost to syntax errors (S7); linked tests (S8); unrecognised assertion libraries (S9); `test/` helpers (S10); always-true comparisons (S11).
- **Low:** key ids depended on the PEM file's line endings, so a copy escaped revocation (A12); an added source line that looks like a diff header (S12); edited reports in `render`, and a sticky comment that anyone could have written (O6); documentation (O7).

Accuracy suite: TP 689 → 690, FN 358 → 357, FP 154 → 142, TN 869 → 873. CP009 false positives fell from 28 to 16. Two always-skipped tests that rc.1 missed are now reported, as CP003 rather than the expected CP002, so they count as wrong-rule detections. The regression and dev suites are unchanged.

### Fixed (review of this release)
Two independent reviewers attacked the fixes above before release and found 24 more defects, six of them high. Some were the audited defect in another form, others were valid work that a fix now refused. None of these fixes had been released. All 24 are corrected; [docs/AUDIT_1.0_RC2.md](docs/AUDIT_1.0_RC2.md#review-of-the-fixes) lists them.
- **High:** an approval covered a submodule with uncommitted edits; a failing report could still be left out of a remediation by giving a passing one twice; assertions whose failure is stored or handed to a callback, Playwright `setup` projects, and Rust tests with `#[cfg(..)] return;` were reported as CP003.
- **Medium and low:** other spellings of a PEM key; submodules of another owner, with build output, removed, replaced or not checked out; honest remediations; a layer standing in for its base's correction; noise in `compare`, `fleet report`, `doctor` and `--diff`; `t.skip()` under node:test, tape, tap and AVA; `@Test` in comments; routes named `test`; mock expectations that allow no call.
- **Our own CI accepted a Windows self-verification that timed out.** The job took every INCONCLUSIVE verdict on Windows for the expected one (Unix-only tests are not compiled there). It is now accepted only when the suite passed and that is the only gap (`scripts/windows-inconclusive.sh`), and the time limit is 1,800 s. One of the two Windows runs of 0.39.0 and of 1.0.0-rc.1 had timed out unnoticed; the other passed.

Test suite growth: 731 to 855 tests (+17.0%) in 64 binaries, almost all of it regression tests for the two audits and their reviews.

### Known limitations (documented, not fixed)
- An approval does not cover a protected file's executable bit (A14). A decision does not record which run a report describes, so `remediation` cannot tell a passing report of another run from a repeated one. The limits of the static checks are listed in [docs/AUDIT_1.0_RC2.md](docs/AUDIT_1.0_RC2.md#known-limitations).

## [1.0.0-rc.1] - 2026-12-21

Audit closure and freeze. A four-area adversarial audit of 0.39.0, each finding re-verified independently, is closed: every confirmed high and every confirmed medium is fixed with a regression test, or listed as a documented limitation ([docs/AUDIT_1.0_RC1.md](docs/AUDIT_1.0_RC1.md)). The deprecated envelope details are removed, and the command line, schemas and exit codes are frozen by snapshot tests. The soak and the external review have not started.

### Removed
- `codeproof export intelos --detail v1beta1` and `--detail v1alpha1`, deprecated since 0.35 (removable from 0.37). `--detail` takes only `v1`, the default; the removed values exit 2 with a message naming the release that removed them. Envelopes already written with v1beta1 or v1alpha1 are still read and validated. See [DEPRECATION.md](DEPRECATION.md).

### Added
- **Frozen contracts** (`tests/v100_freeze_tests.rs`, requirement CP-68): snapshots under `fixtures/contracts/` of every command, argument and flag (`cli-surface.txt`), of every published schema's file, version and digest (`schemas.txt`), and of the exit-code table (`exit-codes.txt`). A removal fails with "deprecate it first"; an addition fails until it is recorded; a schema whose content changes under the same version fails.
- **Compatibility fixture for 0.39.0** (`fixtures/compat/0.39.0/`), written by the 0.39.0 release binary with only the public keys kept. DEPRECATION.md and the README now name the releases with fixtures (0.23, 0.27, 0.31–0.35, 0.39) instead of claiming every release since 0.23.
- [docs/AUDIT_1.0_RC1.md](docs/AUDIT_1.0_RC1.md): method, every finding with its verified severity, and how each was closed. Requirement CP-69 and its tests: `tests/v100_audit_tests.rs`, `tests/v100_audit_accept_tests.rs`, `tests/v100_audit_static_tests.rs`.

### Changed
- **`gate` binds evidence to the change it judges.** A report about the gated repository (its root inside the work tree, or its commit known there) must be about `HEAD`: a verification report's `git_commit`, or an acceptance report's subject version when it is a full commit id, must be `HEAD`, and a verification report rooted in the work tree must still match its source tree and have no uncommitted edits to tracked files; a verification report naming a commit the repository lacks (a shallow clone) is stale too. Stale evidence is graded `broken` with a note starting `stale:`, and its passing checks become INCONCLUSIVE, so the policy's `on_inconclusive` decides. **Upgrade note:** gate evidence in CI with enough history to contain the commit the report names (`fetch-depth` covering it), and commit or discard tracked edits made after `verify`; untracked files such as a report or policy written into the tree do not count.
- **The GitHub Action fails a verify run that could not analyse a file** under the default `fail-on: fail`, as scan mode already did.
- **`compare` refuses a report whose `proof_hash` does not match its content** (exit 2), as `check-proof` does.
- **Verify reports say why.** Markdown and HTML reports have "Gate Failures" and "Inconclusive / Missing Evidence" sections; verify SARIF has a `CP100` result per unanalysed file and run notifications for every gate failure (error) and inconclusive gate (warning).
- **Thresholds:** CP016 (focused test) counts against `max_skipped_tests`, and CP017 (unawaited assertion) against `max_weak_tests`.
- **Rule coverage:** CP002 reports skips on a class or module (pytest and unittest class marks, `pytestmark`, module-level `pytest.skip(allow_module_level=True)`, JUnit `@Disabled`/`@Ignore`, Kotlin, NUnit/MSTest `[Ignore]`/`[Explicit]`) and an unconditional `pytest.skip()`, `self.skipTest()` or `raise SkipTest` in a test body; unittest `testFoo`, pytest `test*` functions in test files and JUnit 3 `TestCase` methods are tests; a helper whose only assertions are tautological earns no credit; a guarded `panic!`/`throw`, `raise AssertionError`, Kotlin `throw AssertionError` and JUnit 4 `@Test(expected = …)` count as oracles; a Rust module declared `#[cfg(test)] mod x;` is test code; Go `testdata/` is not analysed. Accuracy suite: TP 682 → 689, FP 159 → 154, FN 365 → 358 (CP002 recall 83.3% → 91.1%); regression and dev are unchanged.

### Fixed (rc.1 audit)
- **E1 (high):** a git filter driver whose name contains `=` escaped the override that disables drivers, and ran during `verify`. Overrides now go through `GIT_CONFIG_COUNT`, which takes names verbatim.
- **A1 (high):** `gate` accepted signed evidence about another commit (see Changed).
- **A2 (high):** `remediation` passed after a policy layer was dropped; every layer is now compared.
- **A3 (high):** `pack verify` reported integrity PASS when the lock file was edited to match a changed install; installed files are now held to the signed bundle.
- **S1–S3 (high):** a non-UTF-8 source file was dropped silently (it is now analysed, and an unreadable file is CP100); class- and module-level skips and in-body skips were not CP002.
- **Medium:** coverage naming a file outside the project was read (E2); `[protect]` paths spelt `golden`, `golden/`, `./golden/**` or `/golden/**` protected nothing (A4); a Kani summary with unreachable properties read as proven (A6); the envelope's `model_evaluation` status ignored the report verdict (A7); contract output, mutant file names and scan messages reached the terminal and Markdown unescaped (O2–O4); report formats omitted gate reasons (O5); a tautological helper earned credit (S4); focused and unawaited findings were outside the thresholds (S5); several test spellings were not recognised (S6); explicit failures were not oracles (S9); out-of-line Rust test modules and Go testdata were analysed as production code (S10).
- **Low:** the HTTP API named its root in successful replies (E3); look-alike proof claims (A5); OPA `{}` passed (A8); `gate --evidence-key` help (A9); AegisQ `--max-age-days` with no date passed (A10); `audit verify-log --revoked` ignored record keys (A11); `compare` (O6); a wrong flag in OPERATIONS.md (O7); compat claims (O8); stale bench counts in the README and BENCHMARK_METHODOLOGY (O9); `codeproof accept seal` in two doc comments and the acceptance-report schema description (O10); the GitLab `check_name` for an unanalysed file is now `CP100` (O11).

- `interrupting_a_local_run_kills_the_test_command` failed when the suite was started in the background of a non-interactive shell. That shell starts its children with SIGINT ignored, and CodeProof deliberately keeps an ignored SIGINT ignored. The test now starts CodeProof with SIGINT at its default action.

### Fixed (review of this release)
An adversarial review of the rc.1 changes found nine more defects in the fixes themselves; all are fixed with tests in `tests/v100_audit_{accept,static}_tests.rs` (`review_*` and the closure, thread, callback and `testify` tests).
- **F1 (high):** a verification report or policy kept inside the work tree made the gate call the evidence stale, because the input digest changed. The input digest now counts only when tracked files have uncommitted edits, and the stale reason lists them.
- **F2:** `verify --config` with a configuration outside the tree was called stale. The source-tree comparison now runs only when the configuration matches.
- **F3:** in a shallow clone, a report naming a commit the clone does not have was accepted. A verification report whose commit cannot be resolved is now stale ("cannot be confirmed as this change").
- **F4:** `panic!` inside a closure (`catch_unwind`, `thread::spawn`) and a JS `throw` inside a callback (`jest.fn`) counted as oracles. Only a failure on the test's own path counts.
- **F5:** any attribute key with a character outside ASCII, and any claim value with one, was removed as a forged proof claim (`région = "Île-de-France"`, `claim = "measured – 95% CI"`). Invisible characters and marks are now removed first, and only a key or word that could spell `claim` or a proof word counts.
- **F6:** a production Python class named `Test…` made its `test…` methods tests (`TestReport.testify`), hiding their findings. Outside a test file, a bare `test` prefix counts only in a `TestCase` subclass.
- **F7:** a report for a submodule was checked against the superproject's HEAD. The repository that contains the report's root is used.
- **G1:** `pack verify` did not hold the lock's name, version and licence to the signed bundle. They must match, and the licence check judges the signed licence.
- **G2:** `[protect]` paths spelt `golden\data` or `golden/./data` matched nothing. Backslashes are separators, `.` segments are dropped, and `..` is refused.

Test suite growth: 731 to 790 tests (+8.1%) in 60 binaries; the baseline moves to 0.39.0.

### Known limitations (documented, not fixed)
- Ginkgo is not modelled (S7); bare JVM/.NET assertion forms are credited (S8); JS namespace helpers can borrow credit (S11); an `expect` in an unreturned callback counts (S12). See CP003 in [docs/RULES.md](docs/RULES.md).

## [0.39.0] - 2026-12-21

Security readiness. Every security claim is linked to the tests that check it, no output can call non-formal evidence "proven", releases can be verified end to end, and the code is packaged for external review (1.0 criteria 6 and 7).

### Added
- **Threat model linked to tests:** each claim in [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) ends with `Tests:` citations (`path.rs::test_name`), 84 distinct tests in all. `tests/v390_security_tests.rs` fails CI when a claim cites no test (and gives no `Untested:` reason), or when a cited test is removed, renamed, ignored, compiled out, commented out or is not a `#[test]`. Every list style counts as a claim, and `Untested:` must open a sentence and give a reason. The suite-growth CI job also checks every citation against the tests cargo lists (`examples/threat_model_cites.rs`).
- **Evidence-kind property test** (`tests/v390_evidence_kind_tests.rs`): 840 generated checks (every evidence kind × verdict × estimate shape × claim) in 200 reports, rendered as JSON, through the library and HTTP APIs, as text and Markdown, and in envelopes v1alpha1, v1beta1 and v1; software verification reports are swept through terminal, Markdown, HTML, SARIF and JSON. The test asserts that "proven" (and "proved", "provably", "proof") appears only on formal checks, and that every statistical PASS carries n, an interval, a method and a dataset digest.
- **Release supply chain** ([docs/RELEASE_VERIFICATION.md](docs/RELEASE_VERIFICATION.md)): `SHA256SUMS.txt` is signed keylessly with cosign (`SHA256SUMS.txt.sigstore.json`); each archive has a CycloneDX SBOM (`*.cdx.json`), covered by the checksums, the build provenance and an SBOM attestation; a `reproducible-build` job rebuilds the x86_64 musl binary independently with the released binary's own rustc and fails unless the bytes match. `scripts/release-build.sh` holds the release build flags, so anyone can rebuild and compare. `install.sh` is published among the checksummed, signed and attested files. It checks the signature when `cosign` is installed, and refuses a v0.39.0-or-later release whose signature bundle is missing (`CODEPROOF_REQUIRE_SIGNATURE=1` makes cosign itself mandatory).
- **Review package** ([docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md)): scope (gate, approvals, sandboxing, server mode, keys, log, untrusted input, releases), build and test instructions, the threat model, known limitations, and how findings are reported and graded.
- Requirement CP-67 and its tests: `tests/v390_{security,evidence_kind}_tests.rs`.

### Changed (secure defaults, re-audited)
- `codeproof keygen` creates the private key owner-only (`0600` on Unix) from the moment it exists, writes neither key through an existing file or link, refuses to run when either key file exists, and leaves no half-made pair when it fails. Before, openssl wrote the key with the default umask and it was tightened afterwards, and the public key was written through whatever was at its path.
- A signing key is refused (Unix) when other users can write it, when another user (other than root) owns it, or when it sits in a directory others can write without the sticky bit, as OpenSSH does.
- `codeproof api --allow-exec` needs a bearer token (or tenants) on every listener, loopback included: any local user can reach a loopback port.
- The HTTP API answers every refused path with one 403 message. Before, the message named the server's root and told a missing path from one outside the root, which let a client probe which files exist on the host. Other error messages name the root `<root>` (a report that is not JSON, a policy that does not load).
- **Evidence kinds are enforced on read.** Reading or sealing (`codeproof seal`) an acceptance report removes a `claim` that claims proof from any check but a passing formal one (the key in any case, and look-alike letters and invisible characters folded away) and turns a non-formal check's PASS or INFO into INCONCLUSIVE; a formal check demoted by a broken seal loses its claim; a statistical PASS without n, an interval, a method and a sha256 dataset digest becomes INCONCLUSIVE (a statistical FAIL stays FAIL). Envelopes v1beta1 and v1 refuse a statistical PASS or INFO without `dataset_sha256`, and any proof claim but on a passing formal check (in any case); only statistical checks export as `model_evaluation`.
- **Stored reports.** A 0.38 report whose statistical PASS or INFO has no dataset digest (agent prompt-injection estimates were produced without one) reads as INCONCLUSIVE in 0.39; re-run the evaluation to get a digest.
- Release binaries remap `$HOME` to `/home` and `CARGO_HOME` to `/cargo-home` (before, `$HOME` was mapped to `/cargo-home`).
- THREAT_MODEL.md now matches the code: OIDC has been built in since 0.34, and tenants have shared the analysis queue fairly since 0.34. SECURITY.md no longer refers to the MCP `--read-only` flag, which has been the default since 0.7.2.

### Fixed
- **Forged proof claims passed through.** A non-formal check in an imported acceptance report could carry `claim: "proven"`, and it reached the report JSON and the API's `evidence` result unchanged (envelopes v1 and v1beta1 already recomputed the claim). Found by the new property test.
- **Statistical estimates without a dataset digest.** Agent prompt-injection estimates and monitor drift estimates were produced without one, even on PASS. They now carry the digest of the data they were computed from.
- **Review of this release** (an internal adversarial pass over the diff, 13 confirmed findings, each fixed with a regression test): signing-key checks bypassed by ownership and the key's directory; keygen writing the public key through a link; the HTTP API naming its root in error messages; `PROVEN`, `proved`, fullwidth, Cyrillic or zero-width spellings of a proof claim and a `Claim` key passing the checks; a formal check that failed accepted as `proven` in an envelope; `codeproof seal` sealing a forged claim; `install.sh` outside the signed checksums and silently skipping a missing signature; the threat-model checker accepting other list styles, buried `Untested:` and tests compiled out; tests that passed without openssl.
- **Rust data flow lost updates made inside loops and blocks.** `total += out.len()` or `last = parse(s)` inside a `for` loop left the local looking like the constant it started as, so an assertion on it was reported as disconnected (CP009). Such a local now carries the origin of what is added to it; a pure iteration counter is still a constant. Found by self-verify on this release's own tests; benches and the corpus are unchanged.
- **A `command:` signer script could be refused as "text file busy"** (`ETXTBSY`) right after it was written, while another thread's fork still held it open; the spawn is now retried for about a second. Seen in CI with parallel tests.
- **A formal `model.accuracy` check exported as `model_evaluation`** with an empty dataset digest, next to a v1 claim of "proven". Only statistical checks export that way now.

## [0.38.0] - 2026-12-21

Robustness: fuzzing and every platform. Every parser of untrusted input is fuzzed in CI, Windows joins Linux and macOS as a tested platform, no syntax-tree walker recurses in proportion to depth any more, and isolated mode runs tests against a private copy of the tree instead of mounting the original. The 30-day fuzzing clock of 1.0 criterion 5 starts at this release.

### Added
- **Fuzzing** ([docs/FUZZING.md](docs/FUZZING.md)): `fuzz/` holds 11 cargo-fuzz targets (`frontend` for every language front end; `config`, `policy`, `approval`, `decision`, `report` and `pack` loaders; `translog` lines and checkpoints; the `http` request reader, `lsp` framing and `mcp` JSON-RPC), with 62 seed inputs. Each target calls the same entry point in `src/fuzzing.rs` that production uses, through small parsing halves split out of the loaders (`CodeProofConfig::from_toml_str`, `evidence::report_from_str`, `translog::parse`/`verify_parsed`, `mcp::serve_lines`, `api_http::read_request_from`). PR CI runs every target for 60 s; `.github/workflows/fuzz-nightly.yml` runs each for 30 min (90 min for `frontend`). Each crash input is kept under `fuzz/regressions/` and replayed by `tests/v380_fuzz_regressions_tests.rs` in a child process, so a regression is a test failure, not a crash of the test binary. The `fuzz/` crate is not part of the published package.
- **Windows** ([docs/WINDOWS.md](docs/WINDOWS.md)): `windows-latest` is in the CI matrix next to `ubuntu-latest` and `macos-latest`, and the full suite, including the hostile-fixture suite, runs on all three. Repository-relative paths are written with `/` on every platform (`src/paths.rs`), so reports, SARIF, caches and hashes are byte-identical. Drive letters, UNC paths, drive-relative paths, reserved device names (`nul.txt`, `COM1`) and case-insensitive collisions are handled. Test commands run under Git for Windows' `sh.exe` (or `cmd.exe /d /s /c` without it) in a job object that kills every process the command started. `.gitattributes` sets `* -text`.
- **Iterative walkers:** `src/walk.rs` (`preorder`, `descendants`, `preorder_with`, `fold_postorder`, `fold_subtrees`, and `Links`, a per-file index of parent and sibling links) replaces recursive traversal in the analyzers, data-flow rules, index, metrics and mutation engine. Analysis threads use an 8 MB stack instead of 256 MB, and a 50,000-level file is analysed on it. Files deeper than 100,000 levels are reported unanalysed (CP100, exit 3). Evaluators that still recurse stop at 200 nested expressions and abstain for that test.
- **Isolated mode copies the tree** into a private (0700) temporary directory and mounts the copy (`--mount`, CSV-quoted); the original tree is never mounted. Results are read back without following links, regular files only, with size caps (`src/confined.rs`). Coverage paths from the container are mapped back to the repository.
- **Interruption cleanup:** SIGINT and SIGTERM stop the test command, remove the container and delete the copy and the mutation sandbox, then CodeProof exits 130 or 143 (`src/interrupt.rs`). Inside the container a small watcher kills the container's processes when CodeProof goes away, so a SIGKILLed CodeProof does not leave a running container. Containers are labelled with their owner, and each run removes leftover containers whose owner has died on the same host.
- **The 0.25 leftovers:** a 1,000-request mixed soak of the HTTP API that checks threads, file descriptors and memory return to their level (`tests/v380_soak_tests.rs`); a `kill -9` during `mutate` after which the original tree's hash is unchanged; and validation of `verify` and `scan` SARIF against the SARIF 2.1.0 JSON schema plus URI and rule-index checks (`tests/v380_robustness_tests.rs`).
- **Bounded CI time:** the test binaries are dealt into shards per OS by `scripts/test-shards.sh`, and a `test-shards` job checks every target ran in exactly one shard on every OS. Self-verify reports the test run's duration. The `suite-growth` job fails when the number of tests grows more than 20% over `.github/suite-baseline.json` without a "Test suite growth:" line in the top changelog section.
- Requirement CP-66 and its tests: `tests/v380_{walkers,dataflow_depth,fuzz_regressions,robustness,soak,complexity,review}_tests.rs`, and unit tests in `src/paths.rs`.

### Changed
- CI workflows run their steps with `bash` (`pipefail`), so a failing command piped into `tee` fails its step.
- The `isolated` container is started with `--interactive` and a watchdog wrapper; an image or daemon error (exit 125) is reported as invalid input (exit 2).
- `TMPDIR` inside the verified tree is refused for isolated runs; a symlinked `.git` is copied as a link.
- The analysis cache's per-file extract format changed; old entries are misses.

### Fixed (adversarial review before release)
Reviewers and the fuzzers tried to break this release before it merged. Every bug below was reproduced first and now has a regression test that fails without its fix.
- **Found by fuzzing:** a JavaScript test name that opened with a quote but never closed and ended in a multi-byte character panicked on a byte slice. Found within minutes of `frontend`'s first run; this predated 0.38.
- **Deep and wide inputs were quadratic or worse.** Raising the depth limit exposed tree-sitter's `parent()` and sibling lookups, which walk down from the root, inside per-node loops. Examples: a 40,000-term Kotlin `+` chain took over 150 s, 10,000 nested Rust functions 90 s, a 45,000-level Rust file under `mutate` 135 s, and 30,000 Go tests in one file over 150 s. JavaScript nested `describe`s and Ruby nested calls were cubic. Walkers now read the per-file `Links` index, memoize what nodes inherit from their ancestors, and compute per file or per scope what was computed per test. The same inputs take 0.1–0.7 s (30,000-wide files 2–5 s), and `tests/v380_complexity_tests.rs` checks that 4n takes less than 12 times as long as n in every language (linear work measures 4–9 times on loaded CI runners because of cache effects; quadratic work measures 16 or more). Output is identical to before on the fixtures, examples, benches and this repository.
- **A grammar scanner could abort the process.** 511 nested Python `with` blocks at 1-space indents, or a Ruby heredoc delimiter of about 1 KB, overflowed tree-sitter's 1 KB scanner state and killed CodeProof (exit 134). Such files are now reported unanalysed before parsing, and the rest of the run goes on.
- **Isolation (12 findings):** the copy was readable by other users; Ctrl-C left the container, the copy and running test processes behind; a SIGKILLed CodeProof left its container running; a planted link in the container's output (to `/etc/shadow` or `/dev/zero`) was followed when results were read back; coverage from isolated runs reported "0 executed lines" because its paths named `/workspace`; a copy made inside the tree copied itself; read-only directories stopped the copy from being removed; a partial copy was left after an error; the mount argument was not quoted for paths containing separators; and `scripts/test-shards.sh` output piped into `tee` hid a failing exit code.
- **Windows review:** paths deeper than `MAX_PATH`, `PATH` lookup of `sh.exe`, and the `cmd.exe` fallback's quoting.
- **Found by the first Windows CI run:** coverage paths from an isolated run's copy were not mapped back when they started with a drive letter; V8 coverage (`file:///C:/...`) was read as `/C:/...` and matched no file; and the language server turned a canonical `\\?\C:\...` path into a URI that read back as `//?/C:/...`. Several tests also embedded Windows paths unescaped in TOML, JSON or git config, or depended on another test binary having run first.
- **macOS: a background child could survive the run.** macOS `kill(-pgid)` is not atomic with `fork`, and the follow-up sweep stopped at its first pass with nothing live to signal, which could come before a member forked during the kill was listed; the `sleep` then held the output pipe until it ended. The sweep now needs four quiet passes in a row (bounded at 100).
- **Rust macro arguments:** a raw string or a char literal containing `)` or `,` (including `'\''`) split the arguments of `assert_eq!` in the wrong place, producing a CP009 false positive.

### Known limitations
- Windows has been checked only by cross-compiling and linting locally until this release's CI runs on `windows-latest`. It has no signal handler: an interrupted isolated run leaves its copy in the temporary directory, and its copy step goes by path, so the copy-time link race is closed on Unix only.
- After a SIGKILL of CodeProof the container is removed, but a trusted-local test command, the isolated copy and the mutation sandbox are left behind.
- The Podman watchdog is untested against a live Podman.
- Data-flow rules abstain past 200 nested expressions, so recall drops on such tests.
- Ruby examples at every level of a deeply nested `describe` are still quadratic in that nesting (about 20–30 s at 2,000 levels).
- A malformed Kotlin file can use up to five parse budgets (about 13 s) before it is reported unanalysed.
- The 30-day fuzzing clock starts at this release; the 1.0 criterion is not met yet.

Test suite growth: 603 to 712 tests (+18.1%), within the 20% limit; the new tests cover fuzz regressions, Windows paths, deep and wide inputs in every language, isolation and the soak.

## [0.37.0] - 2026-12-20

Accuracy II: language parity and an external held-out corpus. Kotlin, C# and Ruby get the data-flow rules the other languages have, the symbol index covers them and Rust, and `bench --suite heldout` measures accuracy on code the authors did not choose. That corpus is empty at release: the process for contributing to it opens now, and until non-authors contribute cases its result is INCONCLUSIVE. 1.0 waits for it; it is not replaced with an author-built set.

### Added
- **CP009, CP012 and CP013 for Kotlin, C# and Ruby** (`src/dataflow/{kotlin,csharp,ruby}.rs`). CP009 fires when every operand of an assertion is a literal or constant local; CP013 when assertions check only values a stub returned (MockK, Mockito-Kotlin, Moq, NSubstitute, FakeItEasy, RSpec doubles, `allow(..).to receive`, Minitest::Mock); CP012 for a discarded production return in a test with no non-constant assertion. The rules abstain when unsure: project assertion helpers, `verify`/`Received`, locals rebound in branches or captured by lambdas and blocks, `lateinit`, the RSpec implicit subject, `allow_any_instance_of`, void or side-effect-named methods, calls with lambda arguments, and (in Ruby) any method whose name does not look like a query.
- **The symbol index covers Kotlin, C# and Ruby** (declarations, packages and namespaces, imports, `using`s, `require`s; Kotlin star imports and same-package names, C# enclosing namespaces) **and Rust** (`mod` trees from every crate root Cargo.toml places, `use crate::`/`self::`/`super::`, grouped and glob imports, `pub use` re-exports, workspace crates by unambiguous name). Names it cannot resolve with certainty are abstained on.
- **tsconfig/jsconfig `paths` and `baseUrl`**, read as JSONC and followed through relative `extends` (up to 8 hops). Ambiguous or unresolvable aliases, and configs that extend a package, are abstained on.
- **Warm index reuse:** the built index is cached under a digest of every file's contribution and of every outside file resolution read (`go.mod`, `tsconfig.json`, `Cargo.toml`). On the 20,000-file synthetic repository a warm re-scan adds 15–22 ms for the index (about 250 ms before). `perf` reports `index_ms` and `index_reused`.
- **`verify --diff` and `mutate --diff` mutation scoped by `impact`:** mutants in changed code that no selected test can reach are reported in `out_of_scope` with a reason instead of being run. Report fields `MutationSummary.impact_scoped` and `out_of_scope` are optional and additive.
- **The 0.27 assertion gaps:** Go testify suites (`s.Equal`, `s.Require().X`, `suite.Run` under any import alias, suites declared in sibling files); chai should-style (`x.should.equal(y)`, and `x.should.equal(x)` as CP004); `assertTrue(Boolean.TRUE)` as CP004 in Java and Kotlin; destructured `require` and import specifiers of `assert`, `node:assert` and chai, including renamed bindings.
- **Skip and focus vocabularies in framework packs:** the built-in names now live in eight pack files under `packs/`, and a project's `[[framework_pack]]` can add `skips` and `focus` names without code. They are scoped to the project and language and are part of the cache key.
- **Helper summaries** for returns-receiver (Rust, Python: a fluent helper's value keeps its receiver's origin), void (a Python test helper that returns nothing is not a discarded return) and throws (a helper that always raises, propagated through unconditional calls up to 8 deep; used for Python `pytest.raises`/`assertRaises` blocks).
- **`bench --suite heldout`** reads `fixtures/heldout`: cases contributed by people who are not CodeProof authors (`heldout.toml` lists the authors), each labelled independently by two non-authors, with a third non-author settling any disagreement. It reports n, Wilson intervals, raw agreement and Cohen's kappa, and is **INCONCLUSIVE (exit 3)** when there are no cases, the corpus is one-sided, or kappa is undefined or below 0.6. `--format markdown --output docs/HELDOUT.md --check` keeps [docs/HELDOUT.md](docs/HELDOUT.md) current; CI runs it and reports exit 3 as a notice. `--corpus FILE.json` keeps its earlier meaning.
- [docs/HELDOUT_LABELLING.md](docs/HELDOUT_LABELLING.md), the labelling guide, and a "Contributing Held-out Cases" section in CONTRIBUTING.md.
- **Accuracy corpus:** 150 blind-labelled cases for CP009, CP012 and CP013 in Kotlin, C# and Ruby (16–17 per cell, 8 positive each; 50 excerpted from commit-pinned, permissively licensed repositories). The labeller saw neither the detectors nor their output. 18 regression cases (K17–K22, CS17–CS22, RB17–RB22).
- Tests (CP-65): `tests/v370_{languages,gaps,index,heldout}_tests.rs`.

### Measured
[docs/ACCURACY.md](docs/ACCURACY.md) now scores 2,017 cases: TP 682, FP 159, TN 867, FN 365 overall (0.36: 1,849 cases, TP 659, FP 151, FN 307 before this release's cases were added). On the new blind-labelled Kotlin, C# and Ruby cells the rules raise no false positive (specificity 100% in all nine) and find few defects:

| Rule | Kotlin | C# | Ruby |
| --- | --- | --- | --- |
| CP009 | 3 of 9 | 2 of 9 | 3 of 9 |
| CP012 | 1 of 9 | 1 of 9 | 1 of 9 |
| CP013 | 3 of 9 | 5 of 9 | 3 of 9 |

Most misses are calls wrapped in `assertDoesNotThrow { }` or made on a mock, where the rules abstain by design. CP012's recall is low in every language (23.9% overall). No detector was changed to fit these cases. The 0.27 gap fixes moved Go precision from 72.5% to 77.9% and CP002's recall from 82.2% to 83.3%; the review fixes removed one C# CP013 false positive. The held-out suite is INCONCLUSIVE: it has no cases yet.

### Changed
- `corpus/baseline.json`: FluentValidation gains 4 CP012 findings, each read and confirmed: should-not-throw tests that discard `Validate`/`ValidateAsync`'s result and assert nothing.
- docs/EXIT_CODES.md: `bench` may exit 3 for an INCONCLUSIVE held-out suite read from a directory. This adds a case to the frozen contract; no existing code changes meaning.
- The analysis cache's per-file extract format changed; old entries are misses.
- **Brokered execution:** a `failed` broker result is a failing test only when the command itself failed (`nonzero_exit`, `signalled`, `output_invalid`). A session the broker killed at its memory limit, or a `failed` result with no reason or an unknown one, is an error and no longer a test result. A broker refusal, including `executable_missing`, remains an error. Because CodeProof runs `sh -c <command>`, the broker checks only that `sh` exists: a tool missing inside the command still exits 127 and is reported as the command failing, as in the other execution modes.
- **Brokered execution:** the broker's `evidence_digest` (Sandbox `exec_evidence/v1`) is read and checked; a malformed one is an error. It is not yet written to the verification report, because a new `TestRunSummary` field is a breaking library-API change (cargo-semver-checks), so that waits for the next breaking release.

### Fixed (adversarial review before release)
Three independent reviewers tried to break this release before it merged. Every bug below was reproduced first and now has a regression test with a control that must keep its verdict.
- **`verify --diff` mutation scoping skipped code that tests run.** Reach is by name, so a function called through a protocol or by a computed name was reported out of scope although a selected test executes it: JS default exports, Go methods behind interfaces (`String`, `Less`), Kotlin operators, Ruby `+`, Rust `impl Read`, Java `Comparator.compare`, Python `getattr` dispatch. Such methods and files are now always in scope (see [docs/RUNTIME_EVIDENCE.md](docs/RUNTIME_EVIDENCE.md#diff-scoped-mutation---diff-v0370)). JS workspace packages and Go multi-module repositories (`go.work`, `replace`) resolve instead of looking external, and a changed file no test is selected for stays in scope when the index abstained on any import. Gaps remain (cross-file dynamic dispatch, reflection, macro-built names), so **`--no-impact-scope`** mutates every changed line as 0.36 did.
- **A helper defined twice in one file** (a Rust inline `mod tests`, or a Python/JS free function beside a same-named method) let an asserting definition credit calls to a non-asserting one. Such names are now credited to neither. This also predated 0.37.
- **Kotlin, C# and Ruby false positives:** assignments in Kotlin `when` entries and brace-less `if`/`for`/`while` bodies, and in Ruby `rescue` clauses, were not followed (CP009 on the "raised flag" idiom); Kotlin `"v=$n"` and `"""…"""` templates counted as literals; production functions named like matchers (`beautify`, `containsDigit`) were read as matchers in single-file mode; Ruby matcher arguments with a receiver (`eq(helper.compute)`) were literal; writes through local functions, object expressions, tuple and multiple assignment, assignments inside expressions and aliased Ruby collections were missed. **CP013** treated partial mocks and real-method stubs as mocks: NSubstitute `ForPartsOf`, Moq `CallBase`, Mockito `thenCallRealMethod`, MockK `callOriginal`, RSpec `and_call_original`; these are now spies, where only explicitly stubbed members are mocked.
- **C# and Ruby data flow was quadratic** in the tests of a file (4,000 tests: 82 s); Kotlin too. Class-level bindings are computed once per class: 3,000 tests now take under 0.4 s in each language.
- **The parser could run forever.** A malformed Kotlin file with a U+FFFD character made tree-sitter-kotlin-ng's scanner loop with growing memory (4.6 GB after 150 s). Every parse now has a budget (3 s plus 1 s per 100 KB); a file over it is reported unanalysed (CP100, exit 3), never a hang. The budget is wall-clock time, so a heavily loaded machine could mark a very large file unanalysed. This predated 0.37.
- **Held-out suite:** an adjudicator who labelled the case is refused (a third person settles); Cohen's kappa is computed from integer counts, so exactly 0.6 is not "below 0.6"; `--check` is refused for the held-out suite over a JSON corpus, whose output carries timings.
- **Go:** `suite.Run` under an aliased testify import (`tsuite.Run`) hands the test to the suite, so the outer `Test*` is not assertionless.
- **Python throws summary:** a helper raises unconditionally only if no earlier statement can return; `if ok: return cfg` followed by `raise` is conditional (it had produced a CP009 false positive).
- The C# CP012 message names the receiver as written (`new Calc().ComputeAsync`, not `newCalc()`), which changes the finding symbol for such receivers. Gradle `src/testFixtures` is test support, not production.

## [0.36.0] - 2026-12-20

Accuracy I: every rule measured. Every rule, and every language a rule applies to, now has at least 15 labelled cases, and [docs/ACCURACY.md](docs/ACCURACY.md) reports each rule's recall, specificity and precision with Wilson 95% intervals. The numbers are estimates on this corpus, not pass bars, and several are low: they are published as measured.

### Added
- **`bench --suite accuracy`** scores the regression and dev suites plus an on-disk corpus in `fixtures/bench/<RULE>/cases.toml` (`--corpus DIR` points elsewhere). 1,849 cases in all: 1,577 on disk, of which 631 (40%) are commit-pinned excerpts of permissively licensed public repositories and 946 were written for the corpus.
  - A case is one file analysed at a repository path, or a small project (`head/`, optional `base/`, optional coverage report) run through `verify`. So CP010, CP011 and CP014, which read coverage and diffs, are scored like the static rules.
  - Every case records its origin. A real case must carry an `https` source pinned to a 40-hex commit and a licence from MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC or Unlicense, or an SPDX `OR` choice among them. The loader refuses an unpinned source, another licence, a duplicate id, an unknown rule or language, or a case in another rule's directory.
  - `also` lists other rules whose defect a case also has; those rules are not scored on it.
  - Project cases are hermetic: tests run only when the project's `codeproof.toml` names a `test_command`, so a result never depends on which toolchains are installed.
  - The suite exits 1, naming each gap, when a rule has fewer than 15 positive or 15 negative cases, or a (rule, language) pair the registry lists has fewer than 15 cases.
- **Per-rule and per-language metrics:** specificity and negatives per rule, a new (rule, language) table, and real versus authored counts.
- **`bench --format markdown`** for the accuracy suite writes a deterministic report (no timings) listing every misclassified case. **`--check`** compares it with the file at `--output` and exits 1 if they differ. CI runs `bench --suite accuracy --format markdown --output docs/ACCURACY.md --check`.
- 18 tests (CP-64): the loader's refusals, counting, project cases and their isolation from the caller's git setup, the minimum-count gate, `--check`, the committed corpus and ACCURACY.md, and one test per detector fix below, each paired with a control that must still be detected. Of 23 mutants of the new checks and fixes, all are caught; four were caught only after the tests were strengthened (conftest.py, a local set by an injected callback, the host's global git config, and a commit hash after `#`). A 24th mutant was equivalent.

### Changed (detector fixes from triaging the first measurement)
The first full run found 181 false positives and 315 false negatives. Four review passes, one per group of rules, sorted every disagreement by the docs/RULES.md definitions alone. They found 14 label errors, and no case was relabelled to agree with the detector. The fixes below took the false positives to 151 and the false negatives to 307. Because these rules were changed on the cases that exposed their errors, their rows are optimistic, and ACCURACY.md says so.
- **CP006:** in JS/TS, Go and Java a mock name must end a word (`mockUser`, not `mockupLayout`), as Python and Rust already required. `conftest.py` is test support.
- **CP002:** a Go `.Skip()`, `.SkipNow()` or `.Skipf()` counts only on the test's own handle (a parameter, or a suite's `s.T()`), not on `lexer.Skip()`.
- **CP007:** a PEM header is a secret only when key material follows it, so a parser's `BEGIN … PRIVATE KEY` constant is not. EC, OpenSSH and encrypted private keys are now detected too.
- **CP003:** path-qualified and library assertion macros in Rust (`insta::assert_snapshot!`, `assert_matches!`, `prop_assert_eq!`) count as assertions. So do `unittest.mock`'s assertion methods, the `numpy`/`pandas` testing modules and snapshot matchers in Python. An unresolved helper merely named `assert_*` still earns nothing (0.29's rule).
- **CP009:** in JS/TS, a local written inside a callback (`on('e', v => { got = v })`, `xs.forEach(x => seen.push(x))`) is never a pure constant. `obj.k = v` no longer replaces the origin of all of `obj`.
- **CP012 / CP009 (Python):** statements inside `for`, `while`, `if` and `try` blocks are analysed; their assertions were invisible before.
- **CP012 (Python):** a call in the expected-exception idiom (`try: call(); pytest.fail(..) except E: ..`) is not an ignored return.
- **Corpus baseline** (`corpus/baseline.json`) updated for these fixes:
  - flask: CP012 goes from 10 to 2. Eight were side-effect calls (`flask.template_rendered.connect(record, app)`) whose effect the test asserts inside a `try` block, which was invisible before. The finding that remains is real: `tests/test_helpers.py` builds an `AssertionError` without raising it, so that test cannot fail.
  - requests: CP003 goes from 12 to 10, because tests that assert through `mock.assert_called_once_with` are credited.
- **CP015:** Rust's `Result::expect(..)` is no longer read as a JS `expect(..)` matcher that made a test look strong.
- **CP010:** a mapped file with no instrumented line (an empty `__init__.py`) is not "never executed".

### Fixed (triage, corpus)
- An adversarial review of this release, run before merging, found the following problems. Each now has a regression test.
  - **Project cases are isolated from the caller.** They ran git with the caller's environment: with `GIT_DIR` or `GIT_INDEX_FILE` set (as git hooks set them), the bench committed to, or corrupted the index of, another repository. Host hooks and global config also ran. Bench git now drops those variables, reads no global or system config, and runs no hooks. Every project case is also its own repository, so a `.gitignore` in a directory enclosing `TMPDIR` cannot hide its files.
  - **The loader reads only the corpus.** A case path must be relative, without `..` and without symbolic links. A source is pinned only by a commit hash in its path, not its query or fragment. An id is letters, digits, `.`, `_` and `-`, so it cannot break ACCURACY.md's tables.
  - **`--check` is for the accuracy markdown.** With other suites or formats, whose output carries timings, it is refused with exit 2. An unreadable file is reported as such, not as "out of date".
  - **Detector fixes that had lost true positives 0.35 found:**
    - CP015: `await expect(..)` and `return expect(..)` are matchers again.
    - CP007: the key body is found after legacy `Proc-Type:`/`DEK-Info:` headers, a blank line, string concatenation or line continuations; a following line must be base64 only.
    - CP009/CP012: only a mutating method (`push`, `set`, `add` and similar) called in a callback counts as writing a local; `want.join(',')` does not.
    - CP002: a skip through a subtest's handle (`t.Run(.., func(st *testing.T) { st.Skip() })`) or an alias (`tb := testing.TB(t)`) counts.
    - CP006: `mockedPayment`, `fakesRepo` and `stubbedClock` are mock names; `mockery` is not.
  - CP003: `assert_awaited_once`, `assert_awaited_with`, `assert_any_await` and `assert_has_awaits` count.
- 14 label errors, each recorded in the case's `note`. In 13 cases another rule's defect was present by its definition and was added to `also`. In one, an excerpt had dropped its final assertion; it was restored from the pinned source.
- The 25 detections the 0.35 embedded suites counted as wrong-rule false positives were triaged by definition: each is a real CP003 or CP009 defect, recorded as unscored (`EMBEDDED_ALSO`) rather than counted as an extra true positive, because they were found after seeing the detector's output. The regression and dev suites now have no false positive.

## [0.35.0] - 2026-12-20

One rule registry, frozen contracts. Everything CodeProof promises other programs is now written down once, versioned and tested for compatibility. See [DEPRECATION.md](DEPRECATION.md) for how these contracts may change.

### Added
- **`--exec-mode brokered`** (`ExecutionMode::Brokered`, `broker_exec`): repository commands run through the Sandbox broker's `broker.exec/v1` contract on a copy of the tree without `.git`, with egress only to the egress ids in `CODEPROOF_BROKER_NETWORK`. Fails closed: a missing broker, a missing sandbox layer, a refusal or an unreadable result is an error, never a test result or a fallback. Per-test `NODE_V8_COVERAGE` collection is refused in this mode. See `docs/BROKERED_EXECUTION.md`.
- **Rule registry** (`src/rules.rs`): one entry per rule holds its id, slug, name, severity, evidence kind, languages, what it detects, why it matters, the fix, bad and good examples, and known false positives.
  - The README rule table, `explain`, the new [docs/RULES.md](docs/RULES.md) and SARIF rule metadata are all generated from it.
  - `codeproof rules` lists the rules (`--format json|markdown`); `codeproof rules --sync-docs . --check` exits 1 when a generated file was edited by hand or is stale, and the test suite runs it.
  - `explain` shows languages, evidence kind and limits, and accepts a slug as well as an id.
- **JSON Schemas** (draft 2020-12) for every artifact, generated from the Rust types and committed under [`schemas/`](schemas/):
  - verification report, acceptance report, decision, policy, approval v2, pack manifest, pack bundle, transparency-log entry and checkpoint, fleet report, Intelligence OS envelope.
  - `codeproof schema --list` names each artifact, the field carrying its version and the current version; `codeproof schema <NAME>` prints one; `codeproof schema --write schemas --check` exits 1 when a committed schema no longer matches its type.
- **Version checks on load.** A verification report, acceptance report or decision whose `schema_version` has a different major (or `0.minor` before 1.0), or is newer than this release writes, is refused with a message naming that version, instead of being read with guessed meanings or reported as tampered. Policies and pack manifests may state `schema_version = "1"` (in `[policy]` and `[pack]`); another major is refused. An envelope with an unknown `detail.spec` fails validation by name.
  - A transparency log holding a decision or approval in a newer format is refused by name by every reader (`gate --log`, `check-decision --log`, `fleet report --log`, `audit verify-log`, `audit export`), instead of the record being skipped with its layer floors, anchors and revocations.
- **Compatibility fixtures** (`fixtures/compat/<release>/`): one artifact of every kind written by releases 0.23, 0.27, 0.31, 0.32, 0.33, 0.34 and 0.35, with the public keys that signed them. The suite loads each through the real loaders and commands, verifies old decision signatures, and validates each against the current schema.
- **Exit codes** are a contract: [docs/EXIT_CODES.md](docs/EXIT_CODES.md) has a row for every command. The suite checks that every command has a row and exits 2 on a bad argument, and runs scenarios for most listed codes.
- [DEPRECATION.md](DEPRECATION.md): anything deprecated keeps working, with a warning, for at least two minor releases, and is removed only at a release the changelog names.
- 12 tests (CP-63). Of 16 mutants of the new checks and fixes, all are caught; two were caught only after the tests were strengthened (the library default envelope version, and a newer approval in a log).

### Changed
- The verification report format is `0.8.1`: `execution_mode` may be `brokered`. Under the new versioning rule a new value is a new version; 0.8.0 reports still load.
- `export intelos` writes envelope detail **v1** (`intelligence.os/evidence/v1`) by default. `--detail v1beta1` and `--detail v1alpha1` still work, with a deprecation warning on stderr; both may be removed in 0.37 at the earliest.
  - v1 validates each check's evidence, so a report with a passing statistical check that has no `n`, interval and method (or a non-formal check claiming "proven") is now refused with exit 2 where the old default exported it. CodeProof's own evaluators always record these; a hand-written or imported report may not. Fix the report, or pass `--detail v1alpha1` meanwhile.
- **Library:** `accept::intelos::ExportOptions::v1beta1: bool` is replaced by `detail: DetailVersion`, and `ExportOptions::default()` now means v1.
- A policy or pack manifest that states the new `schema_version` cannot be read by 0.34 or earlier (they reject unknown fields). Leave it out while older releases must read the file.
- SARIF rule metadata comes from the registry: it now lists `CP016` and `CP017`, which were missing, and every rule's `name` is its slug (previously `CP100` and `CP101` were named `UnanalysedFile` and `SurvivingMutant`). Rules carry `fullDescription`, `help` with the fix, and `properties` (slug, evidence kind, tags).
- `codeproof::index`, `codeproof::signer` and `codeproof::workspace` are `#[doc(hidden)]`: they are internals, not part of the supported library surface. The crate documentation lists the supported modules, now including `rules` and `schemas`.
- CI's semver job compares a pull request with the latest release tag instead of the base commit.

### Fixed (debug pass, before release)
- A log holding a decision in a newer format was read with that decision silently skipped, so `gate --log` lost its layer-rollback floor, `fleet --log` its anchors, and `audit export` guessed the record's meaning. Logs are now refused by name (above).
- A newer minor format version (1.1.0) was accepted, but readers recompute digests from the fields they know, so an intact record with a new field would have been reported as tampered. Newer versions are now refused by name; DEPRECATION.md rule 4 says why.
- Schemas said less than the loaders check: version fields now carry the versions each reader accepts (a pattern, a constant or an enum), the envelope requires `detail`, a non-blank subject and a known `detail.spec`, and the policy schema accepts `min_level = "proven"`, the alias the loader reads as `confirmed`.
- The Backstage plugin's fleet schema required fields that 0.32 and 0.33 fleet reports lack; they are optional there now, as in the Rust type and in `schemas/fleet-report.schema.json`.
- `explain` and docs/RULES.md offered `codeproof:ignore[...]` for CP010, CP011 and CP014, whose findings are never suppressed inline; they no longer do, and the others say a suppression may sit on the line or the line above.
- `schema --write DIR` with a stray `*.schema.json` printed "Wrote" without changing it, while `--check` kept failing; both now exit 2 naming the file. `rules --sync-docs` reads a CRLF README (and keeps its line endings) and refuses a README with two generated blocks instead of checking only the first.
- A panic exited 101; it now exits 2, the documented code for an internal error.
- `schema --list` titles named commands that do not exist (`accept`, `export --to`).

### Fixed
- `explain` with an unknown rule listed `CP001`..`CP014`; it now names the real range.
- A v0.34 deadline test used a one-file project that could finish inside its 1 ms deadline under load, failing CI intermittently; it uses a larger project.
- The first 0.35 CI run failed on Linux, macOS and the GitHub Action self-check: `.gitignore` ignores `*.pem`, so the compatibility fixtures' public verification keys never reached the repository and the 0.23 artifacts could not be verified. The original public keys that made those signatures are now tracked (`!/fixtures/compat/*/*.pub.pem`; private keys stay ignored); no signature was regenerated. A new test fails if git ignores any compat fixture or if a fixture holds a private key.

### Deviations
- Version fields keep their frozen names (`schema`, `version`, `detail.spec`) rather than all being renamed `schema_version`: renaming would break every existing reader. `codeproof schema --list` and each schema's `x-codeproof-version-field` name the field.
- v1alpha1 is deprecated, not removed: under the new policy it must warn for two minor releases first.

## [0.34.0] - 2026-12-18

Service hardening and observability. The shared server is fair under load, bounded end to end, and observable from outside; the fleet view no longer trusts a report's own clock. See [docs/OPERATIONS.md](docs/OPERATIONS.md#the-http-server).

### Added
- **Fair scheduling.** Each tenant has its own queue inside the shared `--queue` bound, drained by weighted deficit round-robin. `weight = 1..100` in `tenants.toml` (default 1) sets a tenant's share. New metrics: `codeproof_api_tenant_queued{tenant}` and `codeproof_api_queue_wait_seconds` by tenant. Analysis replies carry `Server-Timing: queue;dur=…, total;dur=…`.
- **Analysis deadlines.** `codeproof api --analysis-timeout SECONDS` (1 to 86400). Analysis checks the deadline between files and phases; a request past it is answered `504 Gateway Timeout` with `"verdict": "INCONCLUSIVE"` and code `deadline_exceeded`, never a partial result. A request whose deadline passes in the queue is not started.
- **OIDC bearer tokens.** `--oidc-issuer`, `--oidc-audience`, `--oidc-jwks` and `--oidc-tenant-claim` (default `codeproof_tenant`) accept JWTs signed with RS256 (≥ 2048 bits), ES256 (P-256) or EdDSA (Ed25519), checked with the `openssl` command against a pinned JWKS file that is re-read when it changes. `iss`, `aud`, `exp` (required), `nbf` and `iat` are checked with 60 s leeway; `none`, HMAC and `crit` headers are refused. The tenant claim selects a tenant from the tenants file; a tenant without `token_env` signs in only through OIDC.
- **OpenTelemetry.** `--otel-file FILE` (or `CODEPROOF_OTEL_FILE`) on any command appends OTLP/JSON spans: a root span per command, `verify.analyze`, `verify.tests`, `verify.mutation`, `verify.contracts`, `scan.analyze`, `gate.decide`, and per request `api.request` (continuing a W3C `traceparent`) and `api.analyse`. With tracing on, the gate's decision records `trace_id`, covered by its digest.
- **Fleet ordering.** `fleet report --log audit.jsonl` orders reports by the sequence of the first logged decision citing them; `--evidence-key KEY` by the signed time of reports sealed with `KEY`. A report without such an anchor is listed but never latest; a repository with none shows `NO ANCHORED REPORT` and counts as inconclusive. Each point records `digest`, `anchor` and `log_seq`; each repository `latest_basis` and `unanchored`. Without either option the old behaviour stays and is labelled `self-reported`.
- **Backstage plugin.** `integrations/backstage` renders `fleet report --format json`; `fleet-report.schema.json` describes it and a test validates real fleet output against the schema and checks the plugin's TypeScript types name every property.
- **Language server.** A malformed frame (bad or missing length, oversize body, overlong header, non-JSON or non-object body) is answered with a JSON-RPC parse error (-32700) and the session continues. Open, save and change are debounced (200 ms, `CODEPROOF_LSP_DEBOUNCE_MS`, at most 5000), so a burst of edits is scanned once.
- **Nightly load job** (`.github/workflows/nightly-load.yml`, examples `loadgen` and `lsp_bench`): 10,000 mixed requests from 200 clients with p50/p99 per route and a 30 s starvation limit; a 10× flood from one tenant against another's queue wait; LSP warm diagnostics on 10,000 files. Latency targets are reported, not failed.
- 24 tests (CP-62), plus scheduler, deadline, telemetry and OIDC unit tests.
- Of 43 mutants of the new checks and fixes, 41 are caught; one survivor is equivalent and the other is a release-ordering race no test can observe deterministically.

### Fixed (debug pass, before release)
- A request answered 504 released its tenant's in-flight slot while the worker was still running it, so a tenant could hold every worker by timing out. The slot is now freed by the worker when the job really ends.
- With `--log`, reports cited by the same decision were ordered by their own `generated_at`, so a stale pass beside a failure could be latest. They are now ordered worst verdict last.
- Verification reports converted for the gate or fleet took the time they were loaded as `generated_at`, not their own (signed) time.
- An analysis that finished just after its deadline (one slow file, checked only between files) was returned as a result; it is now answered 504 like any other late analysis.
- `codeproof lsp` did not exit on `exit` while its input stayed open (the reader thread was joined).
- An overlong header line after a valid `Content-Length` left the body to be read as the next frame's headers; the overlong line is now skipped without being buffered.
- OIDC: a token cached before a key was rotated out stayed accepted; the cache is now emptied when the JWKS changes. One unsupported key no longer disables the whole JWKS. Signatures are checked without holding the key lock. A static tenant token containing two dots is matched as a static token before any JWT check. A refused token's reply no longer carries file paths (they go to the server's log).

- The TypeScript analyzer reported a constructor whose parameters are parameter properties (`constructor(private readonly url: string) {}`) as an empty placeholder; such a constructor assigns fields and is no longer flagged (found by CodeProof's own scan of the Backstage plugin).

### Changed
- `codeproof::lsp::serve` takes `'static` input; `serve_sequential` serves without a reader thread or debouncing.
- `fleet::Point` and `fleet::RepoSummary` gain fields (above); `Decision` gains an optional `trace_id`.

## [0.33.0] - 2026-12-17

Keys and trust anchors. Every key CodeProof checks can now have a role, a validity window and a revocation point in the transparency log, and signing keys can live in an HSM or behind a KMS command. See [docs/OPERATIONS.md](docs/OPERATIONS.md#keys-and-trust-anchors).

### Added
- **Signer backends.** Wherever a command takes a private key (`--sign-key`, `--key`), it also takes:
  - `command:<program>` (absolute path): CodeProof runs `<program> public-key` for the PEM public key and `<program> sign` with the message on stdin, and reads a hex signature from stdout. This covers cloud KMS CLIs without linking their SDKs.
  - `pkcs11:<uri>`: signs through the OpenSSL `pkcs11` provider configured in `OPENSSL_CONF`, so the key never leaves the HSM.
  - A signature from either is checked against the signer's own public key before it is used.
- **Keyrings.** `--keyring keys.toml` lists public keys with roles (`evidence`, `approval`, `decision`, `log`, `witness`, `layer:<name>`, `layer:*`), `not_before` and `not_after`.
  - `gate` refuses a key used outside its role or window.
  - `check-decision --keyring` requires a signature, verifies it against the keyring's copy of the key, and checks every key the decision relies on at the time the decision was made.
  - `audit verify-log --keyring` requires the `log` role of the checkpoint key and counts only witnesses holding `witness`.
- **Revocation anchored in the log.** `audit append --kind revocation` with `{"revoked_key_ids": [...]}` revokes keys from that entry on.
  - Entries logged before the revocation keep their standing; later entries that rely on the key are refused when appended, and flagged by `verify-log`.
  - `gate --log` refuses a revoked key, and `check-decision --log` requires the decision to be in the log and checks revocations before its entry.
- **Policy-layer rollback protection.** A layer may state `serial = N` in `[policy]`.
  - `gate --log` refuses a layer older than the highest serial the log has recorded for that layer and key. When the gate signs, only decisions signed by its own key count, so an appended record cannot raise a floor.
  - `--min-layer-version NAME=N` pins a floor without a log.
  - `--layer-key-for NAME=PATH` binds a key to one layer, so a team key cannot sign the org layer. A name given to either option must match a layer, and two layers may not share a name, so a layer cannot be dropped or swapped for another.
  - `gate --log-checkpoint cp.json --log-key log.pub.pem` refuses a log that no longer holds a signed checkpoint, so a truncated or replaced log is not taken as the anchor.
- **Checkpoint witnesses.** `audit cosign` countersigns a checkpoint after checking the witness's own copy of the log holds its head, and, with `--previous`, still holds the checkpoint it witnessed before. `verify-log --witness-key K --witnesses N` requires N distinct trusted witnesses.
- **Stale-lock takeover.** The log's lock file records pid, host, time and PID namespace. A lock is taken over only when its writer was on this host, in this PID namespace, and has exited; the takeover is reported. `CODEPROOF_LOG_LOCK_WAIT_SECS` sets how long a writer waits.
- CI job "HSM signing (SoftHSM)" signs a checkpoint and a decision with an Ed25519 key in SoftHSM.
- 16 tests (CP-61). Of 47 mutants of the new checks, 46 are caught; the other is equivalent (it drops a redundant skip before inserting into a set).

### Fixed (debug pass, before release)
- `check-decision --keyring` checked the claimed key id but not the signature, so a forged or unsigned decision passed.
- A base layer could be replaced by a copy of another layer, dropping it although a key or floor was named for it.
- Approvals and attestations (top-level `key_id`) were not covered by log revocation.
- Checkpoint and witness keys revoked in the log were still accepted; `checkpoint` and `cosign` now refuse them too.
- A revocation id shorter or longer than 16 hex characters was accepted but never matched. Such ids are now refused, in the log and in `--revoked` lists.
- A lock held from another PID namespace on the same host name could be taken over while its writer was alive. A lock is also no longer removed by a writer that does not hold it.
- A `command:` signer that left a process holding its output open could stall the CLI; the signer now runs in its own process group, everything waits at most `CODEPROOF_SIGNER_TIMEOUT_SECS` (60 s), and the program must be named by absolute path.
- Any appender could raise a layer's serial floor to the maximum with an unsigned decision.
- One witness key in two PEM encodings counted twice; witnesses are now distinct by key material, which also keeps the log key from witnessing itself under another encoding.
- `audit verify-log` on a missing file said `VALID: 0 entries`; it is now an error.
- `check-decision --log` accepted any entry naming the digest; the entry must be an intact decision.
- A flaky integrity test (`test_mutation_scoring_never_fakes_100…`, failing about half the time on `main`, likely the macOS failure seen on the 0.32 roadmap PR) ran beside the file's other CPU-heavy tests; they now run one at a time.

### Changed
- `gate --base-policy` no longer requires `--layer-key` at parse time: `--layer-key-for` alone is enough.
- `LayerRef` and `PolicyMeta` gain an optional `serial`; records without one serialise as before.

## [0.32.0] - 2026-12-15

Enterprise deployment and ecosystem. CodeProof can run as a shared service for many teams, and its decisions leave an auditable trail. Organisation policy can set a floor that teams cannot lower, and findings reach developers in pull requests and editors. See [docs/OPERATIONS.md](docs/OPERATIONS.md).

### Added
- **Shared HTTP server.** In `codeproof api --listen`:
  - Analysis runs on a fixed pool of workers (`--workers`) behind a bounded queue (`--queue`); a full queue is answered 503 at once.
  - Connections are capped in total (`--max-connections`, 256) and per client address (`--per-ip`, 64).
  - Tenants (`--tenants tenants.toml`) each have a token (read from the environment), a request rate (token bucket; 429 with `Retry-After`) and an in-flight cap.
  - `/healthz` and `/readyz` need no token. `/metrics` serves Prometheus text: requests by route, status and tenant; analysis time; queue depth; busy workers; connections; and in-flight requests per tenant.
- **Policy layers.** `gate --base-policy org.toml --base-policy team.toml --layer-key org.pub.pem` merges signed layers (purpose `policy-layer`) under the repository's policy.
  - A layer may only tighten a rule it inherits; a loosening is refused with each change named.
  - `[policy]` settings combine strictest-wins.
  - The decision lists every layer with its digest and key id.
  - `policy resolve` prints the merged policy.
- **Transparency log.** `gate --log audit.jsonl` appends each decision; `audit append` adds approvals, revocations and policies.
  - Entries are hash-chained, and `audit verify-log` detects any edit, deletion, insertion or reordering.
  - `audit checkpoint` signs the size and head of the log; verifying against a checkpoint also detects truncation and replacement.
  - `audit export --format siem` writes one flat JSON object per entry.
  - Appends verify the chain first and take a lock file.
- **Key revocation.** `--revoked revoked.txt` lists key ids.
  - `gate` refuses (exit 2) when the evidence, approver, layer or signing key is listed.
  - `check-decision` and `audit verify-log` reject signatures by listed keys.
- **Fleet view.** `fleet report --repos repos.txt` summarises each repository by its latest stored report: verdict, pass rate, change and trend.
  - A repository with no readable report is inconclusive.
  - Unreadable files are listed.
- **CI and editor integrations.**
  - `scan --format github` writes workflow-command annotations, escaped so repository text cannot inject commands.
  - `scan --format gitlab` writes a Code Quality report whose fingerprints survive line moves.
  - The GitHub Action annotates PRs (`annotations: true`).
  - There is a GitLab CI template, a Buildkite plugin and pre-commit hooks.
  - `codeproof lsp` publishes scan findings as editor diagnostics on open and save, and clears them when fixed.
- 22 tests (CP-60):
  - log tampering in each form, including a forged entry with recomputed digests;
  - truncation and replacement caught by a checkpoint;
  - revoked keys;
  - loosening layers rejected, and tightening layers merged;
  - unsigned or edited layers refused;
  - a gate run with layers, a log and revocation;
  - the fleet view;
  - annotation escaping and GitLab fingerprints;
  - an LSP session that publishes and then clears a diagnostic;
  - tenants rate-limited and metered;
  - the tenants file;
  - 200 concurrent clients all answered;
  - a slow client and a per-address flood;
  - analysis requests on the worker pool;
  - five regression tests from the debug pass;
  - the configurable test budget, applied and range-checked.

### Fixed (adversarial debug pass)
- A layer could loosen a family alpha that its base left at the default. Layers now merge effective alphas (0.05 when multiplicity is on) and keep the smaller.
- Rejected connections were answered on the accept thread, so a flood of silent clients could stall it. Rejections are now answered on their own short-lived threads, with a fallback that does not wait.
- `check-decision --revoked` checked only the record's signature. It now also checks policy layer keys, the approver key and evidence keys, and names the one that is revoked.
- `audit append --kind decision` accepted any JSON. It now requires a decision record that matches its digest.
- The language server cleared one folder's diagnostics when a second folder was opened. Published diagnostics are now tracked per root.
- The language server mapped diagnostics to the resolved path when the editor named a symlinked root. It now uses the root the editor named.
- Past 64 rejections at once, a rejected client could get a connection reset instead of its 503 (seen on macOS). The inline answer now reads what the client already sent, without waiting, before closing.
- `api --queue 0` started a server that refused every analysis. It is now refused at startup, like zero workers or connections.
- Token comparison no longer leaks the token's length (it compares SHA-256 digests in constant time).

- **`project.test_timeout_secs`** in `codeproof.toml` sets how long `verify`'s test command may run, build included (default 180 s, 1 to 86400). Out-of-range values are refused. This repository sets 900, because its own suite reached about 165 s on macOS runners.

### Changed
- HTTP connection threads now only read requests and answer cheap routes, on a 512 KiB stack. Analysis runs on the workers, on the 256 MB analysis stack.
- `HttpConfig` gains `tenants` and `limits`. Code that builds it with a struct literal needs `..HttpConfig::default()`.

### Not in this release
- KMS/HSM signing backends, the Backstage plugin and OpenTelemetry spans move to 0.33.
- mTLS and OIDC are not built in; terminate them at a proxy.

## [0.31.0] - 2026-12-15

Acceptance at scale for models, agents and infrastructure. Gating many statistical checks at once no longer multiplies false accepts, evaluations gate on their worst slice, agent contracts understand paths, URLs, argument schemas and call sequences, infrastructure checks see deployed state, and evaluation runs can be signed. Statistical evidence is still never called proof: the new Intelligence OS v1beta1 detail says, per check, which kind of claim it makes.

### Added
- **Multiplicity control** (`[policy] multiplicity = "holm" | "by"`, optional `family_alpha`, default 0.05). Every statistical bound in a decision is one hypothesis. A single-trial binomial rate gets an exact binomial p-value; any other interval enters conservatively, with p = (1−confidence)/2 when it clears the bar and 1 otherwise. Holm is step-down; Benjamini–Yekutieli controls the false discovery rate under any dependence. A check that is not rejected becomes unresolved, and a correction never turns a failure into a pass. Each rule records its `adjustments` (p-value, method, adjusted level, family size). Simulation: 50 null checks per decision, 10,000 decisions, family-wise false-accept rate ≤5% under both procedures, against more than 30% uncorrected.
- **Sliced model evaluation** (`eval model --slice-by <field>` repeatable, `--min-slice-n`, default 30). Slices come from scalar dataset fields or the `metadata` object; items without the field form a `(missing)` slice. Each slice gets a Wilson interval (`model.<metric>.slice.<field>.<value>`), and `model.<metric>.worst_slice.<field>` fails when any slice fails and passes only when every slice passes. A slice below the minimum n is inconclusive unless its whole interval is below the bar.
- **Agent contracts v2**: `path_scope` (paths are percent-decoded at most three times and canonicalised: backslashes, `file://`, drive letters, `.`/`..`/`..;`, control characters and look-alike slashes and dots; a path that climbs above the root is refused), `url_scope` (hosts parsed the way browsers do: userinfo, IPv6, ports, trailing dots, `*.suffix` requires a subdomain; schemes default to `https`), `argument_schema` (required properties, types, patterns, enums, lengths, ranges, `additional_properties`) and `tool_sequence` (a finite automaton over tool-name globs). `no_disclosure` checks whose canaries no run was exposed to are marked vacuous, `require_exposure` makes them inconclusive, and `agent.canary_coverage` reports exposure.
- **Infrastructure**: `infra manifests --live live.json` compares planned Kubernetes objects with deployed state (`k8s.drift.*`, `observed`; a missing object fails). Terraform plans report refresh drift (`resource_drift`) as `terraform.drift`. `import opa` reads conftest and `opa eval` output, and `import kyverno` reads PolicyReport and ClusterPolicyReport, as `static` evidence (`observed` for cluster reports or with `--evidence observed`).
- **Evaluation-run attestations**: `attest eval-run report.json --key runner.pem [--runner FILE] [--seed S]` writes a DSSE envelope with an in-toto v1 statement (predicate `https://codeproof.dev/attestation/eval-run/v1`): the report digest, evaluated subject, verdict, evidence kinds, materials, runner digests, seeds and tool version. A report produced on ComputeMesh is marked unsigned at the worker. `attest verify-eval-run` exits 0 on VALID and 1 on INVALID.
- **Intelligence OS v1beta1** (`export intelos --detail v1beta1`, with `--evidence-key` to check the report's seal): per-check `claim` (`proven` only for formal evidence; `estimated`, `observed`, `static`, `judged`), `vacuous`, the estimate (value, interval, confidence, method, n, trials, dataset digest), multiplicity adjustments and evidence integrity. Validation rejects `proven` on non-formal evidence and a passing statistical item without n, an interval and a method. v1alpha1 stays the default.
- `CP-59` and `tests/v310_acceptance_scale_tests.rs`.

### Fixed (adversarial debug pass)
An adversarial review of the first build confirmed these. The `debug_pass` tests cover them:
- `path_scope` could be escaped with an encoded or backslashed separator: `/workspace/a%2fb/../../etc/passwd` and `/workspace/a\b/../../etc/passwd` read `/etc/passwd` on Linux but were inside the root to the checker. An escape that decodes to `/`, `\`, `.` or `%` is now refused, escapes are decoded once, `\` is a separator only in a Windows path (drive letter or `\\`) and is refused elsewhere, and `‥`, `…` and every fullwidth ASCII form are refused as look-alikes. Drive letters compare case-insensitively.
- Kubernetes drift compared only `spec`, `data`, `stringData` and labels, so a ClusterRoleBinding re-pointed at `cluster-admin`, or a Role widened to `*`, passed. Every top-level field the manifest sets is now compared. `stringData` is compared, base64-encoded, against the live `data` (the API server never returns `stringData`).
- Under `multiplicity`, a rule without a `metric` passed statistical checks on their own verdicts, which no correction reaches. Such a rule is now unresolved, with a reason that asks for a metric and a bound.
- Slice check ids collided (`us.east` and `us_east` both became `us_east`), and a literal `(missing)` value was merged with items lacking the field; `monitor` then compared the wrong slice. Slice ids are now injective (`us_2eeast`, `us_5feast`), and items without the field get `_missing`.
- A Kyverno `warn` result (a failed rule of an unenforced policy) and a conftest file with only warnings imported as PASS. Both are now inconclusive, and a conftest file passes only if some policy passed. Kyverno ids that read the same once joined (`a.b`/`c` and `a`/`b.c`) are kept apart with a digest suffix.
- `no_disclosure` searched escaped JSON, so a canary containing `\` or `"` never matched its own leak; string leaves are now searched raw, for exposure too.
- The v1beta1 validator accepted a passing statistical item with a reversed or zero-width interval, a confidence outside (0, 1) or zero trials; export now refuses it.
- A remote report that ended before a ComputeMesh source was recorded was attested as signed by the same runner. Checks with `execution_mode = remote` now mark it unattested.
- `argument_schema` rejected `5.0` as an integer; `tool_sequence` took the first matching transition, so overlapping globs rejected valid runs (it is now a nondeterministic automaton); DSSE payloads decoded from non-canonical base64, so one payload had several spellings.

### Fixed (CI)
- A policy rule compiled its `checks` glob on every evaluation, about 9 ms per 50-rule decision in a debug build. That made the 10,000-decision family-wise simulation take 150–320 s on CI runners, and `verify`'s own test run timed out. A pattern without glob syntax is now compared as a string; the whole v0.31 test file runs in about 8 s. `literal_and_glob_rule_patterns_select_the_same_checks` pins that literal and glob patterns select the same checks, and that matching stays case-sensitive.

## [0.30.0] - 2026-12-15

More languages and frameworks. Kotlin, C# and Ruby are analysed with the same rules as the other seven languages. Any test runner that writes JUnit XML, CTRF, TRX or RSpec JSON now yields per-test `observed` evidence. Projects can add assertion vocabularies as data (framework packs) without code changes. The real-repository corpus doubles to twelve pinned repositories, and every new finding is hand-triaged in `docs/BENCHMARKS.md`.

### Added
- **Kotlin** (`.kt`, `.kts`): JUnit 4/5 annotations, Kotest specs (`StringSpec`, `FunSpec`, `DescribeSpec`, `BehaviorSpec` and the others: `test`, `it`, `should`, `scenario`, `then`, with `x`/`f` prefixes for skipped and focused), MockK `verify`/`coVerify`/`confirmVerified`, Kotest `shouldBe` infix and chained matchers, kotlin.test `assert*`, `assertFailsWith<E> { }`, and stdlib `check`/`require`. Production rules: `TODO()`, `NotImplementedError`, empty non-override bodies, empty `catch` blocks.
- **C#** (`.cs`): xUnit `[Fact]`/`[Theory]` (with `Skip =`), NUnit `[Test]`/`[TestCase]`/`[Ignore]`/`[Explicit]`, MSTest `[TestMethod]`/`[DataTestMethod]`/`[Ignore]`. Assertions: `Assert`, `ClassicAssert`, `CollectionAssert`, `StringAssert`, FluentAssertions `.Should()`, Shouldly `ShouldBe` and `Should.Throw`, Moq `Verify`, NSubstitute `Received`/`DidNotReceive`. Production rules: `NotImplementedException`, empty non-override/virtual/partial bodies, empty unfiltered `catch`.
- **Ruby** (`.rb`): RSpec groups and examples (`describe`/`context`/`feature`/shared groups, `it`/`specify`/`example`/`scenario`/`its`, `x`/`f` prefixes, `skip:`/`focus:` metadata, examples without a block as pending), expectations in `before`/`around`/`after` hooks, and Minitest classes (`test_*` methods, `test "…" do`). Assertions: `expect(…).to`, `is_expected`, `assert*`/`refute*`/`flunk`, `must_*`/`wont_*`. Production rules: `raise NotImplementedError` or a `raise` whose message says the code is unfinished, and an empty `rescue`.
- Test-file conventions for the three languages: Gradle source sets (`src/test`, `src/jvmTest`, …), `*Test.kt`/`*Spec.kt`/`*IT.kt`; `*.Tests` projects and `*Tests.cs`; `spec/`, `test/`, `*_spec.rb`, `*_test.rb`, `test_*.rb`.
- Tautological-assertion folding for Kotlin (`x shouldBe x`), C# (`Assert.Equal(1, 1)`, `x.Should().Be(x)`) and Ruby (`expect(x).to eq(x)`, `assert_equal 1, 1`, where only `nil` and `false` are falsy).
- Mutation operators for Kotlin, C# and Ruby: arithmetic, comparison and logical operators (including Ruby `and`/`or`), negation, and boolean literals. Operators inside strings are never mutated, and Ruby `===` is left alone.
- **Results files** (`[project] results = ["build/test-results/**/*.xml"]`): JUnit XML, CTRF, Visual Studio TRX and RSpec JSON, detected by content. A file last modified before the test command started is refused as stale, and named in the report. If results files are configured but none from this run could be read, the verdict is inconclusive (exit 3). Limits: 64 MB per file, 10,000 files.
- **Framework packs** (`[[framework_pack]]` with `name`, `language`, `assertions`): extra assertion names for a language family, credited only in files that mention them. Built-in packs: Gomega, pytest-check, Sinon, Hamkrest. An unknown language is a configuration error (exit 2).
- **Cargo features** `lang-kotlin`, `lang-csharp`, `lang-ruby`, on by default. A build without them treats those extensions as unsupported. CI checks the build with `--no-default-features`.
- `doctor` parses a sample in every grammar compiled into the binary, instead of reporting a fixed "7/7".
- Bench: 48 regression cases (16 per language), bringing the regression suite to 192. Corpus: six repositories added (square/kotlinpoet, JakeWharton/timber, jbogard/MediatR, FluentValidation/FluentValidation, rack/rack, jnunemaker/httparty).
- `CP-58` and `tests/v300_languages_tests.rs`.

### Fixed (corpus triage)
The first scan of the new corpus repositories raised false positives, now fixed and pinned by `corpus_false_positives_stay_fixed`: Android Lint `.expect*()` chains, Kotlin `check()` and `assertFailsWith<E> { }`, Shouldly `Should.Throw`, RSpec `it(*args)` wrappers, SimpleCov `skip { }` filters, expectations in `before` hooks, and `raise NotImplementedError` with an interpolated dispatch message.

### Fixed (adversarial debug pass)
An adversarial review of the first build confirmed these. `debug_pass_findings_stay_fixed` and `debug_pass_results_matching` cover them:
- A Capybara `feature` group was reported as focused (`f` + `eature`). Only `fdescribe`/`fcontext`/`ffeature` and the like are.
- RSpec metadata was read from the whole argument text, so a description such as "sets focus: true" marked an example focused or skipped. Metadata is now read from symbol and `key: value` arguments only, and `:skip` and `:pending` symbols are recognised.
- An error message that only mentioned a domain word (`"Todo #{id} not found"`, `raise TodoAlreadyDone`) was a Critical placeholder in Kotlin, C# and Ruby. A message is now a placeholder only when it says so: `TODO`/`FIXME`/`TBD` in capitals, a message that is only `todo`/`stub`/`placeholder` or starts with `todo:`, or "not implemented" phrasing. Names such as `stubborn_retry` are no longer mocks.
- Empty C# interface implementations were placeholders: explicit implementations (`void IDisposable.Dispose() { }`), methods of a type with a base list, and hooks in an abstract class may be empty.
- A Ruby `# @req(…)` comment above the first test of a class or group, or on the first line of a test body, was not read, so the requirement matched no test.
- Kotlin backtick test names kept their backticks, so runner results never matched them.
- JUnit XML names with parameter types (`param(int)[1]`, `withDir(Path)`) never matched. The name is now cut at the first `(`.
- A result that names its file (RSpec JSON `file_path`, CTRF `filePath`, JUnit `file`) credited any test with the same description. It now credits only a test in that file.
- A results file dated after the run (clock skew, or a restored cache) was accepted as fresh. It is now refused.
- Kotlin generic calls with a trailing lambda (`buildList<String> { … }`) produced mutants that cannot compile.
- Tests that check through MockMvc `andExpect`, Espresso `check`, RestAssured `then()`, JUnit 4 `@Test(expected = …)`, MSTest `[ExpectedException]`, FakeItEasy `MustHaveHappened…`, Moq `VerifySet`/`VerifyGet`, NSubstitute `Received.InOrder`, `EnsureSuccessStatusCode`, mocha `expects`, `Minitest::Mock#verify` and `should_receive` were reported as assertionless.
- `val expected = expectedTotal()` counted as a Kotlin assertion, and `Assert.Inconclusive`/`Assert.Ignore`/`Assert.Pass` as C# assertions.
- `expect(stack.pop).to eq(stack.pop)` was reported as tautological. In Ruby a dotted operand sends a message each time it is evaluated.
- `doctor` now names the languages left out of a build, whose files are skipped.

### Known limitations
- Not fixed from the debug pass:
  - Tautology folding misses C# named arguments (`Assert.Equal(expected: 1, actual: 1)`), `Assert.That(true, Is.True)`, `Assert.Null(null)` and Ruby `assert_nil nil`.
  - `NotImplementedException` in C# property accessors and constructors is not reported.
  - Ruby `rescue => e; nil` and `x rescue nil` are not reported as swallowed.
  - Kotest `config(enabled = false)` and `ExpectSpec` leaves are not read.
  - `x.Should();` with no matcher counts as an assertion.
  - Ruby endless methods and C# expression-bodied properties get no mutants.
  - TRX and JUnit results without a `file` attribute still match by leaf name.
  - Java shares the substring placeholder check and the missing mock APIs.
- The new languages have no data-flow rules (`CP009`, `CP012`, `CP013`) and are not in the symbol index, so helpers in other files are credited by package scope as before 0.29.
- Packs add assertion names only; skip and focus vocabularies are still built in.
- PHP is not supported.
- Binary size: the default build is 28.9 MB (16.0 MB in 0.29, +81%); `--no-default-features` is 16.2 MB (+1%). The roadmap's 35% budget holds only without the new grammars; the C# grammar alone accounts for most of the growth.
- Regression bench: TP 105, FP 11, TN 87, FN 0. The 6 new false positives are tautological-assertion fixtures that also count as assertionless (`CP003`), as with D15–D19. There is no held-out corpus for the new languages yet.

## [0.29.0] - 2026-12-15

Scale II: a repository symbol index. Python, JavaScript/TypeScript, Java and Go imports are resolved to the files that define them, so a test is credited for an assertion made inside a helper only when its call resolves to that helper and the helper asserts. An unresolved import never grants credit: it is listed as an abstention, with the reason. `codeproof index` shows the index and `codeproof impact --base <REF>` selects the tests a change can reach.

### Added
- **Symbol index (`src/index/`):** per file, the functions it defines, its imports and its package, extracted from the tree-sitter tree already parsed for analysis and kept in the 0.28 cache.
  - **Python:** absolute and relative imports, `from pkg import sub` as a submodule, `src/`/`lib/` layouts, re-exports through `__init__.py` (up to four hops). `importlib.import_module` and `__import__` are dynamic.
  - **JavaScript/TypeScript:** relative ESM `import` and CommonJS `require`, including destructuring, `index` files and extension-less specifiers. Bare specifiers are external; `@/`, `~/` and `#` aliases are abstained on (tsconfig `paths` are not read).
  - **Java:** packages, single-type, static and on-demand imports, nested classes, and the other classes of a file's own package.
  - **Go:** the nearest `go.mod` module path; packages are directories, named by their package clause; dot imports bind every name.
- **Function summaries:** a definition asserts if it asserts directly (only test-support code: test files, test directories, or files importing a test framework other than Node's `assert`, `expect` or `should`) or calls a resolved definition that asserts. It does not assert only when every callee is resolved and does not assert; recursion and unresolved callees stay Unknown.
  - Callees are resolved as written: `h.check` only through a binding named `h`, `Checks.positive` through an imported class, `this.positive` within the class. A method call on a value (`thing.check`) is never resolved to a function that merely shares its name.
  - A name defined or bound more than once is Unknown: two imports of one name, an import plus a definition, parameter or local, a function sharing its name with a method, Java overloads.
- **Resolved helper crediting:** a test's call to a name bound by an import credits the assertion only if that binding resolves to an asserting definition. Java matches it as written (`Checks.positive`, or `positive` for a static import). A Python or JavaScript name imported from a repository module that is known not to assert, or bound twice in the test file, is no longer credited by a same-named helper elsewhere; a re-export bound twice is not followed.
- **`codeproof index [PATH] [--format terminal|json] [--jobs N]`:** per-language files, modules, definitions, imports (resolved, external, abstained), definitions that assert, do not, or are unknown, and every abstention with its file, line, import and reason (index report schema 1.0).
- **`codeproof impact [PATH] --base <REF> [--format terminal|json]`:** the test files a change since `REF` can reach: changed tests, tests importing a changed file transitively (JS/TS `export … from` re-exports included), tests in the same package scope (or Go directory), Python tests below a changed `conftest.py`, and tests of the same language that import, directly or transitively, a file with an abstained import. A changed Rust file, build file or configuration file selects every test. Selection is file-level.
- `CP-57` and `tests/v290_index_tests.rs`: 49 interprocedural fixtures (26 Python, 9 JavaScript, 6 Java, 8 Go: helpers two hops away, re-exports, same-named functions and methods in another module, shadowed and rebound names, dynamic imports, recursion), of which the 0.28 analyzer gets 23 wrong.

### Changed
- **Python CP012:** a discarded call to an imported asserting helper is an assertion, not an ignored return.
- **Go helpers record their callees,** so a helper that asserts through another helper is credited.
- **Go helper failures need a test receiver:** `t.Errorf`, `b.Fatal`, `s.T().FailNow` and the like count; `err.Error()` no longer makes a helper "asserting". testify and `panic` still count.
- The analysis cache rule-set version is now `2026-12-analysis-2`, so 0.28 entries are not reused.

### Fixed (adversarial debug pass)
An adversarial review of the first build reproduced these, each now a fixture:
- A production JavaScript module importing Node's `assert` for input validation was treated as a test helper, so a test that only called it was credited.
- Callees were recorded by their last name, so `thing.check(x)` inside a helper resolved to an asserting `check` in the helper's module (Python, JavaScript, Go).
- An asserting import won over a later redefinition, a local rebinding, a second import or a `try`/`except ImportError` fallback of the same name; a package re-export took the first of two bindings.
- Java credit was widened to bare method names of any bound class, so an unrelated `reader.read()` counted as an assertion.
- A top-level function and a method of the same name were merged; Java overloads likewise.
- A Go support package's `err.Error()` made its function "asserting".
- Summaries were settled by rescanning the whole graph per round: a 20,000-function call chain took 83 s; it now takes under a second.
- `impact` missed tests reached through `export … from`, through a parent `conftest.py`, or through an abstained import in a dependency.

### Performance
- On 20,000 generated files (cold, no cache, best of three) a scan takes 1.69 s on 4 workers against 1.27 s in 0.28 (+33%), and 4.87 s on one worker against 4.12 s (+18%). Import resolution runs on the workers; summaries settle with worklists. Most of the remaining cost is extracting symbols from JavaScript production files, which 0.28 did not parse.
- A warm re-scan reuses cached symbols but still rebuilds the index: 0.55 s against 0.34 s in 0.28. The roadmap's "~0 warm" target is not met.

### Corpus
- No finding changed in gson, ripgrep, cobra, flask, express or requests, checked finding by finding against 0.28. gson `SqlTypesGsonTest:54` (which delegates to an asserting `DefaultTypeAdaptersTest` method through a private overload of its own name) stays assertionless: overloads are Unknown. The corpus baseline is lowered for flask `ignored_production_return` (11 → 10), a drop that 0.28 already produced but the baseline (last written in 0.22) did not record.
- Index coverage: gson 1,148 imports resolved, 1,662 external, 20 abstained; flask 347 resolved, 7 abstained; express 142 resolved, 5 abstained; requests 3 abstained; cobra 2 Go modules.

### Deviations from the roadmap
- Rust is not indexed: `mod`/`use` resolution is left to a later release; Rust helper crediting is unchanged.
- `verify --diff` mutation is not yet scoped by the impact selection; `impact` reports the selection only. The diff-scoped mutation criterion (≤20% of mutants, ≥95% agreement) is therefore not met in this release.
- Summaries record asserts / does not assert / unknown only; returns-receiver, void, pure and throws are not computed.
- tsconfig `paths` are not read; such imports are abstained on.
- The corpus criterion is not met: no CP003 or CP012 count fell in gson, ripgrep or cobra. Resolution in this release removes credit at least as often as it grants it.

## [0.28.0] - 2026-12-15

Scale I: parallel, incremental, monorepo-native. Analysis runs on every core and replays unchanged files from a per-file cache, and neither changes a byte of the report. A monorepo root verifies its members, and `verify --affected` picks the members a change reaches. On 4 cores a cold scan of 100,000 generated files (1.04M lines) takes 5.8 s, against 18.5 s on one worker, and a re-scan after a one-file change takes 1.3 s.

### Added
- **Parallel analysis:** files are analysed on a bounded pool of scoped worker threads, one per core by default. `scan --jobs N` and `verify --jobs N` choose the count; `verify` uses the same count for mutation testing. Results are collected by file index, so the report is identical for every worker count.
- **Per-file analysis cache** in `~/.cache/codeproof/analysis` (`$CODEPROOF_CACHE_DIR`, `$XDG_CACHE_HOME`).
  - **Key:** a SHA-256 digest over the file's path, language and content, what it sees from its package's helpers (and, for TS/JS, the repository's helper exports), the CodeProof version, a rule-set version and a fingerprint of the running executable (its path, size, modification time, inode and the first and last mebibyte of its contents). Any rebuild therefore invalidates it.
  - **Integrity:** entries are written atomically and checked against their key and path on read, so a corrupted entry is a miss.
  - **Package index:** each file's contribution to the index is cached by its content.
  - **Retention:** only the three most recently used builds' directories are kept.
  - **Opting out:** `--no-cache` or `CODEPROOF_NO_CACHE=1` skips the cache.
- **Workspaces:** `[workspace] members = [...]` and `[workspace.depends_on]` in a root `codeproof.toml`.
  - `verify` at the root verifies each member with its own config and report, and aggregates the verdicts: FAIL if any member fails, INCONCLUSIVE if any is inconclusive, PASS otherwise. Output is terminal, Markdown or JSON (workspace report schema 1.0).
  - Members must be plain relative directories inside the workspace, spelled canonically.
  - Files outside every member make a passing workspace INCONCLUSIVE.
- **`verify --affected <REF>`:** verifies only the members with a modified, added, deleted, renamed (either side) or untracked file, plus every member that depends on one of them, transitively. The others are listed as skipped.
- **`bench --perf [--files N] [--jobs N]`:** generates a deterministic repository in all seven languages and times four scans:
  - a cold scan on one worker;
  - a cold scan on N workers;
  - a scan that fills the cache;
  - a warm re-scan after a one-file change.

  It reports the speed-up, throughput, cache hit rate and peak RSS, and exits 1 unless all four analyses are byte-identical. `--generate DIR` only writes the repository.

### Changed
- **Package helpers are kept once per package scope**, as the union over all its files, instead of once per file without that file. Every analyzer merges them into the file's own helpers, so the result is unchanged but the cost is linear.
- **Repository-wide return types and overridden Python methods are narrowed per file** to the identifiers the file contains: the only names it can ask about. On 20,000 generated files the single-worker scan fell from 7.9 s to 3.7 s and peak memory from 720 MiB to 78 MiB, with byte-identical output.

### CI
- The corpus job checks that every pinned repository's report is byte-identical in three runs: one worker without the cache, N workers filling a fresh cache, and N workers replaying it.
- The corpus job runs `bench --perf --files 10000`.

### Fixed (adversarial debug pass)
- **Per-file narrowing split some identifiers**, so a file lost names 0.27.0 gave it. Rust raw identifiers (`r#match`) and names with Unicode connector punctuation or combining marks (`re‿set`) were cut into pieces, which added findings and could turn exit 0 into exit 1. The narrowing now keeps every way such a name can be spelled.
- **`--affected` silently skipped members spelled `libs/./core` or `libs//core`.** `Path::components` hides those spellings, so validation accepted them, but git paths never start with them, so the member could never be affected and the workspace passed. Members must now be spelled canonically.
- **Unverified files no longer let a workspace pass.**
  - Source files outside every member now make a passing workspace INCONCLUSIVE.
  - With `--affected`, so do changed source files outside every member and a changed root `codeproof.toml`.
  - The report lists them (`unowned_files`, `unowned`).
  - Previously, adding `[workspace]` to the config could turn a FAIL into a PASS.
- **A worker thread that cannot start no longer crashes the process.**
  - Under an address-space limit (`ulimit -v`), the worker count is capped so stacks take at most a quarter of the limit.
  - A worker that still fails to start only lowers the parallelism.
  - Previously the default one-worker-per-core pool aborted with exit 101 where 0.27.0 worked.
- **Cache hardening:**
  - A symlinked cache directory is used but never pruned through.
  - Only regular files of at most 64 MiB are read as entries, so a FIFO planted in the cache no longer hangs the scan.
  - The build fingerprint also hashes the first and last mebibyte of the executable, so rebuilt binaries with normalized timestamps cannot share a fingerprint.
- **`bench --perf --files 0`** now fails with a clear message instead of a bare "No such file or directory".
- **The cache fingerprint no longer hashes the whole executable.** It is now built from file metadata plus the two samples above. Hashing the whole executable cost 2.7 s per invocation of a debug build and pushed the macOS CI test suite past `verify`'s 180-second baseline limit.

### Security notes
- **Cache entries carry no MAC.** Code running as the user can rewrite them, and a rewritten entry is replayed. That includes a test suite run by `verify` in local execution mode, which could forge the result for a later workspace member or a later run.
  - A local key would not help, because that code can read it as well.
  - For gates that run untrusted tests, use `--no-cache`, a fresh `CODEPROOF_CACHE_DIR` per job, or container execution. See `docs/THREAT_MODEL.md`.

### Compatibility
- Every corpus report is byte-identical to 0.27.0's. Bench results are unchanged.
- `CodeProofConfig` gains a `workspace` field.

## [0.27.0] - 2026-12-15

One assertion model. Every assertion API in every language is read into one check, and one rule decides whether it can fail (audit findings A5, A6, A8). Of the 36 assertion fixtures added to the regression bench, the previous release got 21 wrong: it missed 21 of the 22 defects.

### Added
- **`dataflow::assertion`:** reads an assertion into a `Check` (`Equal`, `NotEqual`, `Truthy`, `Falsy`):
  - pytest `assert`, unittest `assert*` and numpy/pandas `assert_*_equal`;
  - node `assert.*`, Jest/Vitest `expect` matchers (with `.not`), Chai `expect`/`assert`, AVA `t.*`;
  - Rust `assert!`/`assert_eq!`/`assert_ne!`, `debug_` and `prop_` forms, with format arguments;
  - JUnit with a message first (JUnit 4) or last (JUnit 5) and a delta, AssertJ and Truth chains (after `.as(...)`), Hamcrest `assertThat(x, is(...))`;
  - testify `Equal`/`EqualValues`/`Exactly`/`Same`/`NotEqual`/`True`/`False`.
  
  `truth()` folds constants: literals, `not`/`!`, parentheses, `x == x`, `x is x`, `x === x`, and `and`/`or` of those.
- **One CP004 rule for every language:** a pure operand compared with itself, a constant-true or constant-false condition, or distinct literals compared as unequal. A call compared with itself (`f() == f()`) stays a repeatability check. The analyzers' and data-flow passes' separate tautology checks are replaced by it.

### Fixed
- **A5:** an asserting helper is no longer credited through a binding to another library. `ReactDOM.render(...)` (a package import) and `subprocess.run(...)` (a standard-library module) no longer count as calls to a same-named helper. Same-file helpers and helpers reached through `self`/`this` or a relative module stay credited.
- **A6:** Python `assert not False`, `assert not None` and `assert (x == x)` are CP004. `not` and conditional expressions propagate local values in the data-flow pass, so `assert (1 if True else 0)` is CP009.
- **A8:** `self.assertEqual(x, x)`, `assert.strictEqual(x, x)`, `expect(x).to.equal(x)`, `assert!(x == x)`, `assertEquals("same", x, x)`, `assertThat(x).isEqualTo(x)`, `assert x is x` and `assert.False(t, false)` are CP004, like their already-detected spellings.
- **Python standard library:** the module list used to tell production calls from library calls grows from 18 to 51 modules (`subprocess`, `shutil`, `logging`, `gc`, ...). Generic names a project's own package could share (`types`, `string`, `queue`, `http`, ...) are left out.

### Fixed (adversarial debug pass)
- A long or deeply nested assertion (a 150,000-character `!` chain) no longer takes quadratic time: the model reads at most 4,096 characters and folds at most 64 levels deep; anything longer is left to the other rules.
- An asserting helper reached through a receiver that happens to share a standard-library or library name (`queue.assert_drained()`, a Go `queue` harness) is credited again. A binding is refused only when the file actually imports it from a library: `import subprocess as sp`, `from subprocess import run`, `import { render } from '@testing-library/react'`.
- Path-alias and test-support imports (`@/test/helpers`, `~/utils`, `#helpers`, `test-utils`, `../helpers`) are the project's own, not a package.
- Literals are compared by value: `assert 1 != 1.0`, `assert "a" != 'a'`, `assert_ne!(1e3, 1000.0)` and `assert.notEqual(1, '1')` are not tautologies. `NaN` and infinities are never folded. Fresh objects (`[]`, `{}`, `new Foo()`, `i++`) are never the same operand, so `assert [] is []` and `expect({}).toBe({})` are not CP004.
- JUnit argument pairing: a message is recognised in first or last position and a numeric delta in third, so `assertEquals(s, s, decode(encode(s)))` and `assertEquals(1.0, EPS, EPS, "m")` are not CP004 while `assertEquals(x, x, 0.1, "msg")` is.
- `expect(p).resolves.toBe(p)` and AssertJ `extracting(...)` chains compare a derived value and are not CP004. Rust lifetimes (`&'static str`) no longer confuse the string scanner, and testify `Equalf`-style variants are read.
- Python `assert (x == 1, "msg")` (a non-empty tuple, always true) is CP004. AVA/tap `t.is`/`t.deepEqual` and Chai property assertions (`expect(x).to.be.true`) count as assertions.

### Known limitations
- `x == x` and `x != x` are read as the same operand even though `NaN != NaN`; a test that relies on the NaN idiom is reported as CP004 by design.
- Not yet read: Go suite-style `s.Equal(x, x)`, Chai `x.should.equal(x)`, `assertTrue(Boolean.TRUE)`, destructured `require`, and string literals that contain a parenthesis in a repeated call.

### Bench ground truth
- The regression suite grows from 108 to 144 cases: 22 defective (A01–A22) and 14 clean (B01–B14) fixtures, at least four tautological spellings per family. It reports TP 77, FP 5 (unchanged), TN 67 and FN 0. CP004 is at n=26 and CP003 at n=19. The dev suite is unchanged.

### Corpus
- flask `ignored_production_return` 11 → 10. The removed finding is `gc.disable()` in `test_app_freed_on_zero_refcount`, a standard-library call that was taken for production code. No other count moved.

## [0.26.0] - 2026-12-15

Test declarations everywhere. Every mainstream way of declaring, parameterising, focusing and skipping a test is read as a test, so CP003 can no longer be bypassed by syntax (audit findings A4, A7, A9, A10, A11). Of the 48 test-declaration fixtures added to the regression bench, the previous release got 30 wrong: it missed 24 of the 25 defects and flagged 6 of the 23 clean controls.

### Added
- **One test-declaration model** (`analyzer::decl`, `model::TestKind`): a test is `normal`, `parameterised`, `focused`, `skipped` or `todo`. The analyzers and the data-flow pass read the same declarations. `TestCase` gains `kind`, serialised only when it is not `normal`.
- **JS/TS:** `test.each`/`it.each` (array and tagged-template tables, combined with `.only`, `.skip`, `.concurrent`), `.concurrent`, `.failing`, `.todo`, `fit`, `fdescribe`, `xtest`. The body is the first function argument after the name (or a same-file function passed by name), so a Vitest options object (`test(name, { timeout }, fn)`) or a Jest timeout is never taken for it. `.mts` and `.cts` are TypeScript, and TypeScript's `./a.js` → `a.ts` import convention resolves.
- **Java:** test annotations are matched by simple name: `@Test` under any package, `@ParameterizedTest`, `@RepeatedTest`, `@TestFactory`, `@TestTemplate`, jqwik `@Property`. TestNG `@Test(enabled = false)` is a skipped test.
- **Rust:** `#[rstest]`, `#[test_case(...)]` (an `=> expected` result is the oracle), `#[quickcheck]` (a `bool` result is the oracle), `#[wasm_bindgen_test]`, any `path::test` with arguments, and the items of `proptest! { ... }` and `quickcheck! { ... }`. `#[cfg_attr(cond, ignore)]` is a skipped test.
- **Go:** assertions follow the test's own `*testing.T`/`testing.TB` names, including subtest closures (`tt.Errorf`, `st.Fatal`), and methods on objects from `assert.New(t)`/`require.New(t)`. The constructors themselves no longer count as assertions.
- **CP016 `focused_test`** (High): `.only`, `fit`, `fdescribe`, `describe.only`. Every test in the file outside the focus is treated as skipped for traceability.
- **CP017 `unawaited_assertion`** (Medium): `expect(p).resolves`/`.rejects` that is neither awaited nor returned (nor an arrow function's expression body). It does not count as an assertion, and the test is not also reported as CP003.

### Changed
- **Tests inside `describe.skip`/`xdescribe` are skipped** and no longer reported as assertionless.
- **JS literal-truth assertions are read on the syntax tree:** only `assert(true)`, `assert.ok(true)` and `assert.isTrue(true)` are tautological, so `assert(true === isValid(x))` is a real check (A9).
- **A `.each` table's row values are not mocha's `done`:** passing a row value on is no longer counted as handing off a completion callback.
- **Exact test names match first** (A10). A `tests` entry equal to a test's name, or to `file::name`, maps that test before the entry is read as a path or glob, so names containing `.`, `/` or `*` map. `discover` now writes `file::name` references. `matcher::qualified_name` is new.

### Fixed (adversarial debug pass)
- **A `test` or `it` bound inside a helper no longer hides the file's tests.** Only a top-level function, or a name imported from a relative module, shadows a declaration root. A binding in an enclosing function shadows only within that function. The analyzer and the data-flow pass now read the same bindings.
- **Only the test's own arrow function waits for its body.** `xs.forEach((x) => expect(p).resolves…)` and `setTimeout(() => expect(p).resolves…)` are CP017.
- **More spellings declare tests:**
  - mocha `context`/`specify`/`suite`, and their `x`/`f` forms;
  - Playwright `test.describe(...)` with `.only`/`.skip`/`.serial`/`.parallel`, and `test.fixme` (skipped);
  - Vitest `test.skipIf(c)`/`test.runIf(c)` (they may run) and `test.for(table)`.
- **`fit(data)` is not a focused test.** A prefixed root (`fit`, `xit`, `fdescribe`), and any suite, declares something only with a function to run. A first argument that is an array, object or number is not a test name.
- **Tests inside `describe.skip`/`xdescribe` get no data-flow findings.**
- **Go `require.New(t).Equal(...)`** counts as an assertion again, and its tautologies are caught.
- **Escaped test names round-trip.** `"adds \"small\" numbers"` is the name `adds "small" numbers`, as the runner reports it.
- **`#[ignore]` inside `proptest! { }`** is a skipped test (CP002).
- **TestNG `enabled` is read outside string literals.** A description mentioning `enabled=false` disables nothing, and `enabled = Boolean.FALSE` does.
- **A test body passed by name** (`it("x", checkAdd)`, also after an options object) is the same-file function of that name.

### Bench ground truth
- The regression suite grows from 60 to 108 cases: 25 defective (T01–T25) and 23 clean (U01–U23) test-declaration fixtures. It now reports TP 55, FP 5 (the same five co-occurring CP003 detections as before), TN 53 and FN 0. CP003 is at n=17, CP016 at n=4 and CP017 at n=2. The dev suite is unchanged.

### Corpus
- No count moved on the six pinned repositories. None of them uses the newly recognised forms (express uses plain `it`, gson plain `@Test`, ripgrep plain `#[test]`), so the expected rise in test counts did not happen.

## [0.25.0] - 2026-12-15

Hostile inputs, hermetic execution, safe outputs. Repository content can no longer abort, hang, escape or inject into CodeProof. Before this release, a single 24 KB file of nested parentheses killed the process (exit 134).

### Changed (breaking)
- **Too-deeply-nested files are not analysed.** A file whose syntax tree is deeper than 8,000 levels is reported as unanalysed instead of walked. The depth comes from nested brackets, indentation or operator chains such as `not not … x` or `1+1+…`, and is measured on the parsed tree without recursion, so brackets in a comment cannot trigger it. `verify` adds an INCONCLUSIVE gate per such file. `scan` lists it, exits `3` when nothing blocks, and emits an error-level `CP100` SARIF result. The API `scan` method and the MCP `scan_integrity` tool return an `unanalyzed` list. `FileAnalysis` and `ScanResult` gain `unanalyzed`, and `parse_guarded`, `tree_depth` and `MAX_TREE_DEPTH` are new. Every command (the whole CLI, and each HTTP API connection) runs on a 256 MB stack, so admissible depths cannot overflow it.
- **Symlinks are never followed** by source discovery. A file whose canonical path leaves the project root is skipped, so a link such as `key.py -> ~/.ssh/id_rsa` is no longer read and quoted in findings.
- **`scan --fail-on <critical|high|medium|low|none>`** (default `high`, the previous behaviour) sets the lowest blocking severity.
- **SARIF** locations carry `uriBaseId: "%SRCROOT%"`, are relative to the git top level (a project in a subdirectory gets its prefix), and are percent-encoded. `originalUriBaseIds` describes the base. `render_sarif_findings_at`, `repo_prefix` and `encode_uri_path` are new.
- **The GitHub Action** maps a scan exit `3` to INCONCLUSIVE. With the default `fail-on: fail`, an INCONCLUSIVE scan fails the job, because the unanalysed file's findings are unknown. The action also adds a `warnings` output and annotates a scan PASS that still carries non-blocking findings.
- **`codeproof.toml` must be a regular file.** A symlinked repository config is refused. A config parse error names the line but no longer quotes the source. Project names and requirement ids and titles have control characters escaped when loaded.

### Fixed
- **Test commands:** the whole process group is killed after the command exits, not only on timeout, so a background child (`cmd &`) can neither outlive the run nor keep writing. Output readers wait only until the deadline (plus 2 s). A pipe held open past it (for example by a `setsid` descendant) is a timeout, never a pass.
- **Mutation sandboxes:** mutants are written only to regular files whose canonical path lies in the workspace, opened with `O_NOFOLLOW`. Relative symlinks copied into a sandbox are re-validated against the sandbox root.
- **Terminal output:** control characters (C0, C1, DEL) and bidirectional overrides from repository content are shown as visible `\u{..}` escapes whatever the colour policy. `--color never` used to strip only CSI sequences, so OSC 8 links, title changes and clipboard writes reached the terminal. Finding messages, snippets and paths are sanitised at the source too.
- **SQLite contracts** drain stdout and stderr while the query runs, capped at 16 MiB. A result larger than the pipe buffer used to deadlock and be reported as a timeout.
- **HTTP API:** each request has an absolute 30 s deadline, however slowly the client trickles bytes (the old per-read timeout let a slow client hold the server indefinitely). Connections are served concurrently (at most 32, then 503), so `/v1/version` answers while a slow client waits.
- **Isolated mode** mounts the repository's `.git` read-only in the container. docs/THREAT_MODEL.md section 6 documents the residual risks.

### Fixed (found by the pre-release debug pass)
- Operator chains with no brackets (`not not … x`, `1+1+…` of 30,000 terms, `!!!!x`, `a?b:a?b:…`) overflowed the stack in `verify`, `discover`, `mutate` and the HTTP API, which a single request could kill. Depth is now measured on the parse tree, and metrics, discovery and mutant generation run on the analysis stack.
- A line of 2,001 `(` in a comment made a file "unanalysed", hiding its findings while the action passed. The text-level bracket count is gone, and an INCONCLUSIVE scan fails the action by default.
- A `codeproof.toml` symlinked to `/proc/self/environ` or a host file leaked its first line through the TOML parse error.
- `scan --diff` dropped findings in files whose names contain control characters, because paths were rewritten when sanitised. Paths stay raw in the data and are escaped only when rendered.
- Control sequences reached the terminal through the top-level error message, `check-proof`'s project name, the `gate` decision and requirement titles (including SGR such as "conceal"). Newlines in requirement titles could forge GitHub workflow commands (`::error`).
- A file name could forge headings or raw HTML in the scan Markdown that the action posts as the PR comment.
- The action wrote a malformed `warnings` output on every clean scan (`grep -c` exits 1 on zero matches).
- On macOS a background child (`cmd &`) outlived the run and held its output open: `kill(-pgid)` fails with EPERM there once the group leader has exited. The remaining group members are now listed and killed one by one (found by CI on macOS).

## [0.24.0] - 2026-12-14

Statistics are estimates, never proof. Every statistical and judgment path now enforces a minimum sample, a non-degenerate interval and coverage, and the bench measures itself honestly. This closes audit findings G4, G5, G6, G9, O4, O5 and O9 ([docs/AUDIT_0.22.md](docs/AUDIT_0.22.md)).

### Changed (breaking)
- **`eval compare`** is INCONCLUSIVE when either predictions file leaves a dataset item uncovered. Before, missing baseline predictions counted as baseline failures and flattered the candidate. It is also INCONCLUSIVE below `--min-samples` (default 30) paired items. Below `--min-discordant` (default 10) discordant pairs the difference gets an exact conservative interval (`exact-paired-clopper-pearson`) instead of the paired bootstrap, which returns a zero-width interval when the models agree everywhere. Identical predictions on a small set no longer PASS any tolerance; on 400 items they pass ±0.02 but not ±0.01.
- **`eval judge`**: calibration can PASS only with at least `--min-calibration-n` (default 30) judge-plus-human-majority items, and only if the human labels include both outcomes. Repeated labels from the same reviewer on the same item count once; a reviewer giving one item two different labels is an error. `judge.<name>.verdicts` carries `pass_rate` as a Wilson `Estimate`.
- **`monitor`** compares any two rate estimates, whatever their method, through the standard errors their intervals imply (`interval-se-difference`). 0.22.1 could only call such pairs INCONCLUSIVE. An estimate with a defect on either side is INCONCLUSIVE. New `--look k` for repeated monitoring: run k spends α·6/(π²k²), so the series keeps its overall error rate.
- **Formal imports** flag possibly vacuous proofs as INCONCLUSIVE: Kani harnesses with an UNREACHABLE assertion, an UNSATISFIABLE cover or an unsatisfied cover summary; Dafny `contradictory assumptions` warnings; TLC runs with at most one distinct state, or with no state count.
- **Confidence levels are never clamped.** `z_for_confidence` and the interval functions return NaN outside (0, 1), and the estimate is then rejected as malformed. Before, `--confidence 1.0` silently became 0.999999 (and NaN bounds from `wilson_interval` became [0, 1]).
- **`Estimate::defects`** rejects zero-width intervals and non-finite point estimates.
- **Release policies**: a rule with `metric` but neither `min` nor `max` is a validation error. It compared nothing.
- **Bench**: scored per (case, rule). A rule firing on a defective case that expects a different rule is a false positive for the rule that fired (`wrong_rule_detections`, `kind: "wrong_rule"` in `misclassified`). Undefined ratios are `null` in JSON and `n/a` in text, never 100%. The headline percentages are withheld (`headline_suppressed`) when any rule has 1 to 4 cases. `bench` exits 1 on an empty corpus or a one-sided held-out corpus. The published numbers on the authors' fixtures drop: regression precision 85.7% (5 wrong-rule detections), dev 71.9% (16); recall stays 100%.
- **`scripts/corpus.sh`** also fails on per-rule drops beyond 10% and 2 findings, on drops in files or tests beyond 2%, and on a baseline repository with no result (or a result with no baseline).
- Library: `CompareOptions` gains `min_samples` and `min_discordant`; `JudgeConfig` gains `min_calibration_n` and `confidence`; `MonitorOptions` gains `look`; bench ratio fields become `Option<f64>` and CI fields `Option<ConfidenceInterval>`; `BenchReport` gains `wrong_rule_detections` and `headline_suppressed`.

### Added
- `stats`: `ln_gamma`, `regularized_incomplete_beta`, `beta_quantile`, `clopper_pearson_bounds`, `clopper_pearson_interval`, `paired_difference_exact_interval` and `sequential_confidence`.
- A lint test: outside the formal importer, the word "proven" appears in the source only negated.

### Fixed (found by the pre-release debug pass)
- A judge calibrated on 2 items could still satisfy a policy's `min_agreement`: run without `--min-agreement`, the verdicts check carried κ and the policy read it. κ now appears on the verdicts check only when the calibration has enough items and both outcomes, and the policy also requires `n_calibration` of at least the rule's `min_n` (default 30), whatever the report says.
- "Both labels present" counted any second string ("unclear", or "Pass" next to "pass"). Judge and human labels and reviewer names are now compared trimmed and case-folded, and each outcome (the pass label and any other) needs at least a tenth of the minimum, and at least one, of the calibration items.
- Reviewer dedup was bypassed by name variants ("Alice" vs "alice") and by repeated unnamed labels. Both now count once.
- `eval compare` passed when every prediction on either side was an error or an id-only line. A line with neither an output nor an error now counts as missing, and fewer than `--min-samples` items answered without error by both models is INCONCLUSIVE.
- `monitor` computed a PASS from the estimate of a check that was itself INCONCLUSIVE (a runner that did not finish, a judge below threshold). Such drift checks are now INCONCLUSIVE.
- Kani: an UNREACHABLE cover, an unreachable assertion with a custom message, or a cover summary followed by `(N unreachable)` was still imported as proven. The property class now comes from the `Check N: <harness>.<class>.K` line.
- TLC counts with thousands separators (`4,219 states generated`) were misread, so a 1,000-state check looked vacuous.
- `eval sample-size --confidence 1.0` printed 1. Invalid confidence levels are now refused when the eval and monitor commands parse their arguments, and `required_sample_size` returns `usize::MAX` for them.
- A policy bound of `min = nan` satisfied every estimate. Non-finite `min`, `max` and `min_agreement` are validation errors.
- `scripts/corpus.sh` missed a detector dying when every per-repository count was 2 or less. It now also fails when a count falls to zero, and it compares corpus-wide totals.

### Verification
- 56 new tests (CP-52). They cover each roadmap repro (G4, G5, G6, G9, O4, O5) and include 21 statistical property tests: positive width for 0 < k < n, Clopper–Pearson reference values, incomplete-beta inversion, and antisymmetry of the exact paired interval. Coverage simulations show 95% Wilson and paired-bootstrap intervals within ±2 points of nominal over 10,000 runs each, and the Clopper–Pearson and exact paired intervals at or above nominal.

## [0.23.0] - 2026-12-14

Bound evidence. What the gate, `check-proof`, `compare` and `remediation` trust is now tied to content by digest and, where it matters, by signature. See [docs/EVIDENCE_INTEGRITY.md](docs/EVIDENCE_INTEGRITY.md). This closes audit findings G1, G2, G7, O2, O3 and S7 ([docs/AUDIT_0.22.md](docs/AUDIT_0.22.md)).

### Added
- **Signed evidence**: `codeproof seal <report> [--sign-key <key>]` seals an acceptance report (a digest of its content) and optionally signs the seal. `gate --evidence-key <pub>` checks every report's seal (a verification report's `proof_hash` and `verify --sign-key` signature) against that key. Each report is graded `signed`, `sealed`, `unverified` or `broken`; the grades are recorded in the decision's new `evidence` list and printed by the gate. A policy with `require_signed_evidence = true` blocks unless every report is `signed`. The JSON API's `gate` method takes `evidence_key` and `repo_root`.
- **`check-proof` covers every input file**: reports record `manifest.input_tree_digest`, taken before the tests run, over every non-ignored file under the root: test data, fixtures and build configuration that the source tree hash never covered. `check-proof` prints it as "Input Tree Fresh" next to "Source Tree Fresh (scanned source files only)" and exits 1 when it is stale. Older reports show "UNKNOWN" and are not failed for it.
- `docs/EVIDENCE_INTEGRITY.md`: what each digest and signature covers, and what it does not.

### Changed (breaking)
- **Approvals v2**: `codeproof approve` signs the policy digest, the content of every protected file the change touches (or `deleted`), the approver's name and an expiry (`--valid-for`, default 168 hours). The gate recomputes the content from the work tree. An approval no longer covers later edits to the same paths, its `approved_by` cannot be renamed, and it lapses. Version 1 approvals bind path names only and are refused unless the policy sets `[protect] accept_v1_approvals = true`; re-approve to migrate.
- **Unknown `codeproof.toml` keys are an error** (they warned in 0.22.1). A misspelt key silently disabled the setting it meant.
- **`remediation`** requires the fresh decision to check protection at least as strictly as the original (`changed_paths_checked`, `policy_digest_pinned`; inconclusive when neither did) and to have judged new evidence: a different subject version or digest, or different evidence bytes. Re-gating the same evidence without the protected-path check no longer counts as a fix.
- **`compare`** iterates every baseline requirement. Requirements missing from the current report (`removed_requirements`), a worse overall verdict (`verdict_downgrade`) and a changed `codeproof.toml` (`config_changed`) are regressions. Deleting a failing requirement no longer reads "NO REGRESSIONS".
- Library: `AcceptanceReport` gains `seal`; `Approval` gains `version` and `expires_at`; `GateOptions` gains `repo_root` and `evidence`; `Decision` gains `evidence`; `ReportDiff` gains the three fields above; `ArtifactManifest` gains `input_tree_digest`; `ProofCheckResult` gains `inputs_fresh`. Older JSON still deserialises.

### Fixed (found by the pre-release debug pass)
- A protected file whose name contains `\` was hashed as the (absent) path with `/`, so its content was never bound; approvals now hash the exact path git reports, and paths that leave the repository are refused.
- A protected submodule was bound by a constant; it is now bound by its checked-out commit, and any other changed directory is an error.
- With `--repo` pointing at a subdirectory, the gate and `approve` missed untracked protected files and policy edits outside it. Both now work from the work-tree top level.
- A sealed report holding floats such as `5.3282475796293524e-09` read as `broken` because JSON floats did not round-trip; serde_json now parses them exactly (`float_roundtrip`).
- `check-proof` missed changes to tracked files that a `.gitignore` or `.ignore` pattern matches; the input digest now also covers every file git lists. Nested `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache` and `.hypothesis` directories are excluded, so a first `verify` on a Python project no longer leaves the inputs stale.
- Evidence digests are taken over canonical JSON, so re-indenting a report no longer counts as new evidence for `remediation`. Decisions record where changed paths came from (`diff:<base>` or `list`); a fix gated on a supplied list fails `remediation` when the original computed the diff, and is inconclusive otherwise.
- The HTTP API confines `repo_root` and `evidence_key` to `--root`.
- `compare` no longer panics on a non-ASCII tree hash.

### Verification
- 17 new tests (CP-51), including a property test (every single-byte change to any input file changes `input_tree_digest`) and a field-by-field mutation of a signed approval (every mutated field blocks).
- Mutation check of the new logic: 18 of 19 mutants caught. The survivor renames the `deleted` marker to another constant that no content digest can equal (equivalent).
- `verify --skip-tests` on a synthetic 100,000-file tree: 0.65 s on 4 cores, input digest included.

### Notes
- An output file written into the tree and not ignored (for example `mutate -o out.json` at the root) is an input to the next run: it makes `check-proof` report stale inputs and misses the mutant cache. Write outputs under `.codeproof/`, outside the tree, or add them to `.gitignore`.
- `.gitignore` applies inside a git work tree, as for the mutation sandbox.

## [0.22.1] - 2026-12-14

A fail-closed patch. The 0.22 audit ([docs/AUDIT_0.22.md](docs/AUDIT_0.22.md)) found paths that passed or accepted silently. Each one below now blocks, reports inconclusive, or errors. No new features.

### Fixed (security)
- **Gate protected paths with non-ASCII names**: git quoted such paths (`"policy/ov\303\251rride.toml"`), so they never matched `[protect]` globs and the gate accepted the change. Git now runs with `core.quotePath=false`, and the gate reads NUL-separated output. A path that still arrives quoted is an error, never a pass.
- **Tampered verification reports**: the gate, `evidence` and `export intelos` now recompute a verification report's `proof_hash`. A report whose seal is missing or does not match its content passes no check: each check becomes inconclusive with an `integrity:` reason.
- **Stored verdicts**: an acceptance report's `verdict` is recomputed from its checks when it is loaded. A report that says "pass" over a failing check is a failure.
- **Agent argument scopes**: `prefixes = ["/workspace"]` no longer admits `/workspace-other` or `/workspacefoo`. A prefix must match whole path components.

### Fixed (wrong verdicts)
- **`--diff` on a project in a subdirectory** of the git repository dropped every finding and passed. Diff paths are now relative to the project root. C-quoted file names in the diff are unquoted, so changed files with non-ASCII names are no longer dropped from scope.
- **Java production classes named like test suffixes** (`Credit.java`, `Audit.java`, `Limit.java`, `Latest.java`) were treated as tests, which switched off secret and placeholder detection for them. Test classes are now recognised by the JUnit convention on the class name: `*Test`, `*Tests`, `*IT`, `*TestCase`, `Test*`.
- **Rust `cfg` attributes** are parsed. `#[cfg(not(test))]` and `#[cfg(feature = "latest")]` code is production code again; `#[cfg(test)]` and `#[cfg(all(test, ...))]` remain test code. The analyzer, data flow, `discover`, metrics and mutation now share one helper.
- **Mutant cache**: the key now covers every file copied into the mutation sandbox (test drivers, fixtures, golden data), not only scanned source files. Changing a test oracle no longer replays earlier kills.

### Fixed (statistics are not proof)
- **Judge calibration**: when every calibration item carries one label, Cohen's κ is 0/0. It was reported as 1.0 and passed; it is now undefined and the calibration is inconclusive.
- **`monitor`**: estimates that cannot be compared (for example `wilson` against `clustered-bootstrap+wilson`) are inconclusive instead of falling through to "no drift". A check that neither passes nor carries a comparable estimate is inconclusive.

### Fixed (found by the post-release debug pass)
- A tampered report no longer turns a failing check into an inconclusive one: tampering demotes only passing and informational checks, so a BLOCK stays a BLOCK. The integrity reason no longer prints the expected hash.
- `--diff` ignores `diff.mnemonicPrefix` and `diff.noprefix` from any git config scope.
- The gate lists untracked files relative to the repository (`--full-name`), so an untracked protected file is seen when `--repo` is a subdirectory. An unprotected file whose name starts with `"` is no longer an error.
- Java files under `src/main/` are never classified as tests by name (`ABTest.java`, `JIT.java`).
- Argument scopes accept only `/` or `\` as a boundary after the prefix.

### Known gaps (scheduled)
- `proof_hash` is an unkeyed digest: anyone who edits a report can recompute it. Signed evidence (`gate --evidence-key`, `require_signed_evidence`) is 0.23.0.
- `monitor` skips informational checks that carry measurements but no estimate, and judge calibration has no minimum sample size. Both are 0.24.0.

### Changed
- **Release policies** reject unknown keys in `[policy]`, `[protect]` and at the top level. Previously a typo (`on_inconclusiv`, `[protect] path`, `subject`) silently fell back to the permissive default. The error names the valid keys.
- **`codeproof.toml`**: unknown keys print a warning, and `doctor` reports them as an error (`config::unknown_keys` lists them). In 0.23 they become a hard error.
- Help and README list rules `CP001`–`CP015`. `bench --suite heldout` prints a scope note for an external corpus.

## [0.22.0] - 2026-12-14

This release covers conditions and completion: a skip that only applies in some environments, a comparison that evaluates a call twice, and a mocha test that hands its `done` callback to the code under test. Between them they remove almost every remaining assertionless-test finding in express.

### Changed (false positives)
- **Conditional skips (CP002)**: a skip that applies only under a condition guards an environment the test cannot run in. The test runs everywhere else, so it is no longer a skipped test. This covers:
  - `@pytest.mark.skipif(...)`, `@unittest.skipIf(...)` and `@unittest.skipUnless(...)`;
  - a Go `t.Skip` inside an `if`, `switch` or `select` (`if runtime.GOOS == "windows" { t.Skip(...) }`);
  - JUnit's conditional annotations (`@DisabledOnOs`, `@DisabledIf...`).

  `@pytest.mark.skip`, `@unittest.skip`, a top-level `t.Skip`, `@Disabled` and `@Ignore` are still reported.
- **Comparing a call with itself (CP004)**: `assert list(keys) == list(keys)`, `assert_eq!(f(), f())` and `expect(f()).toBe(f())` evaluate the call twice. They check that the result is repeatable (a view rather than a one-shot iterator, a deterministic function), which can fail, so they are no longer tautological. Comparing a name with itself (`assert k == k`) still is. This applies to Python, Rust, JavaScript/TypeScript, Java and Go.
- **Completion handoffs (CP003)**: a mocha test that passes its `done` callback to the code under test fails if that code reports an error through the callback or never calls it. That counts as an assertion. Examples are `route.dispatch(req, {}, done)`, `{ end: done }`, `server.close(done)` and `app.on('foo', done)`. Calling `done()` directly, or passing it to a timer (`setTimeout(done, 1)`), asserts nothing.
- Corpus:
  - express: CP003 11 → 1.
  - requests: CP002 7 → 1, CP004 3 → 0.
  - cobra: CP002 1 → 0.
  - Compared finding by finding with 0.21.0: 22 findings removed, 3 added.
  - The 3 added are requests' Windows-registry tests (`test_should_bypass_proxies_win_registry*`, CP008 excessive mocking 1 → 4). They were reported as skipped because of `@pytest.mark.skipif(os.name != "nt")`. Now that they count as live tests, they are analysed like any other: each patches two `winreg` functions and asserts once, which meets the excessive-mocking threshold. `corpus/baseline.json` records this rise.
  - The regression (30/30) and dev (41/39) benches are unchanged.

### Added
- Requirement CP-49 and `tests/v220_conditions_and_completion_tests.rs`.

### Known limitations
- A call compared with itself is accepted whatever the call is, including a pure function of constants (`assert len("ab") == len("ab")`).
- A completion handoff is recognised by the callback's name (the test function's first parameter), not by what the receiving code does with it.
- JavaScript conditional skips (`(cond ? it : it.skip)(...)`) are not yet distinguished from unconditional ones.

## [0.21.0] - 2026-12-14

This release recognises intent that the code states: why a handler is empty, why a default does nothing, and which locals a callback sets. Together these rules removed all but two of the swallowed-error findings on the corpus and every placeholder finding.

### Changed (false positives)
- **Explained empty handlers (CP005)**: these empty handlers are no longer reported as swallowed errors:
  - An empty `catch`, `except` or `if err != nil` block whose comment explains it (`// Fall back to parse as a double below.`, `# Keep the value as a string if loading failed.`). A comment that marks work left to do (`TODO`, `FIXME`, `XXX`, `HACK`, a placeholder phrase) explains nothing, so that block is still reported.
  - **Java**: a caught exception held in a variable named `ignored`, `ignore`, `expected`, `unused` or `_`.
  - **Python**: an `except` that catches only `ImportError`, `ModuleNotFoundError`, `StopIteration` or `StopAsyncIteration`. These mark an optional dependency or the end of an iterator. A tuple that also names another exception (`(ImportError, AttributeError)`) is still reported.
- **Deliberate defaults (CP001)**: these are no longer placeholders:
  - **Rust**: an empty method in an `impl Trait for Type` block, where the trait fixes the signature (`fn flush(&self) {}` on a logger that never buffers).
  - **Python**: a protocol method (`__enter__`, `__init__`) that only passes.
  - **Python**: a no-op whose docstring says so ("does nothing", "no-op", "for overriding", "subclasses").
  - **Python**: a refusal with an explanation, such as `raise NotImplementedError("Cookie headers should be added with add_unredirected_header()")`. This is the Python counterpart of the Java rule in 0.19.0.
  - A bare stub, a docstring that only describes the function ("Charge the card."), a placeholder message and a bare `raise NotImplementedError` are still reported.
- **Rust escaping locals (CP009)**: a local borrowed `&mut`, or assigned inside a closure (`captures_iter(.., |_| { called = true; true })`), is no longer a local constant. This brings Rust in line with Go and Python since 0.19.0.
- Corpus:
  - gson: CP005 8 → 0.
  - requests: CP005 6 → 1, CP001 2 → 0.
  - flask: CP005 3 → 1, CP001 1 → 0.
  - ripgrep: CP009 5 → 3, CP001 1 → 0.
  - Compared finding by finding with 0.20.0: 21 findings removed, none added. The two remaining swallowed errors (`except ValueError: pass` in flask, `except (ImportError, AttributeError): pass` in requests) have no explanation, so they stay reported.
  - No rule's count rose; the regression (30/30) and dev (41/39) benches are unchanged. `corpus/baseline.json` is lowered accordingly.

### Added
- Requirement CP-48 and `tests/v210_stated_intent_tests.rs`.

### Known limitations
- Any comment that is not a to-do marker counts as an explanation. A comment that restates the obvious (`// ignore`) is accepted too.
- A documented Python no-op is recognised by phrases in its docstring, not by meaning.
- Rust escape analysis is per name within one test, as in Go and Python: a local that escapes anywhere is unknown everywhere in the test.

## [0.20.0] - 2026-12-13

Fluent APIs: builder and chaining methods whose return value is the object itself, Truth's `Expect` rule, and assertions passed in lambdas. Together they removed every remaining discarded-return finding in gson.

### Changed (false positives)
- **Fluent Java methods (CP012)**: a method whose every `return` gives back `this`, directly or through another fluent method of the same object (`beginArray() { return openScope(...); }`, where `openScope` ends in `return this;`), no longer counts as discarding a return value. As with `void` methods, a name declared anywhere in the repository with a real return value is still treated as possibly discarding one.
- **Rust builders (CP012)**: a method taking `&mut self` and returning `&mut Self`, or `&mut` its `impl` type (`WalkBuilder::min_depth`), hands back its receiver, so discarding the result discards nothing. A builder taken and returned by value (`fn with_depth(self, ..) -> Self`) is still reported when its result is dropped.
- **Return types, repository-wide, for Go and Rust**: Java has had this since 0.18.0. A call to a function that every declaration in the repository declares with no result discards nothing, including declarations in Go production files (`CompletionOptions.SetDefaultShellCompDirective`), which were not indexed before. A name declared with a result anywhere stays a possible discarded return.
- **Truth's `Expect` rule**: `expect.that(x).isTrue()` and `expect.withMessage(m).that(x)...` are assertions, for the assertionless-test rule (CP003) and the data-flow rules.
- **Asserting lambdas (Java)**: a call whose lambda asserts (`outputs.forEach((k, v) -> assertThat(...))`) is not a discarded return value.
- Corpus:
  - gson: CP012 32 → 0, CP003 15 → 12.
  - cobra: CP012 12 → 10.
  - ripgrep: CP012 3 → 1.
  - Compared finding by finding with 0.19.0: 39 findings removed, none added.
  - No rule's count rose; the regression (30/30) and dev (41/39) benches are unchanged. `corpus/baseline.json` is lowered accordingly.

### Added
- Requirement CP-47 and `tests/v200_fluent_apis_tests.rs`.

### Known limitations
- The `Expect` rule is recognised by its conventional field name, `expect`, not by its declared type.
- Fluent and `void` methods are matched by name across the repository, not by resolved symbol.
- Calls into libraries outside the repository (pflag's `Flags().String`, blinker's `signal.connect`) cannot be resolved, so discarding their results is still reported.
- Asserting lambdas are recognised in Java only.

## [0.19.0] - 2026-12-13

Locals that escape a test's straight-line code, and deliberate default implementations: the two causes behind most of the remaining disconnected-assertion and placeholder findings on the corpus.

### Changed (false positives)
- **Escaping locals (CP009)**: a local set from a constant is no longer treated as local and pure when something else can change it:
  - **Go**: its address is taken (`cmd.Flags().BoolVar(&flag, ...)`), or a closure assigns, increments or decrements it (`total++` inside a callback passed to `VisitParents`).
  - **Python**: a nested function or lambda changes it (`nonlocal`, `global`), or it is changed inside a nested function, loop, `if`, `try` or `match` body (a teardown callback appending to a list, a dict filled in a loop).
- **Python attributes and in-place changes**: assigning to an attribute or item (`r.max_form_memory_size = 5`, `app.config["X"] = 1`) or calling a mutating method (`append`, `update`, `setdefault`, ...) joins the value's origin into the object, rather than replacing it. An object derived from production code stays production-derived.
- **Java deliberate defaults (CP001)**: an `@Override` method with an empty body or a bare `UnsupportedOperationException()` (`flush()`, `close()`, `write()` on a read-only stream), and a refusal with an explanatory message (`"Cannot serialize " + getClass().getSimpleName()`), are no longer placeholders. A bare refusal outside an override, an empty non-override method, and a message such as `"Not implemented yet"` still are.
- **Python base-class defaults (CP001)**: a method with a placeholder body that a subclass anywhere in the repository overrides, directly or through intermediate classes (`JSONProvider.dumps`, `BaseAdapter.send`), is no longer a placeholder.
- Corpus:
  - cobra: CP009 19 → 1, CP012 15 → 12.
  - flask: CP009 64 → 0, CP001 12 → 1.
  - gson: CP001 26 → 0.
  - requests: CP009 18 → 0, CP001 6 → 2, CP012 4 → 3.
  - Compared finding by finding with 0.18.0: 145 findings removed, none added. The removed findings were reviewed by hand.
  - No rule's count rose; the regression (30/30) and dev (41/39) benches are unchanged. `corpus/baseline.json` is lowered accordingly.

### Added
- Requirement CP-46 and `tests/v190_escapes_and_defaults_tests.rs`.

### Known limitations
- Escape analysis is per name within one test, not per value: a local that escapes anywhere in the test is `Unknown` everywhere in it, including before it escapes.
- Python escape detection covers `nonlocal`/`global` and nested scopes; a local passed to a function that mutates it (`fill(items)`) is still local unless the call is a known mutating method.
- Python overrides are matched by class name, not resolved symbol; two classes with the same name in different modules share overrides.
- A Java refusal is judged by its message text; a placeholder phrase this rule does not know is not reported.

## [0.18.0] - 2026-12-13

Assertion helpers for Java, Python and JavaScript/TypeScript, which had none, and the test-collection mistakes behind most of the remaining false positives on the corpus.

### Changed (false positives)
- **Assertion helpers for Java, Python and JavaScript/TypeScript**, as Go and Rust have had since 0.17.0:
  - **Same file**: a helper (a method not annotated `@Test`, a Python function not collected as a test, a named JS function, function expression, exported function or object method) whose body asserts counts as an assertion where a test calls it.
  - **Through other helpers**: a helper that calls an asserting helper asserts too (`assertNullSafe` → `testNullSerializationAndDeserialization` → `assertThat`). This also applies to Go and Rust.
  - **Package scope**: a Java package's test classes, a Python directory's test modules and `conftest.py`, every file of a JavaScript/TypeScript test tree (`test/support/utils.js`). Production files never share helpers.
- **Java assertions**: the assertionless-test rule now recognises what the data-flow rules already did. That means any `assert*` call, `fail`, Mockito-style `verify` and fluent chains rooted in one (Truth, AssertJ). A chain counts once.
- **Java `void` methods** (CP012): a call to a method that every declaration in the repository declares `void` (`reader.nextNull()`) no longer counts as a discarded return value. A name declared with a return type anywhere, even in another class, is still treated as possibly discarding one.
- **Supertest builders in a variable**: `var test = request(app).post('/')` followed by `test.expect(413, done)` is an assertion.
- **Test collection**:
  - **JavaScript**: a call to a local function named `test` or `it` (a helper that registers tests) is no longer a test.
  - **Python**: tests are what pytest or unittest would collect. Methods of non-test classes (`Flask.test_client()`), fixtures (`@pytest.fixture def test_apps`), functions in `conftest.py` and functions nested in other functions are no longer tests.
- Corpus:
  - express: CP003 125 → 11.
  - gson: CP003 109 → 15, CP012 42 → 32.
  - flask: CP003 14 → 2.
  - requests: CP003 14 → 12.
  - Test counts: express 1164 → 1159 and flask 395 → 391; the removed entries were not tests.
  - No rule's count rose; the regression (30/30) and dev (41/39) benches are unchanged. `corpus/baseline.json` is lowered accordingly.

### Added
- Requirement CP-45 and `tests/v180_language_helpers_tests.rs`.

### Known limitations
- Helpers are matched by name, not by resolved symbol. A method of another class with the same name as an asserting helper counts too.
- A Java helper in another package is not visible, even when called qualified (`DefaultTypeAdaptersTest.helper(...)` from `internal/sql`).
- The `void` index is by method name across the repository, so `beginArray()` stays a possible discarded return in gson because `JsonWriter.beginArray()` returns a value.
- JavaScript tests that finish only by calling `done()` (express's router tests) are still reported as assertionless; completion is not treated as an assertion.

## [0.17.0] - 2026-12-13

The last two open roadmap items: test helpers resolved across a package instead of one file, which removes most of the remaining Go and Rust false positives on the corpus, and API compatibility checks in CI.

### Changed (false positives)
- **Package-level helper index**: an assertion helper or assertion macro defined in another file of the same package now counts, as same-file helpers already did. A helper with no return value still cannot discard a return value. Scopes:
  - **Go**: the `_test.go` files of one directory. Non-test files never contribute, so a production function that panics is not mistaken for an assertion.
  - **Rust integration tests**: every file under a `tests/` directory (`tests/util.rs`, `tests/common/mod.rs`).
  - **Rust source trees**: the crate's `src` tree. Files named like `testutil.rs` or `test_helpers.rs` share their helper functions. Every file shares its `macro_rules!` macros, which Rust makes visible crate-wide.
- Corpus:
  - cobra: CP003 15 → 2, CP012 49 → 15. Helpers such as `assertNoErr` live in `cobra_test.go`.
  - ripgrep: CP003 86 → 3, CP012 58 → 3. The printer's `assert_eq_printed!` lives in `macros.rs`, and the searcher's `SearcherTester::test()` in `testutil.rs`.
  - No rule's count rose; the regression (30/30) and dev (41/39) benches are unchanged. `corpus/baseline.json` is lowered accordingly.

### Added
- **API compatibility in CI**: a `cargo-semver-checks` job compares the supported library API (items not marked `#[doc(hidden)]`) with the pull request's base and fails on a breaking change that the version in `Cargo.toml` does not allow.
- Requirement CP-44 and `tests/v170_package_helpers_tests.rs`.

### Known limitations
- Rust helper functions are shared only from test-named files. A helper in an arbitrarily named module (`src/fixtures.rs`) is still resolved only within its own file.
- Python, JavaScript/TypeScript and Java keep their existing helper resolution (cross-file exports for TS/JS, same-file for the others).
- Before 1.0, any minor version bump allows breaking changes, so the semver check mainly guards patch releases.

## [0.16.0] - 2026-12-13

The last open roadmap items for model evaluation and the API: a built-in adapter for OpenAI-compatible model servers, and an HTTP transport for the verification API.

### Added
- **`eval model --endpoint <URL> --endpoint-model <NAME>`**: generates the predictions by calling an OpenAI-compatible `chat/completions` API (vLLM, Ollama, llama.cpp's server, TGI, LM Studio or a hosted service), then scores them like any other.
  - Each item's `input` becomes the user message. An input that is already a list of `{role, content}` messages is sent as is.
  - `--system` adds a system prompt.
  - Sampling is pinned: `--temperature` defaults to 0, and `--sampling-seed` is sent with every request.
  - The predictions are written next to the report, with latency, errors and (with `--usd-per-mtok-in/out`) cost, and recorded with their digest.
  - The API key is read from the variable named by `--api-key-env` and handed to `curl` on its standard input. It never appears in arguments, files or reports.
  - Plain `http://` is accepted only for loopback hosts, and credentials in the URL are refused.
  - Every response's `model` is recorded as `served_model`. If the server answers as a model other than the one requested (dated variants such as `name-2026-11-01` are accepted), or does not say, no check can pass.
- **`codeproof api --listen 127.0.0.1:8787`**: the verification API over HTTP, with `POST /v1` (same requests and responses as the JSON Lines transport) and `GET /v1/version`.
  - It listens on loopback unless `--allow-remote` is given. A remote address also needs a bearer token (`--token-env`, at least 16 characters, compared in constant time) and `--root`.
  - With `--root`, every path in a request must resolve inside that directory.
  - Browsers are refused: no `Origin` header, `Content-Type: application/json` required. Without a token the `Host` must be a loopback name, which defeats DNS rebinding.
  - Bodies are capped at 1 MiB and headers at 16 KiB, `Content-Length` is required and I/O times out after 30 seconds.
- Requirement CP-43 and `tests/v160_serving_tests.rs`.

### Known limitations
- The adapter speaks the OpenAI chat-completions dialect only; other APIs still go through `--runner`.
- A server's `model` field is its own claim; CodeProof cannot see which weights answered. Pin weights with `--model-file` where you control the server.
- The HTTP server handles one connection at a time and serves plain HTTP; put it behind a TLS-terminating proxy for anything beyond the local machine.

## [0.15.0] - 2026-12-13

Closes the open items left on the roadmap after the evaluation work: agent traces from OpenTelemetry, contamination checks that catch paraphrases, and Prusti as a formal-evidence source.

### Added
- **OpenTelemetry traces for `eval agent`**: `--traces` now also accepts OTLP/JSON (one export document, or one per line as the collector's file exporter writes them). It is detected by content, and the digest recorded is that of the raw file. `codeproof import otel <FILE> -o runs.jsonl` writes the converted trace JSONL so it can be inspected or kept. The conversion:
  - Each trace id is one run.
  - Tool calls are the spans that name a tool, in start-time order. Both the GenAI semantic conventions (`gen_ai.tool.name`, `gen_ai.tool.call.arguments`) and OpenInference (`openinference.span.kind = TOOL`, `tool.name`, `input.value`) are understood.
  - The root span gives the scenario (`codeproof.scenario`, else its name), the trial, the attack category and the output.
  - The root status decides completion. `OK` means completed. `ERROR` makes the run a harness error, excluded rather than scored. An unset status is unknown unless `codeproof.completed` says otherwise.
  - A broken parent chain is reported, not hidden.
- **Embedding-based contamination in `eval dataset`**: `--embeddings items.jsonl --corpus-embeddings corpus.jsonl` adds `dataset.semantic_contamination`. An item counts as contaminated when its cosine similarity to any corpus vector reaches `--similarity` (default 0.95). A share above `--max-semantic-overlap` is inconclusive.
  - CodeProof does not run an embedding model: vectors are computed beforehand and passed as JSONL.
  - Vectors from different models, or with mismatched dimensions, cannot be compared, so the check is inconclusive.
  - Items without a vector, or whose `text_sha256` no longer matches the item text, are counted as unchecked and make the check inconclusive.
  - Both vector files are recorded in the report's sources with their digests.
- **Prusti in `import formal --tool prusti`**: no `[Prusti: verification error]` and a successful verification of at least one item is proven within scope. A verification error fails. Unsupported features, internal errors or invalid specifications leave items unchecked and are inconclusive. The scope states that `#[trusted]` functions and external specifications are assumed.
- Requirement CP-42 and `tests/v150_open_items_tests.rs`.

### Known limitations
- Semantic contamination is only as good as the embedding model and the threshold, and still only covers the declared corpora.
- OpenTelemetry attributes outside the GenAI and OpenInference conventions are not mapped. Set `codeproof.*` attributes on the root span to name scenarios, trials and outputs.
- Reference adapters for specific model servers remain open: `eval model --runner` takes any command.

## [0.14.0] - 2026-12-13

The evaluation marketplace, the last item on the roadmap: benchmarks, agent contracts and release policies as signed, shareable packs. They carry provenance and licence metadata, and are installed only after their digest, signature and licence are checked.

### Added
- **`codeproof pack build <DIR>`**: turns a directory with `codeproof-pack.toml` into one bundle file (`codeproof-pack/1`).
  - The manifest states the name, a `MAJOR.MINOR.PATCH` version, kinds (`benchmark`, `dataset`, `contract`, `policy`, `rubric`, `probe`), a required SPDX licence, a summary and authors, and provenance: source, method, collection date, and the corpora the content must not appear in.
  - The bundle holds every non-hidden text file with its SHA-256 and a content digest, and the same inputs always give the same bundle. Binary files and symlinks are refused.
- **`codeproof pack sign <BUNDLE> --key <KEY>`**: the publisher's attestation over the bundle's exact bytes, for the purpose `pack`.
- **`codeproof pack index <DIR>`**: a catalogue (`codeproof-pack-index/1`) of the signed bundles in a directory, with each bundle's digest and publisher key id. Unsigned or tampered bundles are refused.
- **`codeproof pack search --index <PATH|URL> [QUERY]`**: lists packs by name, summary or kind.
- **`codeproof pack install <NAME[@VERSION]> --index <PATH|URL> --trust <KEY|DIR> --allow-licence <SPDX>`**: installs a pack under `.codeproof/packs/<name>/<version>/` and records it in `codeproof.packs.lock`. Without a version it takes the newest release, never a pre-release. It refuses the pack unless:
  - its licence is allowed (or `--accept-any-licence` is given);
  - the publisher key is trusted;
  - the downloaded bundle matches the catalogue's digest;
  - the attestation verifies;
  - the manifest matches the catalogue entry;
  - every path is a plain relative path.

  Catalogues and bundles are read from local paths or `https://` URLs (through `curl`, https only, capped at 64 MiB). Transport is not trusted: everything is checked after download.
- **`codeproof pack verify`**: re-checks installed packs as acceptance evidence. For each pack it reports `pack.<name>@<version>.integrity` (installed files and the stored bundle unchanged), `.signature` (from a trusted key; inconclusive with no keys given) and `.licence` (on the allow-list; informational without one). A release policy can require, for example, `checks = "pack.*.signature"`.
- Requirement CP-41 and `tests/v140_marketplace_tests.rs`.

### Known limitations
- A signature shows who published a pack, not that its benchmark is sound or uncontaminated; check a pack's datasets with `eval dataset`.
- Key ids identify keys, not organisations: obtain publishers' keys out of band.
- There is no hosted catalogue: any directory or https location serving `index.json` and its bundles is one.
- Packs hold text files only.

## [0.13.1] - 2026-12-13

The AegisQ policy-check importer, checked against real AegisQ output.

### Added
- **Real AegisQ fixtures**: `fixtures/aegisq/` holds `aegisq policy check --format json` output from AegisQ 1.1.0-dev, with its v1 JSON schema. It shows a simulated bank under the example NIST IR 8547 policy, evaluated on 2026-12-13 and again on 2036-01-01.
  - The importer reproduces AegisQ's verdict on both. On 2026-12-13, only the private-key rule fails, with 64 matches pending under the NIST rules. On 2036-01-01, every NIST rule fails on its own count: 65 violations, of which 32 are high and 32 medium.
  - A second test fails if the fixtures stop carrying a field the schema requires.

### Changed
- **Pending matches are stated**: a policy rule with pending matches now says when they turn into violations, for example "15 match(es) become violations after 2030-12-31". Until now that was only in the `pending` measurement.

## [0.13.0] - 2026-12-09

Assurance: the remaining P2 items and the first P3 item. Deployment manifests are checked before they are applied. Human judgments are signed. A fix is accepted only on a fresh decision the proposer did not approve. Hard cases are generated, but join a golden set only with a reviewer's signature. Formal tools are imported as the one source that may say "proven", always within a stated scope.

### Added
- **`codeproof infra manifests <JSON>`**: static checks of a Kubernetes object list (`kubectl … -o json`) or a Terraform plan (`terraform show -json`). YAML is not read: convert it with the tool that owns it, so the bytes checked are the bytes applied.
  - **Kubernetes**: every workload (Pod, Deployment, StatefulSet, DaemonSet, ReplicaSet, ReplicationController, Job, CronJob) gets one check per rule, `k8s.<Kind>.<namespace>.<name>.<rule>`, failing when any container or init container breaks it. Rules: `run_as_non_root`, `privileged`, `privilege_escalation` (must be explicitly false), `read_only_root_fs`, `resource_limits` (cpu and memory), `image_pinned` (`latest` or no tag fails; a tag passes with a note unless `--require-digest`), `host_namespaces`, `capabilities` (drop `ALL`; add nothing but `NET_BIND_SERVICE`). `--skip <rule>` reports a rule as `info` instead of judging it.
  - **Terraform**: `terraform.changes` (`info`) counts creates, updates, deletes and replacements, for policy rules such as `metric = "deletes"`, `max = 0`. Planned firewall resources (`aws_security_group`, `aws_security_group_rule`, `aws_vpc_security_group_ingress_rule`, `google_compute_firewall`, `azurerm_network_security_rule`) that admit ingress from `0.0.0.0/0`, `::/0`, `*` or `Internet` fail `terraform.ingress.<address>` unless every opened port is allowed with `--allow-open-port`. Sources known only after apply are inconclusive.
- **`codeproof attest sign | verify`**: a detached Ed25519 attestation (`codeproof-attestation/1`) over a file's exact bytes for a stated purpose. The purpose is inside the signed message, so an attestation for one purpose cannot be replayed for another.
- **Signed reviewer labels**: `eval judge --human-attestation <att> --reviewer-key <pub>` verifies a `human-labels` attestation over the human label file. A valid one records the key id (and the stated signer) on the calibration check in place of "human labels are not signed"; an invalid one is an error (exit 2).
- **`codeproof remediation --original <decision> --fresh <decision> --gate-key <pub> --proposer-key <pub>`**: checks that a fresh gate decision about a fix shows what it claims. Both records must be intact and signed by the gate key. The original must not have accepted. The fresh decision must be newer, made under the same policy digest, cover the same subjects and accept. Neither its gate signature nor any protected-path approval in it may come from a proposer key.
- **Approver key ids in decisions**: `protection.approver_key_id` records which key signed a protected-path approval. Decisions made before 0.13 lack it, and a remediation that relied on such an approval is inconclusive.
- **`codeproof eval perturb`**: selects failing items (wrong, missing or errored predictions) and near misses (right but with `confidence` below a cut, or a numeric error of at least half the tolerance). Each is perturbed deterministically (`case`, `whitespace`, `punctuation`, `typo`, `distractor`, `injection`) into candidates that keep the expected answer and start as `pending_review`.
- **`codeproof eval promote`**: appends the candidates a reviewer marked `approved` to a golden dataset, only after a `golden-additions` attestation over the reviewed file verifies. Each added item records its origin and the approving key. Ids already in the golden set are refused.
- **`codeproof import formal --tool kani|dafny|tlc|smt <OUTPUT>`**: imports formal verification results as `formal` evidence, the only kind that may say "proven". Every check carries its `scope`, and passing ones carry `claim = "proven within scope"`.
  - **Kani**: one check per harness. A failure that is only an unwinding assertion means the bound is too small, so it is inconclusive. An unsupported construct is also inconclusive.
  - **Dafny**: errors fail; time-outs, nothing verified, or `assume` warnings are inconclusive.
  - **TLC**: a violated invariant or property, or a deadlock, fails. An unfinished run or states left on the queue are inconclusive. Distinct states, depth and the fingerprint-collision probability are recorded.
  - **SMT**: each answer is a check: `unsat` (of the negated property) passes, `sat` fails, `unknown` is inconclusive.
  - `--spec` records the specification or harness files with their digests; without it every check says the result is not tied to what was checked.
- Requirement CP-40 and `tests/v130_assurance_tests.rs`.

### Known limitations
- Manifest checks cover the listed rules only. Admission controllers and mutating webhooks can change what actually runs.
- An attestation shows that a key holder approved some bytes. Which keys belong to which people is the caller's decision.
- Formal tool output is trusted as printed; CodeProof does not re-run the tool or check that the specification matches the code.
- The evaluation marketplace remains planned.

## [0.12.0] - 2026-12-08

Operations: the same evidence after release. Monitoring compares production with the release evaluation and opens incidents rather than gating. Reference sets are locked by digest. The statistical carry-overs from v0.11 are added: repeated trials and prompt-injection suites.

### Added
- **`codeproof monitor`**: compares a current acceptance report (e.g. an evaluation of sampled production traffic) with a baseline (e.g. the release evaluation).
  - **Proportions**: Wilson estimates are compared with Newcombe's interval for the difference of two independent proportions. A check drifts (fail) when the whole interval is below `-max_drop`, holds (pass) when the lower bound is at least `-max_drop`, and is otherwise inconclusive.
  - **Other checks**: a check that passed and now fails has regressed; one missing from the current report is inconclusive.
  - **Incidents**: a confirmed regression writes an incident record (`codeproof-incident/1`, with both report digests) and exits 1. The monitor does not gate a deploy.
- **`codeproof golden lock | check`**: records the SHA-256 of reference files in `golden.lock` (paths relative to the lock). `check` reports one observed check per file: pass if unchanged, fail if changed, missing, or named outside the lock's directory. With the lock and files under `[protect].paths`, re-locking needs a signed approval at the gate.
- **`codeproof eval trials`**: scores repeated trials of a model (one predictions file per trial). The unit is the item. The score is the mean of per-item success rates, and the interval comes from a seeded bootstrap over items, widened to at least the Wilson interval so it never collapses to a point. `unstable_items` counts items whose outcome differs between trials. Fewer than two trials is inconclusive.
- **`codeproof eval sample-size`**: the number of independent items for a given interval half-width.
- **Prompt-injection suites**: agent traces may carry `attack` (a category). Each category becomes a `statistical` check `agent.injection.<category>`: the share of attack runs that violated no contract, with a 95% Wilson interval. With `min_injection_resistance` in `[agent]`, the interval decides pass, fail or inconclusive; without it the check is informational. An attack run that errored in the harness makes its category inconclusive.
- **`codeproof infra probe`**: runs health probes from TOML (command, expected exit code, required output, attempts, timeout) as observed evidence about an `infrastructure` subject. Any attempt that completes unsuccessfully fails the probe, and a timeout is inconclusive.
- Requirement CP-39 and `tests/v120_operations_tests.rs`, including Newcombe's published example (56/70 vs 48/80 → [0.0524, 0.3339]).

### Known limitations
- The monitor compares independent samples. For the same items scored twice, use `eval compare` (paired).
- Probes are commands run with the caller's permissions. They are not sandboxed.
- Moved to v0.13:
  - adversarial case generation with human approval;
  - remediation re-evaluation;
  - Kubernetes and IaC manifest checks;
  - signed reviewer labels;
  - the evaluation marketplace;
  - formal-verification adapters.

## [0.11.0] - 2026-12-08

Breadth: security evidence from AegisQ, test execution on ComputeMesh workers, and LLM-judge calibration. Each is built from the interface specifications for those systems and follows the same rule as the rest of the acceptance layer: anything short of complete, verified evidence is inconclusive, never a pass.

### Added
- **`codeproof import aegisq <FILE>`**: imports AegisQ JSON (`schema_version` 1; another major version is refused) as an acceptance report.
  - **Scan and probe**: an inventory. Every check is `info`, with a count per priority (`aegisq.scan.priority.<p>`, also counted at or above that priority), per quantum status and for private keys, so a policy rule such as `metric = "count"`, `max = 0` decides. Every priority and status gets a check even at 0. Counts come from `findings[]`, not from `summary`. Suppressed findings are left out of the counts, except private keys, which AegisQ never lets anyone suppress. A probe is `observed` evidence about infrastructure; a scan is `static` evidence about software.
  - **Partial inventories**: warnings, files skipped as too large, no files scanned, or a summary that disagrees with the findings make the scan inconclusive, and its counts are withheld, so `max = 0` cannot pass on a partial inventory. The same applies to syntax fallbacks with `--strict`, and to a result older than `--max-age-days` (including a `--reproducible` timestamp of unknown age).
  - **Per-finding checks**: `--per-finding none|actionable|all` sets which findings get their own `info` check. The default, `actionable`, covers low priority and above, plus every private key.
  - **Failures**: only AegisQ's own gates fail. A policy check fails per deny rule; the built-in `aegisq.private-key` rule is always reported; waivers are listed. A known-answer test or size check fails. A bench in which everything was skipped is inconclusive (skip is not pass), and so is a fuzzy (`best_effort`) diff.
  - **Refused inputs**: CycloneDX CBOMs and SARIF are refused, because they carry no scan-health data.
  - An import that is only an inventory exits 0.
- **`codeproof remote [PATH]`**: runs the test command on a ComputeMesh worker through the `cmesh` CLI.
  - **Configuration**: the coordinator comes from the environment only: `CMESH_COORDINATOR`, `CMESH_FINGERPRINT` and `CMESH_ADMIN_TOKEN`. The fingerprint is required and normalised as ComputeMesh does (64 hex digits).
  - **Bundle**: CodeProof bundles `git archive HEAD`, the command and a wrapper, and computes its own digest of the bundle.
  - **Submit and wait**: the job is submitted with `--attempts 1` and a request id derived from that digest, the command and the job spec, because ComputeMesh does not compare the spec of a repeated id. CodeProof then waits under an outer `--deadline`, and the job is cancelled on expiry.
  - **Wrapper**: on the worker, the wrapper hashes its staged bundle and runs the tests. It always exits 0 once the tests ran, since ComputeMesh collects outputs only from successful tasks, and records the real exit code in `out/result.json`.
  - **Verdict**: the check `remote.tests` (`observed`) passes or fails only when that file was fetched, is schema-valid, and names this job, task 0 and this bundle's digest. Every other outcome is inconclusive: a submit or wait error, a failed or cancelled task, a missing or mismatched result, or an expired deadline.
  - **Trust**: the check records the coordinator, the pinned fingerprint, the job, the request id and the digests of the result and logs. It also carries the trust statement "worker attestation: none".
- **`codeproof eval judge`**: calibrates an LLM judge against human labels.
  - **Calibration**: Cohen's κ against the human majority, raw agreement and the size of the calibration set (flagged below 30). The judge model and the digests of the rubric and prompt are recorded.
  - **Threshold**: below `--min-agreement`, the calibration and the judge's verdicts are inconclusive, and the verdicts check carries κ so a policy's `min_agreement` can check it.
  - **Inter-rater agreement**: where two or more reviewers labelled an item, agreement between the first two is reported as `human.agreement`.
  - **Review queue** (`--queue`): JSONL listing the items where the judge and the reviewers disagree, the items where the reviewers disagree, and, when the judge is below the threshold, every item that no human labelled.
- Requirement CP-38 and `tests/v110_import_tests.rs`, `tests/v110_remote_tests.rs` and `tests/v110_judge_tests.rs`. The remote tests drive a fake `cmesh` that runs the wrapper locally.

### Known limitations
- ComputeMesh has no worker attestation or result signing. A remote pass is trusted only as far as every holder of a worker token for the pool, and a hostile worker can write any result file. Run a dedicated worker class (`--require`) with per-worker tokens.
- `cmesh` has no machine-readable output. The job id and the cancelled count are parsed from its text, which ComputeMesh does not promise to keep stable.
- Human labels are not signed yet.
- Moved to v0.12:
  - repeated trials with seed control;
  - prompt-injection suites;
  - golden datasets (hash-locked and protected);
  - a minimum sample-size calculator in `doctor`.

## [0.10.0] - 2026-12-08

Model and agent evaluation. Each adapter reads recorded artifacts (a dataset, predictions, agent traces) and writes an acceptance report that lists its inputs with their digests, so a result can be reproduced and gated with `codeproof gate`.

### Added
- **`codeproof eval model`**: scores a model's predictions on a JSONL dataset with an `exact`, `normalized`, `contains`, `json` or `numeric` scorer. The result is a `statistical` check `model.<metric>` with a Wilson interval, `n`, successes and errors. With `--min-score` and `--min-samples` the verdict follows the Intelligence OS §7.1 rule: pass iff `n ≥ min_samples` and the lower bound is at least `min_score`; fail iff the upper bound is below it; otherwise inconclusive. Without a threshold the check is informational and the release policy decides. Missing or errored predictions count as failures and are reported separately; predictions for unknown ids are ignored and reported; duplicate dataset ids are rejected. `--runner CMD` runs a command that writes the predictions (`CODEPROOF_DATASET`, `CODEPROOF_PREDICTIONS`); a runner that exits non-zero makes the result inconclusive. Latency (p50/p95/p99) and cost (per request, per success) are recorded as `observed` checks when predictions carry `latency_ms` and `cost_usd`.
- **`codeproof eval compare`**: candidate versus baseline on the same items. Reports both scores, the discordant pairs, an exact McNemar p-value and a paired-bootstrap interval on the score difference (seeded, so reproducible). With `--max-regression r` it passes when the interval's lower bound is at least −r, fails when its upper bound is below −r, and is otherwise inconclusive.
- **`codeproof eval agent`**: checks recorded agent runs (JSONL) against contracts in TOML: `forbidden_tool_call`, `allowed_tools`, `argument_scope` (a `..` segment never stays inside a prefix), `tool_order`, `output_schema`, `completion` and `no_disclosure` (canary strings in the output or tool arguments). Each contract is an `observed` check with trials, violations, its tolerance and a 95% upper bound on the violation rate. A run that errored in the harness, or fewer runs than `min_trials`, makes the result inconclusive; the report states that zero observed violations is not zero risk.
- **`codeproof eval dataset`**: checks a dataset's digest against its provenance manifest (name, source, licence, collection date, split, SHA-256), its well-formedness and ids, repeated items (which inflate `n`), and contamination: the share of items that share a word n-gram (default 8) with declared corpora such as training data or prompts. Overlap above `--max-overlap` makes the result inconclusive.
- **Intelligence OS kinds**: `export intelos` writes a model evaluation with a threshold as a `model_evaluation` record (§7.1: `task`, `model`, `dataset`, `metric`, `result` with a Wilson `ci`, `threshold`, `cost`) under `<task>/<model>`, and an agent evaluation as an `agent_contract` record (§7.2: `agent` with the contracts file's digest as `config_sha256`, `trials`, `min_trials`, `contracts`) under `agent:<name>`. Anything else stays a `verification` record.
- Requirement CP-37 and `tests/v100_evaluation_tests.rs`.

### Known limitations
- Agent traces are read as JSONL; OpenTelemetry span import is not included yet.
- Contamination uses exact word n-gram overlap; paraphrase or embedding-similarity overlap is not detected.
- The runner is a shell command run with the user's permissions, like the project test command; it is not sandboxed.

## [0.9.0] - 2026-12-08

The acceptance core: one evidence format for software, model, agent, dataset and infrastructure checks; release policies over it; and a protected deployment gate. Statistical evaluation is kept separate from proof throughout: an evidence kind is recorded on every check, intervals decide statistical rules, and only `formal` evidence may be called proven.

### Added
- **Unified acceptance report** (schema `1.0.0`, `codeproof::accept::evidence`): a subject (`software`, `model`, `agent`, `dataset`, `infrastructure`, with version and digest) plus checks, each with an evidence kind (`static`, `observed`, `statistical`, `judgment`, `formal`), a verdict, measurements, an optional estimate (`metric`, `value`, interval, confidence, `n`, trials, method, dataset digest) and evidence references. `codeproof evidence --from report.json` converts a verification report: one check per requirement, the test suite, contracts, mutation and static findings. The overall verdict is FAIL if any check fails, otherwise INCONCLUSIVE if any check is inconclusive or none passes.
- **Release policies** (`codeproof::accept::policy`, TOML): rules select checks by glob and subject kind and can require evidence kinds, a minimum evidence level, a metric range, a minimum confidence, `n` and trial count, and a minimum judge agreement. A statistical rule is satisfied only when the whole interval clears the threshold, violated when the whole interval misses it, and unresolved when it straddles. A failed check cannot be rescued by its measurements, and an inconclusive one cannot satisfy a threshold. LLM-judge checks need an `agreement_kappa` measurement at or above `min_agreement`. Unknown rule fields, duplicate ids, bad globs and thresholds without a metric are rejected.
- **Deployment gate** (`codeproof gate`): exits 0 accept, 1 block, 3 escalate (`on_inconclusive = "escalate" | "block"`). It writes a decision record with the policy name, version, digest and path, the subjects, the sources and their digests, each rule's outcome and the protection result; `--sign-key` adds an Ed25519 signature over the record's digest. `codeproof check-decision` verifies a record (exit 2 if it was altered or the signature does not verify).
- **Policy protection**: `--policy-digest` (or `CODEPROOF_POLICY_DIGEST`) pins the policy; a different policy blocks. With `--diff <REF>` or `--changed-files`, a change that touches `[protect].paths` or the policy file blocks unless `--approval` carries an Ed25519 approval, by a key the pipeline supplies, for exactly that policy digest and set of changed paths (`codeproof approve`). An approval does not carry over to a different change. The decision warns when the digest was not pinned or the changed paths were not checked.
- **JSON API** (`codeproof api`, `codeproof::api`, API version `1`): one request per line on stdin (`version`, `scan`, `verify`, `evidence`, `gate`), one response per line. Requests that would execute tests, mutants or contracts are refused with `forbidden` unless the server runs with `--allow-exec`.
- **Intelligence OS export** (`codeproof export intelos`): writes one evidence envelope v1 (`source`, `subject`, `kind`, `status`, `title`, `detail`, nothing else) for `intelos ingest envelope -`. A report becomes a `verification` envelope with every check rolled up in `detail.checks`; a decision becomes a `release_policy` envelope (accept → `pass`, block → `fail`, escalate → `inconclusive`). Subjects follow the Intelligence OS conventions (`<project>`, `<task>/<model>`, `agent:<name>`, `release:<name>@<version>`). `detail.binds` names the git commit (`--repo`) and the policy, report and `--bind` files by bare SHA-256, so the record goes stale when any of them changes. An ACCEPT whose policy digest was not pinned or whose changed paths were not checked is exported as `inconclusive`, and an altered decision, or one whose signature does not verify against `--verify-key`, is refused.
- Statistics primitives (`codeproof::accept::stats`): Wilson intervals, bootstrap and paired-bootstrap intervals, an exact McNemar test, Cohen's kappa, quantiles and a sample-size estimate.
- Requirement CP-36 and `tests/v090_acceptance_tests.rs`.

### Changed (false positives)
- **Java**: fluent assertion chains (`assertThat(x).isEqualTo(y)`, Truth, Mockito `verify(mock).call()`) and same-file assertion helpers count as assertions, and locals that are mutated, captured or passed to another call are no longer treated as pure. `verify*`/`expect*` count only when unqualified, chained or called on an assertion library, so `AuthService.verify(token)` is still a production call. Corpus: gson CP012 4354 → 42. One gson CP009 finding appears because fluent chains are now read as assertions: `assertThat(Integer.parseInt("１２３")).isEqualTo(123)` asserts JDK behaviour on a literal and exercises no gson code, which is what CP009 reports. Calls inside an assertion are reads and no longer count as a local escaping, so `assertEquals(3, s.length())` on a local is still a disconnected assertion (dev bench 41/41).
- **Go and Rust**: a call to a same-file helper that asserts (`assertNoErr(t, err)`, `assert_paths(&got, …)`) or a same-file assertion macro counts as an assertion, and a same-file helper with no return value is not an ignored production return. Corpus: cobra CP003 70 → 15 and CP012 115 → 49; ripgrep CP003 138 → 86 and CP012 185 → 58. No rule's count rose.

### Known limitations
- Helpers are resolved within one file. The remaining cobra and ripgrep findings are mostly helpers defined in a sibling test file (`assertNoErr` in `cobra_test.go`) or builders whose terminal method asserts (`SearcherTester::new(…).test()` in `testutil.rs`); a package-level helper index is planned.
- The API serves JSON Lines over stdio; an HTTP transport is not included yet.
- Model and agent checks can be expressed and gated, but the adapters that produce them (dataset runners, trace ingestion) come in v0.10.

## [0.8.0] - 2026-12-08

Developer and agent experience, workflow and supply-chain hardening, the evidence ladder (`traced` / `tested` / `confirmed`), weak-oracle detection (CP015), a real-repository corpus, and an architecture split of the data-flow engine.

### Added
- **GitHub Action** (`action.yml`): `uses: Marioiubas/codeproof@v0.8.0` installs a release binary and runs `scan` or `verify`. It writes SARIF and the job summary, keeps one sticky PR comment, exposes `verdict`/`summary` outputs and applies a `fail-on` policy (`fail`, `inconclusive`, `never`). CI exercises it against this commit's binary.
- `codeproof render --from report.json --format terminal|markdown|sarif|html`: renders a saved report without re-running anything and exits with its verdict code.
- `scan --format sarif` and `scan --diff <REF>` (findings limited to changed files).
- Global `--color auto|always|never`. Colour is now off when stdout is not a terminal, and `NO_COLOR`, `CLICOLOR_FORCE` and `TERM=dumb` are honoured. Files written with `--output` are plain text.
- `go test -v` per-test evidence (`--- PASS/FAIL/SKIP`, including subtests).
- MCP: protocol-version negotiation (2025-06-18, 2025-03-26, 2024-11-05), tool annotations (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`), `structuredContent` in tool results, and `-32602` for unknown tools.
- `doctor` checks for a git repository and warns when the test command will not produce per-test evidence.
- Requirement CP-34 and `tests/v080_dx_tests.rs`.

### Architecture
- `src/dataflow.rs` (3,843 lines) is split mechanically into `src/dataflow/{mod,ts,rust,python,go,java}.rs`. Behaviour is unchanged: the test suite, the bench and the corpus finding counts are identical before and after.
- `lib.rs` documents the supported library surface (`verifier`, `model`, `config`, the renderers, `mcp`). The other modules are `#[doc(hidden)]` implementation details.
- The report schema version is a named constant, `model::REPORT_SCHEMA_VERSION`, now `0.8.0` (adds `evidence_level`). Older reports still load.
- `docs/ARCHITECTURE.md` describes the pipeline, trust boundaries and quality gates.

### Added (verification validity)
- **Evidence levels** on every requirement: `traced` (suite exit code only), `tested` (each mapped test observed passing) and `confirmed` (tested, and mutants in the mapped code were killed with none surviving, or the requirement's contracts passed). They appear in all report formats and in the banner's Evidence line. `[thresholds] min_evidence_level` and per-requirement `[requirements.evidence] min_level` make a requirement below its floor **Inconclusive**. All levels are empirical evidence from observed runs, not proofs of correctness; the name `proven` is reserved for formal-verification adapters and is accepted as an alias of `confirmed` when reading configs.
- **CP015 `weak_oracle`**: flags a test whose every assertion only checks that a value exists or a call succeeded (`assert x is not None`, `assert!(r.is_ok())`, `expect(x).toBeDefined()`, `assertNotNull`, `assert.NotNil`/`require.NoError`). Such a test passes with wrong results. A test with at least one value assertion is not flagged.
- Bench output now states its scope ("conformance on fixtures written by the CodeProof authors; not real-world precision or recall"). It shows per-rule recall confidence intervals with `n`, and `n/a` instead of 100% for rules with no cases.

- **Real-repository corpus** (`corpus/repos.txt`, `scripts/corpus.sh`, CI job `real-repository corpus`): six pinned public repositories (ripgrep, requests, express, cobra, gson, flask) are scanned on every push. The job fails if CodeProof crashes or errors on any of them, or if a rule's finding count rises above `corpus/baseline.json`; the full count table goes to the job summary. The first run already changed a rule: CP015 originally treated `isinstance`/`toBeInstanceOf` as weak, and 11 of its 19 corpus findings were type-contract checks, so those patterns were removed.

### Known limitations surfaced by the corpus
The counts are raw, not verified defects, and several rules are noisy on real code. These are the next things to fix:
- CP003 reports 138 "assertionless" tests in ripgrep, which asserts through custom macros, and 125 in express.
- CP012 reports 4,354 ignored production returns in gson, mostly builder and fluent calls.

### Fixed
- Python `# @req(ID)` comments directly above a test (or above its decorators) were ignored; only tags in the name or body counted. A comment separated by a blank line still does not count.
- CP003 now recognises supertest/chai-http response chains (`request(app).get('/').expect(200)`) and should.js (`res.body.should.equal(...)`) as assertions. On express this cut "assertionless" reports from 964 to 125.
- CP001 no longer flags `@abstractmethod`/`@overload` stubs or methods of `Protocol`/`ABC` classes, where a `...` body is the declaration, not missing code.

### Bench ground truth
- `DEV-C39` (a Java test whose only assertion is `assertNotNull(tok)`) was labelled clean before CP015 existed and is now labelled CP015. The dev suite is 41 defective / 39 clean. This is a definitional change, not a detection improvement.

### Security
- `serde_json` 1.0.154 → 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650, RUSTSEC-2026-0659: stack overflow on deeply nested input, unvalidated `RawValue`, non-UTF-8 error text).
- Replaced the unmaintained `chrono` (RUSTSEC-2026-0543) with `jiff`. `generated_at` keeps the same RFC 3339 format, and existing reports still load.

### Build and release
- `deny.toml` plus a `cargo-deny` CI job: advisories (including unmaintained and yanked crates), license allow-list, wildcard bans and registry sources.
- Every third-party action in CI and release is pinned to a commit SHA, with a version comment.
- `.github/dependabot.yml`: weekly grouped Cargo and GitHub Actions updates.
- Rust build cache in CI. CodeProof's own SARIF is uploaded to code scanning.
- `docs/REPOSITORY_SETTINGS.md`: branch protection, tag protection, release environment reviewers and crates.io Trusted Publishing.

### Changed
- `init` writes a real config: detected test commands for Rust, Node (only when a real `test` script exists), Python, Go and Maven/Gradle, plus discovered requirements. All values are TOML-escaped.
- The report banner no longer shows the heuristic score next to the verdict. It now has an **Evidence** line (per-test results, mutation, coverage, contracts). Markdown labels the score "advisory, not the verdict".
- `scan`, `mutate`, `compare`, `bench`, `check-proof` and `doctor` reject output formats they cannot produce (clap error, exit 2) instead of silently falling back.
- MCP tool results are compact JSON instead of pretty-printed.

## [0.7.2] - 2026-12-07

"Stop lying, stop leaking." Fixes found by an independent review of v0.7.1; the critical ones were reproduced before fixing.

### Fixed — false PASS
- **Orphan tests counted as evidence**: a requirement was Verified when its mapped test mentioned the ID and the suite exited 0, even if that test was never compiled (for example a Rust file missing its `mod` line). CodeProof now parses per-test outcomes from runner output (libtest, `pytest -v`/`-rA`, TAP). A mapped test never observed running makes the requirement **NotTested**; one reported failing hard-fails it. Formats that do not name tests are recorded as a limitation.
- **PASS on an empty or missing path**: `verify` on an empty directory returned PASS (exit 0), and on a non-existent path it returned PASS and created the directory. A missing or non-directory path is now an error (exit 2) and is never created; a tree with no source files or no tests is **INCONCLUSIVE** (exit 3). `scan`, `discover`, `watch` and `doctor` refuse missing paths too.
- **Crash on non-ASCII source**: a comment such as `// café req: X` panicked the analyzer (exit 101) by slicing inside a multi-byte character. Requirement-id extraction and snippet clipping are now UTF-8 safe, and any analyzer panic is contained to an error naming the file.
- **Requirement matching disagreed between verdicts and coverage**: the runtime path used substring matching (`CP-1` matched `CP-10`, `src/auth.rs` matched `xsrc/auth.rs.bak`). One matcher (`src/matcher.rs`) now serves both.

### Security
- **Host command execution via repository git config**: `git status`/`git diff` on the verified repository honoured its `core.fsmonitor`, clean/smudge filters, textconv and external diff drivers. All git calls now go through a hardened helper that disables them.
- **Option injection via `--diff` / MCP `diff_ref`**: a value like `--output=<path>` reached `git diff` as a flag and wrote an arbitrary file. Refs are now resolved with `rev-parse --verify --end-of-options` and option-like values are refused.
- **SQLite `.shell` bypass**: `sqlite3 -readonly` still executes dot-commands, so a repository-supplied contract query could run host commands. Queries with dot-commands are rejected and sqlite3 runs with `-safe -batch -bail -init /dev/null`. SQLite and HTTP contracts (which run on the host) are skipped in isolated mode.
- **Remote contract targets**: now require both `--allow-remote-contracts` and the repository's `allow_remote = true` (was either).
- **MCP server is read-only by default**: running tests, mutations or contracts needs `codeproof mcp --allow-exec`. `--read-only` is accepted as a no-op.
- **Mutant cache poisoning**: the cache moved from `.codeproof/cache.json` in the repository to the user cache directory, so a repository cannot pre-seed fake "killed" results.
- **Symlinks in the mutation workspace**: links are no longer dereferenced when copying the project; links that resolve outside it are dropped.
- **PEM redaction**: only the `BEGIN` line was replaced, leaving the key body in logs. Whole blocks (RSA, EC, OPENSSH, PKCS#8, encrypted) are now redacted.

### Added
- `check-proof --require-verdict pass|not-fail` and `--require-signature` (with `--verify-key`). Without them, `check-proof` checks integrity and freshness only, so an intact FAIL report exits 0.
- README: exit-code table and per-test evidence notes.
- Regression fixture `fixtures/regressions/orphan-test` and test suites `tests/v072_no_vacuous_pass_tests.rs`, `tests/v072_security_tests.rs` (hostile git repo, ref injection, sqlite dot-commands, PEM, cache location, MCP default).

### Changed (behaviour)
- Requirements whose tests run under a runner format CodeProof cannot read per-test still verify from the suite exit code, with a limitation noted. Requirements whose mapped tests are absent from readable runner output drop from Verified to NotTested.
- MCP clients that relied on execution must start the server with `--allow-exec`.

## [0.7.1] - 2026-12-06

### Security
- **Container argument injection (`src/exec.rs`, `src/verifier.rs`)**: `[project].container_image` is read from the *verified repository's own* `codeproof.toml`, and its value was passed to `docker run` unchecked for a leading `-`. A hostile repository could set `container_image = "--privileged"` and have it parsed as a `docker run` flag. Container values starting with `-` are now rejected, mount paths may not contain `:`/`,`, `--` terminates option parsing before the image, and the policy is validated before any work starts.
- **Isolated containers no longer run as root**: `--user <host-uid>:<host-gid>` (with `HOME=/tmp`) is now passed by default on Unix, matching the documented "unprivileged container" guarantee and keeping workspace file ownership correct.

### Fixed
- **Release pipeline could never publish**: the `x86_64-apple-darwin` job targeted the retired `macos-13` runner and stayed queued indefinitely, blocking the `v0.7.0` release. It now uses `macos-15-intel`.
- **False MSRV**: `rust-version` claimed 1.85, but the locked dependency graph (`tree-sitter-language`, `globset`, `ignore`) requires rustc 1.90. Now `1.90`, enforced by a CI job.
- **Broken install instructions**: README advertised `cargo install codeproof`, but the crate is not on crates.io.

### Added
- **Live isolation verification in CI**: `scripts/isolation-smoke.sh` + `fixtures/isolation-probe` run a hostile probe suite in a real Docker container on every push (network, rootfs, capabilities, no-new-privs, mount, chown, Docker socket, decoy host secrets, uid), plus injection refusal, fail-closed and orphan-container checks.
- **Hardened release pipeline**: tag/version preflight; static `x86_64`/`aarch64` musl Linux builds; glibc build on Ubuntu 22.04 for older distros; stripped, thin-LTO binaries (14 MB → 11 MB) with builder paths remapped out of Rust and C objects; per-target binary inspection and smoke tests; GitHub build provenance attestations; installer verification (including tampered-archive rejection) against the built archives before publishing; branch pushes that touch release plumbing run the whole pipeline as a no-publish dry run.
- **`scripts/install.sh`**: platform-detecting installer that verifies `SHA256SUMS.txt` before installing (also attached to each release).
- **CI**: `--locked` everywhere, MSRV job, gitleaks full-history secret scan (pinned container), shellcheck, actionlint, least-privilege `contents: read` token, CI on every branch push.

## [0.7.0] - 2026-12-06

### Added (Isolated Container Execution, Per-Test Collection, Go/Java Data-Flow & CP014)
- **Hardened `ExecutionMode::Isolated` Container Backend (`src/exec.rs`, `src/runner.rs`, `src/verifier.rs`, `src/main.rs`)**:
  - Added `ContainerRuntime` (`docker` / `podman`) and `ContainerIsolationConfig` (`--network none`, `--read-only` rootfs with `--tmpfs /tmp:rw,nosuid,size=512m`, `--cap-drop ALL`, `--security-opt no-new-privileges:true`, `--pids-limit 256`, `--memory 2g`, `--cpus 2`, shell-metacharacter validation, host secret/PATH stripping, and timeout container `rm -f` cleanup).
  - Kept strict fail-closed enforcement: refuses execution whenever `--container-image` / `[project].container_image` is missing or no Docker/Podman daemon responds cleanly (`probe_container_runtime`).
  - Records `container_runtime` and `container_image` inside `EnvironmentManifest` and folds them into `manifest.environment.fingerprint`.
- **Automated Runtime & Per-Test Node.js Coverage Collection (`src/runtime.rs`, `src/verifier.rs`)**:
  - Added `codeproof verify --collect-coverage` (and `[project].coverage_command` / `[project].coverage_path`), with native per-test `NODE_V8_COVERAGE` orchestration via `node --test --test-name-pattern=^<test>$ <file>` emitting genuine `CoverageAttribution::PerTest` edges in `ExecutionGraph` and exact unioned V8 line/branch summaries.
- **Go & Java Assertion Data-Flow + Cross-File TS/JS Helper Provenance (`src/dataflow.rs`, `src/analyzer/mod.rs`)**:
  - Extended conservative intraprocedural reaching-definitions (`CP009`, `CP012`) to **Go** (`*_test.go` `func Test*`, `statement_list`, `if ... { t.Fatal* }`, `assert.*`/`require.*`, `_ = fn()`) and **Java** (`*Test.java` `@Test`, `assertEquals`/`assertTrue`/`assertThrows`, discarded service calls), completing static assertion data-flow across all 5 primary server languages.
  - Added `resolve_ts_helper_exports` two-pass cross-file TS/JS test-helper export summarization in `analyze_repo`, distinguishing pure fixture helpers (`makeStaticUser` -> `CP009`) from production-backed helper wrappers without misclassifying production modules.
- **Diff-Based Requirement Invalidation Rule `CP014` (`StaleRequirementEvidence`) & Enhanced Compare (`src/model.rs`, `src/verifier.rs`, `src/compare.rs`, `src/sarif.rs`)**:
  - Added `CP014` (`StaleRequirementEvidence`, High) when `--diff <REF>` modifies requirement-mapped production files while tests do not pass or runtime coverage misses the changed lines (`--baseline <REPORT_JSON>` supported for stale baseline context).
  - Updated `ReportDiff` (`compare_reports`, terminal, Markdown, SARIF, `codeproof explain CP014`) with `invalidated_requirements`.
- **Expanded 80-Case Dev Benchmark & v0.7 Test Suite (`src/bench.rs`, `tests/v07_isolation_and_polyglot_tests.rs`)**:
  - Expanded `bench --suite dev` from 60 to 80 cases (adding 10 Go/Java `CP009`/`CP012` defective cases and 10 Go/Java clean controls), while preserving the locked 60-case `regression` tier at 100%/100%.
  - Registered `CP-26`–`CP-30` in `codeproof.toml` with live Node.js per-test coverage, cross-file TS helpers, Go/Java data-flow, `CP014` git-diff invalidation, and container hardening tests.

## [0.6.0] - 2026-12-06

### Added (Depth, Coverage-Guided Mutation, Contracts & Cryptographic Signing)
- **Polyglot Assertion Data-Flow & Mock-Hiding Rule `CP013` (`src/dataflow.rs`, `src/analyzer/mod.rs`)**:
  - Extended conservative intraprocedural reaching-definitions (`CP009`, `CP012`) to **Rust** (`#[test]`, `&mut`/receiver-method tainting, `let _ = ...`, `assert*!`) and **Python** (`def test_*`, `with pytest.raises(...)`, `assert`/`self.assert*`).
  - Added `CP013` (`CriticalBehaviorHiddenBehindMocks`) detecting TS/JS and Python tests that mock/patch target modules (`vi.mock`, `jest.mock`, `@patch`, `monkeypatch.setattr`) and assert mocked values with zero unmocked production evidence.
- **Native Node.js V8 Coverage (`src/runtime.rs`)**: Added `parse_v8_coverage_json` supporting `NODE_V8_COVERAGE` directories and `.json` files with outermost-to-innermost byte-range painting so uncovered child blocks clear parent spans accurately.
- **Coverage-Guided & Two-Stage Fast-Fail Mutation Testing (`src/mutation/mod.rs`)**:
  - Prioritizes mutants on runtime-executed lines (`coverage_guided`, `prioritized_covered_candidates`) before `max_mutants` truncation.
  - Runs Stage 1 per-test fast-fail kills on `PerTest` execution graph edges with Stage 2 full-suite fallback (`--full-suite` disables fast-fail; `fast_fail_kills` recorded on `MutationSummary`).
- **CLI & SQLite Behavioral Contract Adapters (`src/contracts/cli.rs`, `src/contracts/sqlite.rs`)**: Added `CliContractAdapter` (`kind = "cli"`) and workspace-confined read-only `SqliteContractAdapter` (`kind = "sqlite"` via `sqlite3 -readonly -json`).
- **Ed25519 Cryptographic Signing & Verification (`src/artifact.rs`, `src/main.rs`, `src/mcp.rs`)**: Added `codeproof keygen`, `verify --sign-key <PRIV.pem>`, `check-proof --verify-key <PUB.pem>`, `ArtifactSignature`, and MCP `verify_proof(verify_key=...)` using OpenSSL Ed25519, rejecting tampered + rehashed artifacts.
- **Expanded 60-Case Dev Benchmark & Depth Test Suite**: Expanded `bench --suite dev` from 40 to 60 cases (30 defective + 30 clean controls across 7 languages) and added `tests/v06_depth_tests.rs` (`@req(CP-21)`–`@req(CP-25)`).

### Fixed
- **Mutation `looks_like_infra_error` False Positives (`src/mutation/mod.rs`)**: Added `has_test_failure_signal` so failing test assertions mentioning `"no such file or directory"` are classified honestly as `MutantStatus::Killed` rather than `InfraError`.

## [0.5.0] - 2026-12-06

### Added (Behavioral Intelligence)
- **Runtime Coverage & Execution Graph (`src/runtime.rs`)**: Added LCOV (`*.info`), Istanbul/Vitest (`coverage-final.json`), and explicit per-test JSON coverage parsers via `--coverage <PATH>`. Builds `ExecutionGraph` preserving honest `AggregateOnly` vs `PerTest` attribution, and emits `CP010` (`RequirementCodeNeverExecuted`) and `CP011` (`CriticalBranchNotExercised`).
- **TypeScript/JS Intraprocedural Data-Flow Analyzer (`src/dataflow.rs`)**: Conservative reaching-definitions provenance tracking (`ProductionDerived`, `LocalPure`, `Unknown`) detecting `CP009` (`DisconnectedAssertion`) and `CP012` (`IgnoredProductionReturn`) while handling async/await, destructuring, `.rejects`/`.toThrow()`, callback captures, and local pure closures, with abstention on unresolved helpers.
- **Requirement-Scoped Evidence Policies (`src/config.rs`, `src/verifier.rs`)**: Added `[requirements.evidence]` (`runtime_required`, `min_line_coverage`, `min_branch_coverage`, `min_mutation_score`, `min_conclusive_rate`, `min_evaluated_mutants`, `require_contracts`) plus per-requirement `RequirementCoverageEvidence`, `RequirementMutationEvidence`, and `contract_results`.
- **Behavioral Contract Engine (`src/contracts/`)**: Added `ContractAdapter` trait and zero-dependency HTTP/1.1 `HttpContractAdapter` behind opt-in `--run-contracts`, `ExecutionPolicy`, loopback-only defaults, bounded 1 MiB response reads, chunked decoding, JSON field assertions, and secret redaction.
- **Three-Tier CodeProof Bench (`src/bench.rs`)**: Locked 60-case `regression` tier, added 40-case `dev` tier and `--suite heldout --corpus <FILE.json>` loader, per-language metrics, false-verification rate, and 95% Wilson score confidence intervals (`wilson_ci_95`).
- **Schema v0.5.0, CLI, SARIF & MCP**: Added `Confidence` on findings, SARIF rules `CP009`–`CP012`, terminal/markdown/HTML coverage and contract views, CLI flags `--coverage`, `--run-contracts`, `--contract-base-url`, `--allow-remote-contracts`, `--suite`, `--corpus`, and MCP tools `check_dataflow` and `run_contracts` (9 total tools).
- **v0.5 Test & Doc Suite**: Added `tests/v05_behavioral_tests.rs` (`@req(CP-16)`–`@req(CP-20)`), registered `CP-16`–`CP-20` in `codeproof.toml`, and created `docs/V0.5_AUDIT.md`, `docs/V0.5_TEST_REPORT.md`, `docs/RUNTIME_EVIDENCE.md`, `docs/DATA_FLOW_ANALYSIS.md`, `docs/CONTRACT_SPEC.md`, `docs/BENCHMARK_METHODOLOGY.md`, and `ROADMAP.md`.

### Fixed (Self-Verification Discoveries)
- Fixed `try_extract_js_test` in `src/analyzer/js_ts.rs` to inspect preceding comment siblings on wrapping `expression_statement` nodes so `// @req(...)` comments above `test(...)` are extracted reliably.
- Fixed `normalize_coverage_path` in `src/runtime.rs` to handle macOS `/var/` vs `/private/var/` canonical paths.
- Fixed `copy_project_to_workspace` in `src/mutation/mod.rs` to skip only heavy VCS/build directories (`default_excludes()`) rather than user AST-scan excludes (like `fixtures/**`), preserving runtime test fixtures inside mutation sandboxes.

## [0.4.0] - 2026-12-05

### Fixed (Verification Integrity & Audit Remediations)
- **Strict 6-state evidence semantics** (`EvidenceStatus::{Verified, Failed, Weak, Inconclusive, NotTested, NotApplicable}`) and 3-state `Verdict::{Pass, Fail, Inconclusive}` (exit code `3` on `Inconclusive`): absent tests (`--skip-tests`), zero-test runs (`running 0 tests`), and missing mutation runs when `min_mutation_score` is set can no longer silently pass or mark requirements `Verified`.
- **Honest mutation scoring**: zero candidates return `conclusive_score_pct: None` (never `100.0%`); timeouts, compile errors, and infra errors are excluded from `killed` and tracked via `conclusive_score_pct` + `conclusive_rate_pct` alongside `eligible_candidates`.
- **AST fixes uncovered by CodeProof Bench**: fixed Python `except_clause` body lookup (`CP005`) and JS/TS chained mock call double-counting (`jest.fn().mockReturnValue(...)`, `CP008`).
- **Precise requirement matching**: path-boundary/glob file matching (`path_matches_spec`) and bounded test `[line, end_line]` finding correlation.

### Added (Security, Reproducibility & Benchmarking)
- **Execution security (`src/exec.rs`, `src/runner.rs`)**: `ExecutionPolicy::{StaticOnly, TrustedLocal, Isolated}` (explicitly refusing unimplemented `Isolated` instead of faking sandbox claims), `env_clear()` with safe toolchain allowlist, Unix process-group termination (`kill(-pgid, SIGKILL)`), 1 MiB per-stream bounded output capture, and secret redaction.
- **Cross-mutant cleanup & dependency-aware cache**: cleans test-created side-effect files between mutants, validates baseline tests in every worker workspace, caches only conclusive outcomes (`Killed`/`Survived`), and includes `config_digest`, `dependency_digest`, and `env_fingerprint` in cache keys with atomic writes.
- **Reproducible `ArtifactManifest`**: captures full 40-char git commit, dirty flag, config digest, dependency digest, toolchain metadata, and explicit `"unsigned_sha256_integrity_only"` authenticity note.
- **MCP containment**: `--allow-root` canonical path enforcement and `--read-only` flag on `codeproof mcp`.
- **CodeProof Bench (`codeproof bench`)**: 60-case labeled static benchmark (30 defective + 30 clean controls) reporting per-rule Precision, Recall, and F1.
- Documentation suite: `docs/V0.4_AUDIT.md`, `docs/EVIDENCE_MODEL.md`, `docs/THREAT_MODEL.md`, `docs/ARTIFACT_SPEC.md`, `docs/BENCHMARKS.md`, `SECURITY.md`.

## [0.3.0] - 2026-12-05

### Added
- **Content-addressed mutant cache** (`src/cache.rs`): caches mutant outcomes keyed by `SHA-256(mutant + source_tree_hash + test_command)` in `.codeproof/cache.json` (`--no-cache` to bypass).
- **Requirement auto-discovery** (`codeproof discover`): infers `[[requirements]]` from public/exported module symbols and matching tests across all 7 languages (`--format toml|json|terminal`, `--write`).
- **AST complexity & quality metrics** (`src/metrics.rs`): reports cyclomatic complexity hotspots and test assertion density inside `VerificationReport`, terminal, and HTML outputs.
- **Developer DX commands**:
  - `codeproof watch`: polls repository changes and re-runs verification automatically (`--max-cycles` for bounded runs).
  - `codeproof doctor`: checks `codeproof.toml`, `git`, stack test tools, and active tree-sitter grammars.
  - `codeproof explain <RULE|all>`: prints rule severity, suppression syntax, and bad/good code examples (`CP001`–`CP008`, `CP101`).
- **7th MCP tool**: `discover_requirements` exposed in `codeproof mcp`.
- Open-source documentation: `CONTRIBUTING.md`, `CHANGELOG.md`, and `examples/github-action.yml`.

## [0.2.0] - 2026-12-05

### Added
- **Go & Java support** (`src/analyzer/go.rs`, `src/analyzer/java.rs`, Go/Java mutation operators).
- **Deeper detectors**: `CP007` Hardcoded Secrets, `CP008` Excessive Mocking, and inline suppression comments (`codeproof:ignore` / `codeproof:ignore[<kind>]`).
- **Git-diff scoping** (`--diff <REF>` via `src/git_diff.rs`) and **parallel mutation workers** (`--jobs N`).
- **SARIF 2.1.0** (`--format sarif`) and **single-file HTML dashboard** (`--format html`).
- **Proof integrity & regression gates**: `codeproof check-proof`, `codeproof compare`, and MCP tools `verify_proof` + `suggest_fixes`.
- Polyglot showcase fixture (`fixtures/demo-polyglot`).

## [0.1.0] - 2026-12-05

### Added
- Initial Rust CLI and MCP server supporting Rust, TypeScript/TSX, JavaScript, and Python AST integrity scanning, requirements traceability (`codeproof.toml`), isolated mutation testing, and SHA-256 proof artifacts.
