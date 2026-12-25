# Runtime Evidence & Execution Graph (`v0.7.0`)

`src/runtime.rs` ingests or collects runtime line and branch coverage into `VerificationReport.runtime_evidence` and builds a test-to-code `ExecutionGraph` without fabricating per-test attribution when only aggregate coverage exists.

## Automated Collection (`--collect-coverage`)

1. **Configured `[project].coverage_command`**: Executes the configured coverage generator under `ExecutionPolicy` and loads `[project].coverage_path` (or auto-discovers `coverage/lcov.info`, `coverage/coverage-final.json`, `lcov.info`, `coverage/`).
   Only a report that the command wrote is used (1.0.0-rc.5). Those that were there before, committed or left by the test run, are set aside while it runs, and put back if it writes none or is interrupted. They stay on disk in `.codeproof/aside/`, so that the next run can put back what a killed one left (1.0.0-rc.6). Two such runs in one directory would mix their reports: the second ends with an error. So the command must write its report itself: one that only converts the report of the test run does not find it, and the error says so.
2. **Native Node.js Per-Test `NODE_V8_COVERAGE` Collection**: When `[project].coverage_command` is omitted on a Node.js JS/TS project, CodeProof runs each active test individually with `node --test --test-name-pattern=^<test>$ <file>` and an isolated temporary `NODE_V8_COVERAGE` directory:
   - Emits genuine `CoverageAttribution::PerTest` (`runtime_per_test`) edges per `(requirement, test, target_file)` in `ExecutionGraph`.
   - Unions all raw V8 JSON spans through `parse_v8_coverage_json` for exact aggregate line and branch coverage (`source_format = "node_v8_per_test"`).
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

A requirement is refused on proof only: the results say that its test or subtest was skipped or did not run, or the source shows that it checks nothing. What CodeProof cannot identify is not held against it, with one exception: a JavaScript result that names no file is not credited when a test of another file can have its title. The valid tests that are known to be refused all the same are listed below.

A subtest did not run when the results name others of its test and not this one, or when a subtest around it was skipped. Names are compared by their letters and digits, as reporters write quotes, brackets and other signs in different ways. A name of signs alone (`→`) is told only where the source writes the names of all subtests that are listed beside it, and one that is empty or has a line break or a tab is not told: the subtest is then judged like one with a computed name. One whose own subtests are listed did run.

What a subtest runs is followed to its definition, also when it is not written in the call (1.0.0-rc.9): `t.Run("refund", testRefund)`, `t.test("refund", refund)`, `dynamicTest("refund", this::refund)`, a variable, a field of a table's row, what a wrapper is given or returns. There are three outcomes:

- A check is found in it, or in what it calls: the tag is verified, without a note. What is a check is what CP003 takes for one in a whole test, by the same reading: one that cannot fail the test (under `if false`, after a `return`, on a constant, in a closure that is never called, caught and dropped) is none, and what CP003 still credits ([docs/RULES.md](RULES.md)) is credited here too. That includes an assertion that only compares constants (`assertEquals(2, 1 + 1)`): CP009 names it in a whole test, and nothing names it in a subtest.
- It is certain that nothing in it can fail the test: the tag is not verified, and the reason names the subtest. For this each call has to be known: a function of the project with one definition, or a standard one that is harmless, such as printing. None may assert, nothing in the code of the tests may throw, end the run or set an exit code, no object of the tests that it hands on may do so in one of its methods, and the test's handle may not go where it was not followed. What the code under test throws is no check: a subtest that only calls it is a smoke test, as a whole test is (CP003). Test code is the same for both: test files, directories for tests, and in Go what takes a test's handle. A wrapper (`quiet(f)`, `run2(t, a, b)`) is followed when it calls its own parameters.
- Everything between is not held against the tag, and the requirement's `limitations` name what was not followed. That is so for a body that is not found for certain (another module, generated code, several definitions, a variable that is set again); for a handle that is put in a context or a value of an interface type; for a fake, a record or another object of the tests that asserts, throws or uses the handle in one of its methods, as nobody sees whether the tested code calls it (also one that extends or embeds something that was not found); for an object of the tests of which it is not certain that it holds no check (below); for a `throw`, a `panic` or an exit in the tests that is no check in a whole test either; for a call that throws on what the tested code gave (`JSON.parse`, `Optional.get`, `orElseThrow`, a cast, an index that it gave, Kotlin's `!!`); for an assertion that is handed on by its name (`self.addCleanup(self.assertEqual, a, b)`); for a check on a `testing.T` that the tests made by hand; for a promise that was made outside the subtest; for an assertion in a function that is given to something that is not seen to run it; for code under test that throws and was given the test's handle, or has a name that says that it checks (`validateRefund`); for an `assert` in a file that is not test code; and for a body that runs more than 200 functions. Assert in the subtest itself, or in a function that it calls by its name, and the note goes away.

