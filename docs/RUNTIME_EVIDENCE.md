# Runtime Evidence & Execution Graph (`v0.7.0`)

`src/runtime.rs` ingests or collects runtime line and branch coverage into `VerificationReport.runtime_evidence` and builds a test-to-code `ExecutionGraph` without fabricating per-test attribution when only aggregate coverage exists.

## Automated Collection (`--collect-coverage`)

1. **Configured `[project].coverage_command`**: Executes the configured coverage generator under `ExecutionPolicy` and loads `[project].coverage_path` (or auto-discovers `coverage/lcov.info`, `coverage/coverage-final.json`, `lcov.info`, `coverage/`).
   Only a report that the command wrote is used (1.0.0-rc.5). Those that were there before, committed or left by the test run, are set aside while it runs, and put back if it writes none or is interrupted. They stay on disk in `.codeproof/aside/`, so that the next run can put back what a killed one left (1.0.0-rc.6). Two such runs in one directory would mix their reports: the second ends with an error. So the command must write its report itself: one that only converts the report of the test run does not find it, and the error says so.
2. **Native Node.js Per-Test `NODE_V8_COVERAGE` Collection**: When `[project].coverage_command` is omitted on a Node.js JS/TS project, CodeProof runs each active test individually with `node --test --test-name-pattern=^<test>$ <file>` and an isolated temporary `NODE_V8_COVERAGE` directory:
   - Emits genuine `CoverageAttribution::PerTest` (`runtime_per_test`) edges per `(requirement, test, target_file)` in `ExecutionGraph`.
   - Unions all raw V8 JSON spans through `parse_v8_coverage_json` for exact aggregate line and branch coverage (`source_format = "node_v8_per_test"`).
   - A test whose name is put together when it runs (`` `adds ${x}` ``) is not found by this: the report names it, and if no test ran at all, there is no coverage, so a requirement with `runtime_required` is not verified (1.0.0-rc.9). If others ran, what they cover counts, for that requirement too. `coverage_command` can measure such tests.
   - Enables two-stage fast-fail mutation testing without custom reporters or hand-authored per-test JSON files.

## Supported Pre-Generated Coverage Formats (`--coverage <PATH>`)

1. **Native Node.js V8 Coverage (`NODE_V8_COVERAGE` directory or `.json`)**: Parses V8 script ranges outermost-to-innermost so uncovered child blocks (`count == 0`) clear outer spans (`AggregateOnly`).
2. **LCOV (`*.info`)**: Parses `SF:`, `DA:`, `LF:`/`LH:`, `BRDA:`, and `BRF:`/`BRH:` (`AggregateOnly`).
3. **Istanbul / Vitest (`coverage-final.json`)**: Parses `statementMap`/`s`/`l` and `branchMap`/`b` (`AggregateOnly`).
4. **Explicit Per-Test JSON (`attribution: "per_test"`)**: Preserves `CoverageAttribution::PerTest` edges directly.

What a report counts for (1.0.0-rc.5):

- **Files inside the project only.** An absolute path outside the verified directory is ignored, so a report of a whole monorepo can be used for one package. A relative path is taken to be relative to the project: do not concatenate the reports of several packages.
- **Lines that exist.** A line beyond the end of its file that a report calls executed counts for nothing, with a warning: the report is about another version of the file. One it calls missed still counts as missed.
- **V8 offsets** count UTF-16 units, as V8 does, so text outside ASCII moves nothing.
- **A file that a loader rewrote** (1.0.0-rc.6): `tsx` and Node's `--experimental-transform-types` give V8 another text than the file's, and V8 counts in that one. Node keeps the lengths of its lines and its source map beside the coverage. Where the text differs, the counts are mapped back through the map, and without a usable map the report is an error. Lines within one token, as of a template string or a text in JSX, are not in a map: in code that did not run they count as missed. A loader that keeps no source map (`jiti`, `@swc-node`) is noticed by the length of the script that V8 measured, which is not that of the file, and is an error too (1.0.0-rc.7; before, the counts went to the wrong lines). For such a loader use a tool that instruments the source itself, such as `nyc` or Vitest's `istanbul` provider. An LCOV report from `c8` is no way out: `c8` reads the same V8 data and has the same wrong lines, and nothing in the report shows it.
- **A directory without a coverage document** (`coverage/` with an HTML report, say) is an error that asks for `coverage_path` (1.0.0-rc.6), not a measurement of 0 lines.
- **A line counts as executed when any code on it ran**, as in other coverage tools. Of `export const fee = (n) => n * 3;` the declaration runs when the file is loaded, also if `fee` is never called. A mutation run tells the two apart.

## Which test a result is about (`1.0.0-rc.7`)

A requirement is refused on proof only: the results say that its test or subtest was skipped or did not run, or the source shows that it checks nothing. What CodeProof cannot identify is not held against it, with one exception: a pass of which something else in the project can be the source credits no test (below). The valid tests that are known to be refused all the same are listed below.

