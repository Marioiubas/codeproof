# CodeProof Evidence Model (v0.4.0)

CodeProof separates **what evidence was collected** from **whether policy gates passed**, and never treats missing or inconclusive checks as passing.

## 1. Six-State Requirement Evidence (`EvidenceStatus`)

| State | Meaning |
| --- | --- |
| `Verified` | Static checks passed, mapped active tests >= `min_assertions`, runtime tests executed and passed (>0 tests), and any mapped mutation run produced conclusive kills with 0 survivors. |
| `Failed` | An observed defect or failure occurred: blocker static finding (`PlaceholderImpl`, `HardcodedSecret`), all mapped tests skipped, fewer assertions than `min_assertions`, or baseline test failure. |
| `Weak` | Runtime tests passed, but surviving mutants or non-blocker findings (`SwallowedError`, `ExcessiveMocking`) exist in mapped files. |
| `Inconclusive` | Runtime tests timed out or executed 0 tests, or mapped mutation candidates produced 0 conclusive outcomes. |
| `NotTested` | No tests matched the requirement, or runtime test execution did not run (`--skip-tests` or missing `test_command`). |
| `NotApplicable` | Configured requirement does not apply to the target policy. |

**How strong the evidence is.** A `Verified` requirement is `traced` when the suite passed and its output names no test, `tested` when each mapped test was seen to run and to pass, and `confirmed` when mutants or behavioural contracts showed that the tests can fail. `verify` accepts each of them unless `min_evidence_level` asks for more. A gate with strict acceptance counts a requirement from `tested` on (1.0.0-rc.11): [EVIDENCE_INTEGRITY.md](EVIDENCE_INTEGRITY.md#requirements-that-count).

**When 0 tests ran** (1.0.0-rc.6): when the runners say so, and nothing in the output says that some test ran. Known are, among others, Cargo and nextest, Go, pytest and unittest, Node's own runner, Mocha, Jest, Vitest, Deno, Bun and Playwright, Maven and Gradle, Minitest, test-unit and RSpec, PHPUnit, .NET, CTest and GoogleTest, XCTest and Swift Testing, and ScalaTest. A run in which every test was skipped counts as none where the runner says how many ran. Older versions of unittest do not: `Ran 1 test`, `OK (skipped=1)` can be one skipped test, or one that ran beside a skipped class. Only an explicit zero counts: many set-ups print no numbers (`mvn -q`, a silent reporter, a wrapper script), and then the exit code is the only evidence, which the report says with `traced`. A results file (`[project] results`) that lists a test that ran is believed over the console, and one in which none ran counts as a zero, unless the console says that some did (1.0.0-rc.7).

Since 1.0.0-rc.7 these are zeros too:

- **A run that only lists, compiles or plans.** By the output (`1 test collected`, `Executable unittests …`, `:test SKIPPED`), or by the command: `pytest --co`, `jest --listTests`, `go test -c`, `cargo test --no-run`, `gradle test --dry-run`, `mvn -DskipTests`, `ruby -c` and the like. The command counts only if every part of it does no more than that; beside anything else, known or not, the output decides. After `gradle build -x test` a task that is not known to only build (`smoke`) may have run tests, so then no zero is claimed. If the output then says that a test passed, that is believed, but for `mocha --dry-run`, `rspec --dry-run`, `go test -list` and `go test -exec true`, which say so of tests that they did not run.
- **A file that the command reads, where one key says plainly that nothing runs** (1.0.0-rc.9). There are two:
  - `addopts` of pytest (`pytest.ini`, `pytest.toml`, `pyproject.toml`, `tox.ini`, `setup.cfg`). If several files may configure the run, all of them have to say so, and none is asked if the command names its own (`-c`, `-o`, `--rootdir`). `PYTEST_ADDOPTS` counts if the command itself sets it.
  - The scripts of `package.json`, for npm, pnpm and yarn, with `pre` and `post` around them. A script that starts nothing (`true`, `echo ok`, `exit 0`) ran no test.

  If the test command of `codeproof.toml` is itself nothing but `true` or `echo`, that is believed.
- **make that had nothing to do** (1.0.0-rc.9): `make: 'test' is up to date`, `Nothing to be done for 'test'`, in any language of make, and the same of Task. The command may hold nothing but such calls and words that start nothing (`cd`, `echo`), and each goal of each call needs its own answer; else the output decides. What a `make` that make started says (`make[1]: …`) is an answer too, but only if nothing else was printed. A target that is a file or a directory is not run a second time: declare it `.PHONY`, or use `make -B`. On the command line, `-n`, `-t` and `-q` run nothing.
- **Cargo that started no test** (1.0.0-rc.9): a build that finished and no test binary after it (`[lib] test = false` and `doctest = false`), if the command does nothing else but `cargo build`, `check`, `clippy` or `fmt`.
- **`node --test` with only the results of files.** Node reports a file as passed when its filter left out every test in it. If the file, or a file beside it that it imports `test`, `it`, `describe` or `suite` from, takes them from `node:test`, and no test of its own is in the output, none ran. A script of plain assertions still counts, and so does a file in which a test may be called as the file is: its name, `__filename`, `import.meta` or `process.argv` stands in it. The `dot` reporter prints no names, so there it cannot be told.
- **The middle of a long output.** Of each stream the first and last 512 KiB are kept, and what lies between is read for whether tests ran, up to 64 MiB of each stream. If there is more, no zero is claimed, since what was not read may hold a test that ran.

The runner's own sum decides. A single line that says `ok` counts only where there is no sum, and never if it is that of a suite or of a test marked `TODO`. A summary that no known runner writes (`5 passed`, `0 skipped`, each on a line of its own) says nothing.

A runner that prints nothing at all, or writes its results only to a file that is not in `[project] results`, cannot be judged by this.

**Limits.** What a run without tests says only in a language, or in files that overrule each other, is not interpreted. If nothing in the output tells, such a run is believed:

- A `Makefile` is not read: a recipe that does nothing (`@true`, `@echo ok`, one that is commented out), `MAKEFLAGS += -n`, a `SHELL` that runs nothing, `PYTEST_ADDOPTS` that it exports. Nor is `MAKEFLAGS` in the environment. `make -s` does not say that it had nothing to do, and a recipe `$(MAKE) -C docs test` without `@` is printed, which counts as other output beside the answer of that `make`.
- Shell scripts (`sh ci.sh`), also if `make` or pytest in them had nothing to do or only listed, unless the output shows the list.
- Aliases and runners of Cargo in `.cargo/config.toml` (`tt = "test --no-run -q"`, `runner = "true"`).
- Options in `.mocharc`, `.rspec`, `.proverc`, `.mvn/maven.config`, `.npmrc`, `GOFLAGS`, and in the configuration of cucumber, behave, nose, tox, nox, just, Task, Gradle, Jest and Vitest. On the command line the options that such a runner has for it count (`--dry-run`, `-DskipTests`), but not `--script-shell` and `--ignore-scripts` of npm, nor variables such as `npm_config_script_shell`.
- Files above the project's directory, such as a `pytest.ini` over a member of a workspace, and words that are not plain (`$RUN`).
- A command that only builds (`cargo build`), or runs a file without tests in it.

The other way round, one run is refused that may have tested something: a recipe that starts a `make` with nothing to do for a goal of the same name, and beside it tests that print nothing at all. Let the tests print something.

**Tests that are expected to fail** (1.0.0-rc.9). A mapped test that failed as it was expected to is no evidence: the requirement is `NotTested` and says which test it is, also when the run is green. Known are pytest's `xfail` (as a mark on the test, its class or its file, in every row of its table, or as a call), `expectedFailure` of unittest, `failing`, `fails`, `expectFailure` and `test.fail()` of Jest, Vitest, Node and Playwright, and `@ExpectedToFail` of JUnit Pioneer. A test that passed although it was expected to fail counts as passed, one such row among others that pass changes nothing (in pytest, a subtest of such a test can have failed: [RUNTIME_EVIDENCE.md](RUNTIME_EVIDENCE.md)), and Rust's `#[should_panic]` is an ordinary test. `pytest -q` prints how many tests failed as expected and not which: if a mapped test can be one of them and nothing shows it, the requirement is `Inconclusive`; use `pytest -v`, `-rx` or JUnit XML in `[project] results`. If a hook may have marked it, and other marks may as well account for the number, that is a limitation in the report. A mark under a condition (`xfail(sys.platform == "win32")`) counts by what the run says, and for the runners that say nothing of it, it does not count. So does `test.fail()` in a hook of Playwright, which is under a condition here. Node 22 ignores `expectFailure`, and later versions know it: such a test counts as failed if the output says so (`# EXPECTED FAILURE`).

**`files` of a requirement that match nothing** (1.0.0-rc.9). Findings in the code count for a requirement by its `files`, so without a match there is nothing to find, and renaming a file made a pass of a failure. If no pattern matches a file in the project, one that git ignores included, the requirement is `Inconclusive`; if only some do not, it says which. A pattern is a file, a directory, `.` for all, or a glob with `*`, `?`, `[ab]` or `{a,b}` (the last two also mean a file of that very name). Of what git ignores, at most 200,000 files and directories are looked at: begin the pattern with the directory if the reason says that not all was.

**A command that exits 0 although tests failed** (1.0.0-rc.10). `|| true`, `| tee`, `; echo`, `-` in a Makefile, or `testFailureIgnore` of Maven hide the exit code of the runner. Then its own last sum and the results files decide, the same for `verify`, `evidence`, `compare` and `remote`:

- A mapped test that the results name as failed: the requirement is `Failed`. A pass of the same name beside it changes nothing: that is another configuration, another row, or a second test with that title.
- Another test that failed, or failures that are only counted (`1 failed, 1 passed`, `1 error in 0.05s`): `INCONCLUSIVE`, with the test or the line. Let the command keep the exit code of the runner.
- A run that began and has no sum crashed, or a filter (`| head -5`, `| grep -v`) cut its last lines off: `INCONCLUSIVE`. The same for `BUILD FAILURE` and `BUILD FAILED`. The sum of a later run makes no crash good.
- A runner that is known, whose exit code the command hides (`||`, `;`, a pipe without `pipefail`) and that printed no sum: `INCONCLUSIVE`, since nobody would know if it crashed (`python3 test_a.py || true` with a module that cannot be imported). A complete results file of this run stands in for the sum, if the command starts nothing else. What stands before a runner (`timeout 300`, `nice`, `sudo`, `poetry run`, `python3 -u -m`), `{ …; }` and `bash -c "…"` are read through. Not hidden is an exit code that is passed on: by `set -o pipefail`, `|| exit 1`, `exit ${PIPESTATUS[0]}`, or `rc=$?; …; exit $rc`. Behind `| tee log`, `$?` is that of `tee`.
- A failure is only taken back by what shows that this test was run again: the runner's own mark (`RERUN` of pytest-rerunfailures, `flaky` of nextest and Playwright, `flakyFailure` in a results file), or a command that does nothing but repeat a runner with the same settings (`pytest || pytest --lf`), which the report notes. Gradle's test-retry marks it with `mergeReruns = true`. No rerun is what cannot be told from another run: a loop, a `sleep` between the tries, other options or settings, a script that is started twice, `;` in place of `||`.
- What was expected to fail (`xfail`, `todo`) is no failure, and nor is a line of a log.

Whose sum it is, the command tells. Where it starts one runner that is known (`pytest`, `npm test` with `jest` in it, `python test_a.py`), a sum of another one is printed by a test. A complete results file of this run then stands in for a runner that prints no sum; it never outweighs a red one. Of runners that print one sum for each package or binary (Cargo, Go, Maven, Gradle) each counts. Where it is not known what is started (`make test`, `sh ci.sh`), **every** sum counts, also one that a test may have printed, unless it stands between the first and the last line of a run of pytest or Cargo, in an open test of Go, or in a class of Maven: name the runner itself in `test_command`.

There is no setting for a quarantined suite (`pytest quarantine || true`): run it in a step of its own, outside the test command. An exit code other than 0 is a failure as before. Not judged:

- a runner that prints no sum and names no failure (a silent reporter), also if it crashed, where the command does not show that its exit code is hidden: in a script or a Makefile (`make test`, `sh ci.sh`), which are not read, in an `if` or a loop, behind `!`, `$(…)`, `xargs` or `find -exec`, or behind a program that is not known to start another one; and the command that collects coverage;
- a runner whose sum is not known: Ginkgo, gotestsum, WebdriverIO, Cypress, sbt, Flutter, Pester, Catch2, Zig, Foundry, and .NET in another language than English and German (its new test platform: than English);
- two runs whose lines are mixed (`make -j`): a red sum between the first and the last line of another run is taken for one that a test printed;
- a run that began before the part that is left out of a very long output, and crashed in it.

**Names in `tests` that match nothing** (1.0.0-rc.10). Each entry that no test has is told, as a limitation. The requirement is `Inconclusive` only if the runner named every test that it ran and this one is not among them: the command starts one runner that is known, and that names the tests that pass (`pytest -v`). Even then it is only a limitation if the entry may be something else (a glob, a path, `file::name`, an id such as `AUTH-01`, a tag or a marker, the title of a suite), if a test makes its name when it runs, or if the entry stands in a file that is not analysed, such as one in another language, one of a workspace member, or `cases.json`. Without the names, no source shows that a test is gone: a macro, `setattr` or a table may make it.

**Limitations** of a requirement, and those of the report that are about this project, stand in every output: terminal, Markdown, HTML, SARIF (as notes), `compare`, the reasons of converted evidence (`Limitation: …`), and the warnings of the gate and its decision (1.0.0-rc.10). They change no verdict. What is true of every report is in the JSON only.

## 2. Three-State Policy Verdict (`Verdict`) & Exit Codes

- `PASS` (**exit `0`**): `threshold_failures` is empty AND `inconclusive_gates` is empty.
- `FAIL` (**exit `1`**): At least one observed failure in `threshold_failures` (failed baseline tests, blocker findings above max threshold, conclusive mutation score below `min_mutation_score`, or `Failed`/`Weak` required requirement).
- `INCONCLUSIVE` (**exit `3`**): No observed failures, but at least one required gate lacks conclusive evidence (e.g., `--skip-tests` when requirements exist, `min_mutation_score` configured without `--mutate` or with 0 conclusive mutants, zero-test baseline run, or a test command that exits 0 although its runner reports failures, or hides the exit code of one that prints no sum).
- Error (**exit `2`**): Invalid CLI arguments, missing config file, blocked `ExecutionPolicy`, or internal I/O failure.

## 3. Orthogonal Mutation Metrics

For `K` killed, `S` survived, `T` timeouts, `C` compile errors, and `I` infrastructure errors across `N = K + S + T + C + I` executed mutants:

$$\text{Conclusive Score} = \begin{cases} \text{None} & \text{if } K + S = 0 \\ \frac{K}{K + S} \times 100\% & \text{otherwise} \end{cases} \qquad \text{Conclusive Rate} = \begin{cases} \text{None} & \text{if } N = 0 \\ \frac{K + S}{N} \times 100\% & \text{otherwise} \end{cases}$$

**Tests that share a port** (1.0.0-rc.7). With several `--jobs` (the default), copies of the suite run at the same time. When a run fails and says that a port is in use, the code as it is and then the mutant are run again with nothing else running: if the code as it is fails too, the mutant is an infrastructure error, and otherwise what the mutant does alone counts. A suite that turns out to need one port is run one copy at a time from then on. Other things that copies can share (a database, a file in a fixed place) are not recognised: use `--jobs 1` for such a suite.

Mutation summaries also report `eligible_candidates` (full AST population before `--max-mutants` sampling) alongside `selected_candidates` and `tested`.