An object of the tests can get a check in more ways than anybody can list: `fake.charge = (n) => assert.equal(n, 4)`, under another name or an import's, through a list, a loop or an object that holds it, by a helper, a hook or a mock library. So CodeProof does not look for such a way. It refuses a subtest that hands over an object only when it is certain that the object holds no check:

- all that it can hold is known: it is written in the tests, of plain data or of functions that were read and check nothing, and it was made in this file or is found through the import;
- every place where its name stands, and the name of all that holds it, is understood: it is declared, set, handed on to a function that is followed or to the tested code, put into something that is followed in turn, or read in an assertion or a log. The same goes for what an object of a class of the tests was made with.

In all other cases, also when there is more to follow than CodeProof looks at (2,000 steps for one object, or more than 200 functions in it), the requirement keeps its credit and has the note. That includes objects that a library makes or changes (a mock, `Object.create`, `functools.partial`), whether or not they check. The same goes for what the tests change in the tested code itself (`price.notify = f`, `globalThis.fetch = f`). The environment (`process.env`, `import.meta.env`, `os.environ`) is text and holds no check. Plain data (`config.limit = 4`) changes nothing: it is no check.

One kind of valid subtest is refused all the same, in JavaScript, TypeScript and Python: one that checks nothing itself and only fails because the language throws on what the tested code gave, without a call, as where `null` is taken apart (`const { left } = refund(9, 5)`), iterated, spread or asked for a member (`refund(9, 5).left`), or, in Python, has no such key. The same body is refused where it is written in the call, and a whole test like it is flagged by CP003. Assert what was given.

A test whose subtests were all skipped, those in its subtests too, counts only if its own body asserts something outside them. An assertion in the body of a subtest that has subtests of its own is not enough: that it is there does not show that it ran. Put an assertion in the test itself, or let one of the innermost subtests run. Where the output names no tests and the exit code is the evidence, as with node's `spec` reporter, such an assertion keeps the test at `traced`.

Node's JUnit has a test with subtests only as the suite around them, and does not say there that it was skipped by `t.skip()` after a subtest, or is marked `todo`. So a JUnit file of Node is no evidence for a test with subtests, or for a tag on one of them (but a subtest with the test's own title is taken for it, also when the test then skipped itself; give it another): the requirement is inconclusive, or not tested when a subtest that the tag is about was skipped. Use `--test-reporter=tap`, which names the test. Tests without subtests are not affected.

When a command runs Node beside another runner that names its tests (`node --test && pytest -v`), the output of Node's `spec` reporter, and JUnit XML that it prints, is no evidence for Node's tests: they are not tested. Use `--test-reporter=tap`, which is read beside the other output, or let each runner write a results file of its own (`node --test --test-reporter=junit --test-reporter-destination=node.xml && pytest --junitxml=py.xml`, with both in `[project] results`; tests with subtests stay inconclusive in Node's file, and a TAP file in `results` is not read).

The pass of a class that inherits a test counts for that test. When two classes of one name in different files have it, as `class TestStore(test_base.TestStore)` and its base do, it counts for neither: the result names the heir and its file, not the class that it extends. Give the classes different names.

A title that is computed (`` `returns ${code}` ``) can be that of a result when its written parts fit, and

- the source writes the values of the open part (a loop, `forEach`, `map` or `each` over a list of literals that nothing changes, in the same file or imported by name from a file of the project of up to 16 KB): one of these values fills it;
- otherwise, the title is specific: its written parts have at least two telling words, of three letters or more, and at least half of the letters of the result's name;
- otherwise, what would fill the open part is written somewhere in the project's test code or data.

Words that any title can have, such as `should`, `when`, `with` or `can`, are not telling. What `Object.keys(…)` or a `.map(…)` over other data gives, a default export, a re-export and a JSON file count as values that the source does not write.

So `` `returns ${code}` `` does not stand in the way of `returns nothing at all`.

What is not seen, so that a test or subtest which did not run can still be credited:

- a title that other code puts together in a way that is not read: `concat`, `replace`, `reduce`, `toUpperCase`, a parameter of a function, or cases imported in another way than by name, when the title is not specific;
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
- node's tests beside another runner that names its own, unless Node writes TAP or a results file;
- a test whose innermost subtests were all skipped, when only a subtest around them asserts something;
- a test that only the heir of its class ran, when a class of the same name in another file has it too, also when base and heir are in one file (`del TestStore`, `pytest -k TestMem`);
- on node's console, a test with subtests, when a subtest of another test has its name and was skipped, and the run has a `describe`: the reason then says that the test was skipped;
- a subtest of `unittest -v` whose name differs only by brackets from that of a skipped one;
- tests that `@DisplayNameGeneration` names, under Gradle, and a `@RepeatedTest` in a class with a parameterized test;
- a Minitest test in a module that the test class includes;
- with `pytest -v -s`, a test that prints text without a line end;
- when a computed title of another file has values that are not written (`Object.keys`, say), a test whose name fits it in the way above.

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