### A result is credited by what it is, not by how well it fits (`1.0.0-rc.9`)

A pass credits a test only when nothing else in the project can have made it, going by what the result itself says: its file, package, module, class and suites. Tests that are not in the list, titles that are only known when the tests run, and other tests of the test's own file all count. When several can have made it, it credits none of them: the requirement is inconclusive, never failed, and the reason says what is in the way and what helps. Two passes under one name can be one test that ran twice, so results are never counted. In JUnit XML, `file` or `classname` names the file or class (for jest-junit, set `addFileAttribute`).

- **A path** can be that of every file of the project whose path ends in it. A test has the credit when one such file is left. Two things can leave others out: the command, and the other paths of the same run. The command: a report that says `tests/test_store.py` is of the file at the root when the command starts the runner there in plain words (`pytest tests`), and of `svc/tests/test_store.py` when it says `cd svc && pytest`. A start that the command does not say in plain words leaves out nothing: `make`, `npm test`, a script of any kind (`sh ci.sh`, `python3 run.py svc pytest`), `bash -c`, `pushd`, a loop, `xargs`, `cd $DIR`. Whether the package has a configuration of its own makes no difference. In a report, a package that a plain command names (`pytest svc`), or that a pattern can give (`*/tests`), counts beside the root, since pytest writes these paths from the directory of the configuration that it used. On the console pytest prints a test outside its `rootdir` as if it were inside, so what several arguments or a pattern give is told apart only when the output has the line `rootdir:` with the root of the project. A path of another machine (`/ci/svc/tests/test_store.py`, from a container) is the file of its longest end that exists; when that is `tests/test_store.py` and a package has such a file as well, it can be either, since the package can have been put there alone. When a path can be of several files, it is of none: start the runner in the command itself, run each package by a command of its own, or have the paths start at the root.
- **The paths of one run** start in one directory, also when the command does not say in which. When every path that the run reports leads to a file from one directory only, each is that file: `make test` that reports `tests/test_store.py` and `services/pay/tests/test_store.py` ran at the root. When a run reports only paths that are in several directories, or one that is not there, this says nothing. It has to be certain what one run is: on pytest's console from `test session starts` to the last line, with `rootdir:` as the root of the project and as many passed tests as that line counts (so not with `--no-header`, and not when two runs print at once); in a report, a file as pytest (`junit_family=xunit1`), jest-junit (with the attribute `file`) or mocha-junit-reporter write it. A report that a tool merged from several, or that another program writes, is not taken for one run, unless the tool also adds up the counts as the writer does: give CodeProof the single reports. `rootdir:` alone does not say where pytest was started: with a configuration at the root it is the root for a package, too.
- **What is not seen here.** The start is looked for only in directories whose tests CodeProof sees. When a script starts the runner in one that Git ignores, in a copy outside the project, through a symbolic link, or where a test file was deleted since, a visible test at the same path can get the credit. A repository that lies on another machine in a directory that is called like one of its packages can be taken for that package. And a script that runs the tests at the root and again in a package leaves a root test with a twin there inconclusive. Start the runner in the command itself.
- **With node's `spec` reporter,** a test with subtests whose title is a constant or a template is reported as "never observed running" when several skipped tests have the same title. Write the title out, or give the test one of its own.
- **A JavaScript result without a file** is a test's when no other call of the project can have its title in its suites. In the test's own file that is a second call, a row of a loop or of `each`, a constant, or a function that makes tests; the same goes for every other file. A title that is computed counts only when its own value can be that: what else the file does, a request or a command, is no reason. Under TAP a suite has a line like a test with subtests, and node writes the `type` of each below it. In TAP without it, a test with subtests whose title a `describe` of the project has is not credited. Two files with suites of different names are told apart, and so are results that name their file.
- **An inherited test** is found by following the bases of the class that the result names, one import after the other: through `from a.b import C`, relative imports, `import a.b as x`, packages that pass a name on and `import *`, and in Java, Kotlin and C# by package and import. A class of the same name elsewhere is another class. A class is never taken for the module that it is in.
- **A Rust test** is in the file that the crate declares for its module: `mod x;`, `#[path]`, every `cfg_attr(…, path = …)`, `include!`, with `test`, `unix`, `windows` and `target_os` worked out for the machine. A file that no declaration leads to has no results. When a macro can have declared it, the result is no proof.
- **A Go result** without its package, or with only the last part of it, is a test's when no other package has a test of that name.
- **A skip** that names the test is made up for only by a pass of the same test: in a second run, or in a class that inherits that very method. A pass of another class with a method of that name, from a mixin for example, makes up for nothing. This holds where a runner prints a line for each test, as `unittest -v`, Django and `minitest -v` do, and in reports.

### One name with a skip and a pass in one run (`1.0.0-rc.10`)

Within one run of one suite, a name that has both a skip and a pass credits nobody, whatever the source says. A row of a table that is called `refunds()`, a test in a loop, a `@DisplayName` that a case has too, or tests that a package makes can have made the pass, and the results cannot say it. The requirement is inconclusive: give the test and the cases beside it names of their own. When nothing under that name was skipped, a plain test beside such cases keeps its credit.

One run of one suite is: a `<testsuite>` element of JUnit XML with the results directly in it; in TRX, CTRF and the JSON of RSpec and Jest, the results of one class or file in one report; on the console, one block of TAP, one package of Go up to the line that ends it, one binary of Cargo. A skip in one report or element and a pass in another are two tasks or two runs (`gradle test integrationTest`, a second `pytest --lf`), and the pass counts as before. Results that are in no suite and name neither class nor file, such as those of node outside a `describe`, are told apart by the source, as above. When a test is known by two names (`adds` and `@DisplayName("sum")`), a skip under one and a pass under the other in one suite are a skip and a pass of it.

This also refuses some valid work: a report that merges the runs of several projects or browsers into one `<testsuite>`, in which a test was skipped in one of them, and a test of pytest that has the same name in the report as a subtest of it that was skipped.

### Cases that a report numbers (`1.0.0-rc.10`)

Gradle writes the cases of `@ParameterizedTest` and `@RepeatedTest` without the method: `[1] 2`, `repetition 1 of 3`, with the class that ran. They are credited when they show that each such test of the class ran: at least as many first cases (`[1]`) passed as it has of these tests, with those of its bases. When a first case was skipped, nobody can say of which test, and each of them is inconclusive. A later one that was skipped (`[2]`) changes nothing, as each test has a case that passed. `{displayName}` in the name tells them apart: `junit.jupiter.params.displayname.default = {displayName} [{index}] {argumentsWithNames}`, `@RepeatedTest(value = 3, name = "{displayName} {currentRepetition}")`. `adds()` and `adds(int)[1]` in one class are two tests.

### A tag on a row (`1.0.0-rc.10`)

A tag above a row of a table is about that row: `[InlineData]`, `[TestCase]`, `[DataRow]`, `#[case]`, `#[test_case]`, a text of `@CsvSource`, `arguments(…)`, an element of the list of `each`. That is the next row below it: blank lines, comments, `#if` and attributes that give no values can stand between them (1.0.0-rc.11). A tag above something among the rows that is not read as one, as `row(5, 0),`, keeps the credit of the test with a remark. The row is not verified when the row is marked as skipped (`Skip = "…"`, `Ignore = "…"`, `ignore`), or when the results name it as skipped, by its values (`Doubles(n: 2, w: 5)`), its name, or the number that rstest (`case_2`) and test_case (`test_case_2_part`) give it; under Gradle, which leaves the name of the test out, by the values in `[2] "2", "4"`. A row that the results show to have run counts whatever its mark says. A constant is compared by its last part, `Currency.EUR` as `EUR`. When a row was skipped and the results do not tell which (`doubles(int, int)[2]`, which has no values, or a value that the source writes in another way, as `2.50` for `2.5`), the requirement is inconclusive: have the values in the name. When those that were skipped have the values of other rows, or are as many as the source marks as skipped, those are the ones, and this row ran. That is not said by number when a mark has a condition (`SkipUnless`, `SkipWhen`, an `Until` that is over), when a marked row is seen to have run or stands for rows that are written elsewhere, and in no way when a part of the table is in a block comment or under `#if`. `[MemberData]`, `[ClassData]`, `[TestCaseSource]` and `[DynamicData]` stand for all of their rows: a mark on one skips them all, a tag on one of several attributes is inconclusive when a row was skipped that is no other row of the source, and a tag on the only one is about the test. In Python, tag the test, or give each row a test.

A row that did not run at all (a filter, `#if`, `.filter(…)` on the list) is looked for, too (1.0.0-rc.11). When the results have as many cases of the table as it has rows, all ran. When they have fewer and name every other row, each by its values, number or name, and not this one, the requirement is not verified: the row did not run. When that is not certain, it keeps its credit with a remark. That is so for titles without the values, titles that are cut off or that a function makes, rows with equal values, a table with rows from elsewhere (`...more`, `[MemberData]` beside `[InlineData]`), and results of several shards or runs. Have the values in the title.

### Colours (`1.0.0-rc.11`)

Output is read without its colours, links and other control sequences, in one place and before anything else, so a run in colour (`cargo test -- --color=always`, `FORCE_COLOR=1`, `CLICOLOR_FORCE=1`) says what the same run says without. The text of a link stays. A carriage return ends a line: what stood there before stays as a line of its own, as a test may have printed it behind its name. The report keeps the output as the runner wrote it.

### Skips that a console names or counts (`1.0.0-rc.10`)

What names no test that passed is no evidence for one, but it can be evidence against one. One rule holds for every runner that is read here: when the output shows a skip, each test that it can be about is refused or gets a remark in `limitations`. A test with a remark keeps the level `traced`; the remark says that the output does not tell whether it ran.

**A test that the output names as skipped, and as nothing else, is not verified.** The names are read from:

- `unittest -v` and `minitest --verbose`, also of a class or module, and of the tests that only such a class inherits; the list of pending examples of RSpec;
- Jest and Vitest with `verbose`, Mocha's `spec`, gotestsum, `dotnet test` and Gradle;
- Maven, for a class of which each test was skipped: its line has as many skips as tests;
- `pytest -rs`, which gives the file and line;
- Node's `spec` reporter, the default from Node 24 on, and `junit` (below).

A skip that is named in every run of a test stays a skip. When a pass of the same test stands beside it (another run, project or target framework), or fewer skips are named than there are runs, the test gets a remark. Where the output does not tell two tests of one name apart, both get it, or both are inconclusive.

A test of pytest with rows, by `parametrize` or by a fixture with `params`, can have passed in another row, so a skip that `-rs` gives for it is taken as one that is only counted.

**A test that `unittest -v` or `minitest -v` names as passed is credited** (1.0.0-rc.11), at the level `tested`, when nothing else in the project can have made the line: its class and module have to fit, by the rules above. The line may have the name, a docstring (of unittest) and `ok` or `.`, and nothing more. So a test that prints something while it runs stays at `traced`, and so does a tag on a subtest, which these lines do not name. `expected failure`, `unexpected success` and `skipped` are no pass, also when the test printed `ok` before. A mapped test that no line names is not refused; it stays at `traced`.

Both write a name when a test begins and its result when it ends, so tests that run at once share lines, and what a test prints can look like a result. Of unittest, a line credits its test only when the next line that is not empty begins another test or ends the list: a test that printed that `ok` itself goes on below it. No test of a run is credited:

- when a name comes before the result of the one before it, or the results do not fit the sum of the run;
- when a line that belongs to no open test ends like a result (`ok`, `skipped 'x'`), and it is not `ok` or a test before it did not pass. In a run where all passed up to there, a printed `ok` costs only the test that printed it;
- of Minitest, when there is one result more than tests, or a test that Minitest lists as skipped is missing in the lines. Its skips are then read from that list;
- when a run was started inside a test's line, and with `unittest-parallel`. Django's `--parallel` is credited.

With tests that print, use `python -m unittest -v -b`: `--buffer` keeps their output away from these lines. A results file has none of these limits.

The passes and skips that Bun lists (`(pass)`, `(skip)`) are read as well, as evidence against a test only: a skip that it names is held against that test, and a pass gives no higher level. For a higher one, use its results file: `bun test --reporter=junit --reporter-outfile=junit.xml`. The mark of a group in the log of GitHub Actions or Azure Pipelines (`::group::`, `##[group]`) before a line of a runner is left out.

**A skip that is only counted,** or that is named by a title that no known test has, can be of any test. Each test that is not listed as passed gets the remark, for Maven only those of the class where its line counts it. There is one exception: when as many tests were skipped as the source marks to be skipped always (`it.skip`, `@Disabled`, `Skip = "…"`, `#[ignore]`), it was those, and the others get none. The sums are those of pytest, unittest, Minitest, Jest, Vitest, Mocha, Bun, Playwright, Deno, `cargo nextest`, gotestsum, `dotnet test` (VSTest, the terminal logger, Microsoft.Testing.Platform, xUnit's own runner), Maven and `cargo test -q`. A runner that is not in this list (AVA, Jasmine, Karma) is read by one general rule: when none of its lines is a known sum, a line that counts tests that passed and beside them some that were skipped, pending, ignored or left out (`1 passed, 1 skipped`), or that is nothing but such a count (`Skipped: 1`), is taken for the sum (1.0.0-rc.11).

**Tests that a filter left out** (1.0.0-rc.11) are counted by pytest (`2 deselected`), libtest, Bun and Deno (`2 filtered out`). The count is read like that of skipped tests, only from the runner's own sum, and never from a line that a test printed. Where the output names the tests that ran (`pytest -v`, `cargo test` without `-q`, a results file), a mapped test that is not among them was never observed running. Where it names none, each mapped test in that language gets the remark. Use an output that names the tests in a command that filters.

Many filters leave no trace in the output, so nothing can be said without the names of the tests: `pytest --ignore`, `collect_ignore`, `python_files`, `python_functions` and a path as argument; `unittest -k`; `go test -run` and `-skip`; `minitest -n`; `mocha -g` and `.only`; the name patterns of Node and Jest where the runner does not print a count; tags of RSpec; `dotnet test --filter`; `-Dtest`, `excludes` and `groups` of Maven; `--tests`, `excludeTestsMatching` and tags of Gradle. The same goes for a test file that no runner looks at. The level is `traced` then, never `tested`.

For pytest, unittest and Minitest the source is searched for what can skip a test: in the test or right above it, in a class, a fixture or a module around it. When the output has one sum, of one run, and that covers all of these tests, each of them is inconclusive. This is also so for one test with rows of which only one was skipped, when it is the only one that can skip and `-rs` gives its line.

A skip is not seen in the output of plain `go test` and of Node's `dot` reporter, which do not show it. Nor is it in that of a runner whose lines have a prefix (turbo, `pnpm -r`), or whose sum is in another language or form than the above: the exit code is the evidence then, at the level `traced`. Use a results file for these, `go test -json` or `-v`, and Node's `tap`. The one exception is a task of Gradle that did not run again: the skips and failures in the results that Gradle keeps of it are read (1.0.0-rc.11), see [EVIDENCE_MODEL](EVIDENCE_MODEL.md).

**`go test -json`** gives results like `-v`, with the whole path of the package, by the fields `Action`, `Package` and `Test` of its events. A test counts when it has a `run` event. What tests print is in `Output`, and is read only for a test that has begun and has no event for its end, as when it printed text without a line end before it: then the line that ends it is looked for in its own output and in that of its subtests. An event behind a line of `go test -v` is something that a test printed, and is not read; run `go test -json` before `go test -v` when one command has both. When the events are more than is kept of an output (1 MiB), those of the start and of the end are read, only the tests of the part between are not known, and the reason says so: use a results file (`gotestsum --junitfile`).

**Node's `spec` and `junit`** are read for skips in the body of a test, a hook or a suite: such a test is not verified, also if it then failed, nor is one that is marked `todo`, and the others stay at `traced`. When a test of the same name passed in another file and the output names no file, neither is verified: give each its own name, or use `--test-reporter=junit` with Node 24, which names the file. What these two do not show of tests with subtests is [below](#subtests-computed-titles-and-what-is-not-seen).

A test that failed and passed when the runner ran it again (`<flakyFailure>` of Surefire) is credited, and `limitations` names it.

A `<testsuite>` that counts more skipped tests (`skipped`, `disabled`) than it marks or leaves out of its list does not say which of its passes are skips: none of them counts, and the reason says so (1.0.0-rc.11).

A `#[ignore]` test that ran, with `--ignored` or `--include-ignored`, is not skipped in this run: it is judged like any other, and `CP002` does not report it. What tests print between libtest's words with `--nocapture` does not change the verdict: a result behind other text on its line, or cut off from its name, counts when all of them together are as many as `test result:` says, and those that failed or were ignored are known.

Titles that are a constant, a sum of texts, a template of constants, or a member of an object (`T.refunds`), in the same file or imported from one of the project, are read like written ones. Escapes in a JavaScript title (`"\u00e9"`) are read as the letters that they stand for.

A test is said to have been "never observed running" only when CodeProof knows the whole name that it is reported by. When its title, a suite around it or its display name is not written out (a constant in `@DisplayName`, `@ParameterizedTest(name = …)`, `@TestFactory`, `[TestCase(TestName = …)]`, `parameterized.expand`, a title that a function makes), and the results have some that no test of the source explains, the requirement is inconclusive and the reason names one of them.

When node's `spec` output says that a test was skipped whose title nothing in the source has, a mapped test with a title that cannot be read is inconclusive: it can be that one.

### Subtests, computed titles and what is not seen

A subtest did not run when the results name others of its test and not this one, or when a subtest around it was skipped. Names are compared by their letters and digits, as reporters write quotes, brackets and other signs in different ways. A name of signs alone (`→`) is told only where the source writes the names of all subtests that are listed beside it, and one that is empty (outside Go, which calls it `#00`) or has a line break is not told: the subtest is then judged like one with a computed name. One whose own subtests are listed did run.

What a subtest runs is followed to its definition, also when it is not written in the call (1.0.0-rc.9): `t.Run("refund", testRefund)`, `t.test("refund", refund)`, `dynamicTest("refund", this::refund)`, a variable, a field of a table's row, what a wrapper is given or returns. Since 1.0.0-rc.10 a name is also followed through an import, a `require` or `await import()` whole or taken apart, another name for it, `importlib.import_module("shop")`, `partial(price, 2)`, a Go variable, and an instance of a class of the project. There are three outcomes:

- A check is found in it, or in what it calls: the tag is verified, without a note. What is a check is what CP003 takes for one in a whole test, by the same reading: one that cannot fail the test (under `if false`, after a `return`, on a constant, in a closure that is never called, caught and dropped) is none, and what CP003 still credits ([docs/RULES.md](RULES.md)) is credited here too. That includes an assertion that only compares constants (`assertEquals(2, 1 + 1)`): CP009 names it in a whole test, and nothing names it in a subtest.
- It is certain that nothing in it can fail the test: the tag is not verified, and the reason names the subtest. For this each call has to be known: a function of the project with one definition, or a standard one that is harmless, such as printing. None may assert, nothing in the code of the tests may throw, end the run or set an exit code, no object of the tests that it hands on may do so in one of its methods, and the test's handle may not go where it was not followed. What the code under test throws is no check: a subtest that only calls it is a smoke test, as a whole test is (CP003). Test code is the same for both: test files, directories for tests, and in Go what takes a test's handle. A wrapper (`quiet(f)`, `run2(t, a, b)`) is followed when it calls its own parameters.
- Everything between is not held against the tag, and the requirement's `limitations` name what was not followed. That is so for a body that is not found for certain (a module that the project does not have, generated code, several definitions, a variable that is set again); for a handle that is put in a context or a value of an interface type; for a fake, a record or another object of the tests that asserts, throws or uses the handle in one of its methods, as nobody sees whether the tested code calls it (also one that extends or embeds something that was not found, and one that is handed to the tested code outside of all subtests, `setLogger(fake)`); for an object of the tests of which it is not certain that it holds no check (below); for a `throw`, a `panic` or an exit in the tests that is no check in a whole test either; for a call that throws on what the tested code gave (`JSON.parse`, `Optional.get`, `orElseThrow`, a cast, an index that it gave, Kotlin's `!!`); for an assertion that is handed on by its name (`self.addCleanup(self.assertEqual, a, b)`); for a check on a `testing.T` that the tests made by hand; for a promise that was made outside the subtest; for an assertion in a function that is given to something that is not seen to run it; for code under test that throws and was given the test's handle, or has a name that says that it checks (`validateRefund`); for an `assert` in a file that is not test code; and for a body that runs more than 200 functions. Assert in the subtest itself, or in a function that it calls by its name, and the note goes away.

An object of the tests can get a check in more ways than anybody can list: `fake.charge = (n) => assert.equal(n, 4)`, under another name or an import's, through a list, a loop or an object that holds it, by a helper, a hook or a mock library. So CodeProof does not look for such a way. It refuses a subtest that hands over an object only when it is certain that the object holds no check:

- all that it can hold is known: it is written in the tests, of plain data or of functions that were read and check nothing, and it was made in this file or is found through the import;
- every place where its name stands, and the name of all that holds it, is understood: it is declared, set, handed on to a function that is followed or to the tested code, put into something that is followed in turn, or read in an assertion or a log. The same goes for what an object of a class of the tests was made with.

In all other cases, also when there is more to follow than CodeProof looks at (2,000 steps for one object, or more than 200 functions in it), the requirement keeps its credit and has the note. That includes objects that a library makes or changes (a mock, `Object.create`, `functools.partial`), whether or not they check. The same goes for what the file of the subtest changes in the tested code itself or in a global (`price.notify = f`, `globalThis.fetch = f`). The environment (`process.env`, `import.meta.env`, `os.environ`) is text and holds no check. Plain data (`config.limit = 4`) changes nothing: it is no check.

One kind of valid subtest is refused all the same, in JavaScript, TypeScript and Python: one that checks nothing itself and only fails because the language throws on what the tested code gave, without a call, as where `null` is taken apart (`const { left } = refund(9, 5)`), iterated, spread or asked for a member (`refund(9, 5).left`), or, in Python, has no such key. The same body is refused where it is written in the call, and a whole test like it is flagged by CP003. Assert what was given.

Five things are not seen here:

- An import that CodeProof does not find only counts in the file of the subtest. A check that *another* file puts into a shared object through an alias (`import { gw } from '#kit'`) is missed, and so is one that another file puts into a global or into the tested code. The subtest can then be refused: import the object by its path there, or assert in the subtest.
- A helper that asserts counts under its name, also where a parameter, a patch or a later assignment gives that name to something that does not (`settle = () => {}`, `mock.patch.object(Strict, "settle")`). The tag is then verified without a note, though nothing was checked. Do not replace a helper that asserts.
- In Kotlin, `runCatching { … }` whose result is kept and never read, or `runCatching { … }.map { assertEquals(6, it) }`, counts as a check, also in a whole test. End it with `getOrThrow()`.
- A check that a subtest gives to a thread pool whose result nobody reads (`pool.submit(check)`), or that a row of a Go table runs in a goroutine, counts. Read the result, or wait for the goroutine and check in the test.
- pytest calls a test that is marked `xfail` passed (`XPASS`) when a subtest in it failed as expected. With `-v`, pytest names that subtest (`SUBXFAIL`) or counts it (`1 xfailed`), and the test is no evidence or inconclusive. Without it, or with `verbosity_subtests = 0`, pytest often says nothing. Then a marked test that names `subtests` or `subTest` is inconclusive, also if all its subtests passed, and any other test that passed and may have such a mark keeps its credit with a note, if some Python file of the project names them. The same holds with `-v` if the output shows no subtest at all. One marked row of a table has a note too. If the command runs pytest more than once, each run is judged by its own lines and sum. A run that hides subtests leaves a test that names them inconclusive, also if another run shows them, unless fewer tests were to fail in it than have a mark: it may have run others, and the test keeps its credit with a note. A subtest that calls `pytest.xfail()` itself is seen with `-v`, `-q` and JUnit XML; else pytest prints that the test passed, and it is credited.

A test whose subtests were all skipped, those in its subtests too, counts only if its own body asserts something outside them. An assertion in the body of a subtest that has subtests of its own is not enough: that it is there does not show that it ran. Put an assertion in the test itself, or let one of the innermost subtests run. Where the output names no tests and the exit code is the evidence, as with node's `spec` reporter, such an assertion keeps the test at `traced`.

Node's JUnit has a `describe` without tests as a test, so there a test that has the title of a `describe` which can be empty is not credited. And it has a test with subtests only as the suite around them, and does not say there that it was skipped by `t.skip()` after a subtest, or is marked `todo`. So a JUnit file of Node is no evidence for a test with subtests, or for a tag on one of them (but a subtest with the test's own title is taken for it, also when the test then skipped itself; give it another): the requirement is inconclusive, or not tested when a subtest that the tag is about was skipped. Use `--test-reporter=tap`, which names the test. Tests without subtests are not affected.

When a command runs Node beside another runner that names its tests (`node --test && pytest -v`), the output of Node's `spec` reporter, and JUnit XML that it prints, is no evidence for Node's tests: they are not tested. Use `--test-reporter=tap`, which is read beside the other output, or let each runner write a results file of its own (`node --test --test-reporter=junit --test-reporter-destination=node.xml && pytest --junitxml=py.xml`, with both in `[project] results`; tests with subtests stay inconclusive in Node's file, and a TAP file in `results` is not read).

The pass of a class that inherits a test counts for that test, when its bases lead there (above).

A title that is computed (`` `returns ${code}` ``) can be that of a result when its written parts fit, and

- the source writes the values of the open part (a loop, `forEach`, `map` or `each` over a list of literals that nothing changes, in the same file or imported by name from a file of the project of up to 16 KB): one of these values fills it;
- otherwise, the title is specific: its written parts have at least two telling words, of three letters or more, and at least half of the letters of the result's name;
- otherwise, what would fill the open part is written somewhere in the project's test code or data, or its value comes from outside the project: from a command, the network, or a data file that is not there (made by the run, or ignored by Git). Only what the source reads is such a file (`readFileSync`, `require`, `import`, `fetch`), not every text that looks like one: `path.basename(f, ".json")` reads nothing. The value is followed through the variables, loops, functions and imports of the source; where it cannot be, all that the file and its imports do counts. A variable of the environment is taken for a value that no other test has as its title.

Words that any title can have, such as `should`, `when`, `with` or `can`, are not telling. What `Object.keys(…)` or a `.map(…)` over other data gives, a default export, a re-export and a JSON file count as values that the source does not write.

So `` `returns ${code}` `` does not stand in the way of `returns nothing at all`.

What is not seen, so that a test or subtest which did not run can still be credited:

- a test that a filter left out, where the output neither names the tests nor counts those left out (above): at the level `traced`;
- a row that did not run, when the results have as many cases of the table as it has rows in the source: two of one row (`repeat`), say;
- a title that other code puts together in a way that is not read: `concat`, `join`, `replace`, `reduce`, `toUpperCase`, `toLowerCase` or `Buffer.from(…, "base64")`, a member of a TypeScript `enum`, or a table that a package in `node_modules` has, when the title is not specific;
- a test at a path that a package in a directory that Git ignores has too, when a script or `make` starts the runner there;
- a value from a command that comes through three modules or more, each of which passes it on (`export … from`);
- a skipped row of a table whose subtest has a name that a function computes (`fmt.Sprintf`, `strings.ToLower`);
- a row's subtest that `unittest -v` names only by its message (`[refund] … skipped`), and a test of unittest whose checks are all in subtests that were skipped, unless the skip has no condition (`CP002` reports it);
- in the output of node's `spec` reporter, or JUnit XML on the console, when no other runner in the command names its tests: a test that is not listed at all, or one that was skipped and has a line break in its title. In that JUnit XML also a test with subtests that called `t.skip()` after one, or is marked `todo`;
- a subtest whose name differs only by signs from that of another one that ran, when the source does not write the other name (`returns []` and a row `returns {}`);
- a title from a parameter that has the name of an imported list;
- a test outside any suite that a name pattern left out, when a subtest of the same name passed: in TAP and in a JUnit file. A test that the results name as skipped is not credited;
- in the output of the `spec` reporter, a skip whose line a test's own output runs into, because it printed text without a line end, and results nested some 2,000 deep;
- a test in `describe("x")`, when a subtest of the same name in a `test("x")` outside any suite passed: Node's results name both alike;
- a class that JUnit 5 leaves out by a tag inside an annotation of the project's own.

Valid tests that are not credited, or not matched:

- in a JUnit file of Node, every test with subtests;
- node's tests beside another runner that names its own, unless Node writes TAP or a results file; the same goes for those of unittest and Minitest, which need a results file there;
- with `unittest -v` (without `-b`) and `minitest -v`, a test that prints something: it stays at the level `traced`. When it prints a line that ends in `ok` after another test was skipped, so do all tests of the run;
- each test of a Minitest run in which one prints, or in which tests ran at once: use a results file, or `MT_CPU=1`;
- a test whose innermost subtests were all skipped, when only a subtest around them asserts something;
- a test that only an heir of its class ran, when the source does not lead from one to the other: a base that is a value, or an import of a name that several directories of `sys.path` can have;
- the tests of a Rust file whose `mod` a macro writes, or stands behind a `cfg` that CodeProof does not know, when another file can be the module;
- results of several packages in one report, or on one console, with paths that the root has too;
- a test of a package that `make`, a script or `npm test` starts, when another file of the project has the same path at its end and the results do not have the whole one;
- rows of a Go table that leave out the name, when one of several such rows was skipped: Go numbers them, and the requirement of each is inconclusive;
- a Rust test in more than 64 modules, one in the other;
- on node's console, a test with subtests, when a subtest of another test has its name and was skipped, and the run has a `describe`: the reason then says that the test was skipped;
- a subtest of `unittest -v` whose name differs only by brackets from that of a skipped one;
- tests that `@DisplayNameGeneration` names, under Gradle, and the parameterized and repeated tests of a class when a first case without the test's name was skipped;
- a test with a skip and a pass under its name in one suite (above), also when the source shows whose they are;
- a Minitest test in a module that the test class includes;
- with `pytest -v -s`, a test that prints text without a line end;
- when a computed title of the project has values that are not written (`Object.keys`, say), a test whose name fits it in the way above, in the same suites;
- a test with subtests under TAP that does not write the `type` of each result, when a suite of the project has its title;
- a test in a package with its own pytest configuration, in a report whose paths a file at the root has too, also when the command names the package (`pytest svc`): use `cd svc && pytest`.

### A test that failed and passed (`1.0.0-rc.10`)

A failure in the results counts, also if a pass of the same name stands beside it: that may be another row of a data provider, another configuration, or a second test with that title. It does not count where the results say that this test was run again and passed: `flakyFailure` of Maven, nextest, and Gradle's test-retry with `mergeReruns = true`, or `RERUN` of pytest-rerunfailures. A command that only repeats its runner (`pytest || pytest --lf`) says so, too. A `rerunFailure` without a last result makes the report unusable for passes. When the command exits 0 although tests failed, see [EVIDENCE_MODEL.md](EVIDENCE_MODEL.md).

## Diff Invalidation Rule (`CP014`)

When `--diff <REF>` is passed, `collect_diff_invalidation_findings` cross-checks modified production files mapped to requirements:
- Emits `CP014` (`StaleRequirementEvidence`, High) if tests were not executed/failed/inconclusive, or if modified lines in a requirement's mapped file have 0 executed hits in runtime coverage (preventing stale `Verified` claims).

## Diff-scoped mutation (`--diff`, `v0.37.0`)

With `verify --mutate --diff REF` or `mutate --diff REF`, mutants are generated only on changed lines, and since 0.37 only in changed code that a test `impact` selects can reach. The rest are listed in the report's `out_of_scope` with a reason (`impact selects no test for this file`, or ``no test selected by impact reaches `name` ``). `--no-impact-scope` turns this off and mutates every changed line, as 0.36 did.

Reach is by name: a function is reached when its name appears in a selected test file, in the top level of a file those tests import (transitively), or in the body of a reached function. Because a skipped mutant is a check not run, scoping errs towards keeping code in scope:

- Always in scope: entry points (`main`, `init`), operator, formatting and protocol methods (Rust traits, Python dunders and protocol names, Ruby operator, setter and bang methods, `toString`/`equals`), decorated or annotated functions, every method in a Rust `impl Trait for T`, every Go method with a receiver, Kotlin `operator`/`override` and C# `override` functions, every method of a class that declares a supertype, methods of anonymous classes and JS object literals, and a JS `export default function`.
- A file that dispatches by a computed name (Python `getattr` with a non-literal name, Ruby `send`/`public_send`, JS `obj[expr]()`) is entirely in scope.
- When the index abstained on any import, a changed file that `impact` selects no test for stays in scope.

What it cannot see, and when to pass `--no-impact-scope`:

- Dynamic dispatch across files: `getattr(module, name)` on an imported module, plugins loaded with `importlib`, Ruby `send`/`method_missing`/`define_method` reaching methods defined elsewhere, JS `api[name]()` where `api` is an import.
- Reflection and naming conventions on classes with no supertype or annotation: serializer getters and setters (Jackson and similar), framework lifecycle methods without `extends`/`implements`, duck-typed library hooks whose names are not in the protocol lists, routes that name controller actions in strings.
- Rust identifiers built by macros (`paste!`, `concat_idents!`) and default methods of user traits.
- Code run only through a subprocess or a build step the tests do not import.

Matching by name over-includes (a name in a string or comment counts), which is safe. The unsound direction is any call path that never writes the function's name and is not covered above.
