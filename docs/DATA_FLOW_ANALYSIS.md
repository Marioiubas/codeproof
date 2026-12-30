# Conservative Data-Flow Analysis (`v0.7.0`)

`src/dataflow.rs` performs conservative intraprocedural reaching-definitions and value-provenance analysis across **TypeScript/TSX/JavaScript**, **Rust**, **Python**, **Go**, and **Java** tests via Tree-sitter (`CP009` and `CP012`; `CP013` in all of these but Rust and Go), and across Kotlin, C# and Ruby tests (all three rules), plus cross-file TS/JS test-helper provenance summaries in `analyze_repo`.

## Core Rules

- **`CP009` (`DisconnectedAssertion`) — Test A**: Asserts only pure local constants, arithmetic/tuples/arrays, pure local closures, or pure fixture helpers (`ValueOrigin::LocalPure`) with no data-flow dependency on production code (excluding `CP004` tautologies and isolated Rust snippets without production imports/siblings).
- **`CP012` (`IgnoredProductionReturn`) — Test B**: Invokes a production function/method (`verifyToken(...)`, `let _ = charge(...)`, `_ = billing.Charge(100)`, `AuthService.verify(...)`) discarding its return value without asserting production-derived or mutated/callback state elsewhere in the test.
- **`CP013` (`CriticalBehaviorHiddenBehindMocks`)**: the test puts a stand-in in the place of the very member it calls (`vi.mock`, `spyOn(…).mockReturnValue(…)`, `@patch`, `patch.object`, `monkeypatch.setattr`, an assigned mock) and asserts only what that gives back (`ValueOrigin::MockedProduction`). Python, JavaScript and TypeScript read the replacement from the syntax tree and follow it and the asserted call to their owners before they are compared (`dataflow::stand_in`). It is `MockedProduction` only when that is certain: the stand-in is still in place, nothing of the original can run in it, and the code did not get it to change. All names of a stand-in (its variable, a decorator's parameter, a fixture's value, the object that holds it) share one state with the member it replaces: any use but a read, a call, a question about its record or a value of the test's own opens that state, and what is open ends in no finding. Four uses are not seen, so a valid test with one of them can be reported: an object handed over that names its holder in short (`const c = { svc }; boot(c)` in JavaScript), a method called by a subscript (`s["swap"]()`) or through a variable (`f = s.swap; f()`), and a `@contextmanager` of the test's own that puts the original back. The mocks that `patch.multiple(…, price=DEFAULT)` gives as a dict are not followed: what is set through `mocks["price"]` ends in no finding. Anything not known on the way is `Unknown` and ends in no finding. How the code called a mock is `ProductionDerived`. Java (`dataflow::java_mocks`, 1.0.0-rc.12) is read the other way round: a test is judged only when each call in it is on a list, that is, makes a Mockito mock, tells it what to give, calls it, builds a value of the language or asserts. Any other call may run the code, and ends the reading without a word.
- **Test C (Clean Behavioral Assertion)**: Asserts production-derived outputs, destructured async values, `.rejects`/`.toThrow()`, `with pytest.raises(...)`, `&mut`/receiver-mutated Rust buffers, callback-captured state, Go `if got := Fn(); got != want { t.Fatal(...) }` / `assert.*`, or Java `new Service()` / `assertThrows(...)`.

## Assertion Helpers (all languages)

A call to a helper that asserts counts as an assertion (CP003) and as an assertion of unknown subject (CP009, CP012). `dataflow::helpers` collects, per file, the non-test functions whose body asserts and the names each other function calls; a helper that calls an asserting helper, directly or through others, asserts too.

A call is judged by the definition it names (`dataflow::nearest`, 1.0.0-rc.7), in all eight languages. It is looked for in the innermost scope first, then in the test's own class and what that extends, in the file, where the imports lead, and last in the package. An override replaces what it overrides. So a `check` that was emptied is not credited because another file, class or function has one that asserts. Where no definition is found (a parameter, a value whose type the file does not show, a name that two imports bring), the call is judged by its name: it is credited when a helper of that name that the file can see asserts. Helpers are visible within the file and across its package (`package_scope`):

| Language | Package | Files that share helpers |
| --- | --- | --- |
| Go | one directory | `_test.go` files |
| Rust | a `tests/` tree; else the crate's `src` tree | every file of a `tests/` tree; test-named source files (functions) and every source file (`macro_rules!` macros); whatever stands under `#[cfg(test)]`, where a path or an import leads to it; the macros that any crate of the repository exports, by the names that lead to them |
| Java | one directory (one package) | test classes (under `src/test/` or named `*Test`, `*Tests`, `*IT`) |
| Python | one directory | test modules and `conftest.py` |
| JavaScript/TypeScript | a test tree (`test/`, `tests/`, `__tests__/`, `spec/`); else one directory | every file of a test tree; elsewhere, test files only |

Production files never share helpers, so a production function that throws or panics is not taken for an assertion.

Java, Go and Rust also get a repository-wide index of function names, built from production and test files alike. A call to a name that every declaration in the repository declares with no return value discards nothing (CP012). The same holds for a name that only returns its receiver:

- **Java**: a fluent method, every `return` of which gives back `this` or the result of another fluent method of the same object.
- **Rust**: a method taking `&mut self` and returning `&mut Self` or `&mut` its `impl` type.

A name declared with a real return value anywhere stays a possible discarded return. A Rust builder taken and returned by value (`fn with(self) -> Self`) is not fluent: dropping its result loses the configured value.

### Helper summaries (v0.37)

Besides *asserts*, a test helper is summarised as:

- **void**: it returns nothing. Python test helpers are summarised too: a function with no `return` of a value and no `yield`. Calling one imported from a test module (relative, or with a `test`, `tests` or `conftest` segment) discards nothing (CP012); the same name imported from production code still does.
- **returns-receiver**: it hands back its own receiver (`return self`, `return this`, a `&mut Self` builder, or a Rust `fn tagged(mut self) -> Self` ending in `self`). In Rust and Python the value of such a call has the receiver's origin (CP009): a local value passed through one stays local. A name that any declaration returns another value from is not one.
- **throws**: one of the body's own statements raises (`raise` other than `AssertionError`, `throw`), or it unconditionally calls a helper that always raises. A `with pytest.raises(...)` / `assertRaises` block whose every statement calls such a helper expects an exception that production code never gets to raise: the assertion is disconnected (CP009).

Summaries propagate over the helpers' calls up to `helpers::SUMMARY_DEPTH` (8) calls deep. A recursive cycle never raises by itself, so it stays unknown, and an unknown summary changes nothing.

Two Java constructs count as assertions:

- **Truth's `Expect` rule**: `expect.that(x)...` and `expect.withMessage(m).that(x)...` are assertions.
- **Asserting lambdas**: a call whose lambda asserts (`forEach(x -> assertThat(...))`) is not a discarded return.

## Escaping Locals (Go, Python, Rust)

A local initialised from a constant is `LocalPure` only while nothing outside the test's straight-line code can change it. A local that escapes becomes `Unknown`, so asserting it is no longer a disconnected assertion (CP009):

- **Go**: its address is taken (`&flag`, `cmd.Flags().BoolVar(&flag, ...)`), or a closure assigns, increments or decrements it.
- **Rust**: it is borrowed `&mut` (`fill(&mut n)`), or a closure assigns to it (`|_| { called = true; true }`).
- **Python**: a nested function or lambda changes it through `nonlocal` or `global`, or it is assigned or mutated inside a nested function, loop, `if`, `try` or `match` body.

In Python, assigning to an attribute or item (`r.limit = 5`, `config["k"] = v`) or calling a mutating method (`items.append(v)`, `d.update(...)`) joins the value's origin into the root object instead of replacing it, so `app.config["X"] = 1` leaves a production-derived `app` production-derived.

## Deliberate Default Implementations (Java, Python, Rust)

CP001 does not report a method that exists to be overridden or to refuse an operation on purpose:

- **Java**: an `@Override` method with an empty body or one that throws `UnsupportedOperationException()`, and any refusal that carries a message other than a placeholder phrase (`"Not implemented yet"`, `"TODO"`). A bare `throw new UnsupportedOperationException()` outside an override, and an empty non-override method, remain placeholders.
- **Python**: a method whose body is only a placeholder (`pass`, `...`, `raise NotImplementedError`) is a default when a subclass anywhere in the repository (through any number of levels) overrides it. Classes are matched by name.

## Stated Intent (CP001, CP005)

Some placeholder-shaped code says why it is that way. In those cases it is not reported:

- **Explained empty handlers (CP005)**: an empty `catch`, `except` or `if err != nil` block whose comment explains it. A comment that marks work left to do (`TODO`, `FIXME`, `XXX`, `HACK`, a placeholder phrase) explains nothing, so that block is still reported.
- **Java `ignored` variables**: a caught exception held in a variable named `ignored`, `ignore`, `expected`, `unused` or `_`.
- **Python expected conditions**: an `except` catching only `ImportError`, `ModuleNotFoundError`, `StopIteration` or `StopAsyncIteration`.
- **Rust trait implementations (CP001)**: an empty method in an `impl Trait for Type` block.
- **Python protocol methods**: a dunder method that only passes.
- **Python documented no-ops**: a docstring saying the method does nothing, is a hook or is meant for overriding. A function that is only a docstring is a placeholder where something says that it should do more (`analyzer::unwritten`): a return annotation of a value, a `Returns` or `Yields` section, a sentence that says that it returns something (unless it is a hook, the result may be absent, or the class is there to be extended, by its name or its docstring), words such as `TODO` or `not implemented`, or a result that the project uses where `None` would fail. A docstring that leaves the work to a subclass or a driver is no placeholder, whatever the annotation.
- **Python explained refusals**: `raise NotImplementedError("...")` with a message that is not itself a placeholder phrase.

## Conditions and Completion (CP002, CP003, CP004)

- **Conditional skips (CP002)**: a skip that applies only under a condition is not a skipped test. Examples: `@pytest.mark.skipif(...)`, a Go `t.Skip()` inside an `if`, `switch` or `select`, and Java's `@DisabledOnOs` or `@DisabledIf`. Only an unconditional skip is reported: `@pytest.mark.skip` or `@unittest.skip` on the test or its class, `pytestmark = pytest.mark.skip` on the module or class, a top-level `pytest.skip()`, `self.skipTest()` or `raise SkipTest(...)` in a Python test body, a top-level `t.Skip()`, and `@Disabled`, `@Ignore` or NUnit/MSTest `[Ignore]` on the test or its class.
- **Repeated calls (CP004)**: comparing an expression with itself is tautological only when the expression contains no call. `f() == f()` evaluates `f` twice and checks that its result is repeatable, so it is not reported.
- **Completion handoffs (CP003)**: in a mocha test that takes a `done` callback, passing `done` to another call (`server.close(done)`) or as an object value (`{ end: done }`) counts as an assertion. Calling `done()` directly, or passing it to `setTimeout`, `setImmediate`, `process.nextTick` or `queueMicrotask`, does not count.
- **What a `try` tells (CP009)**: in Java, JavaScript and TypeScript, a variable that is set differently when a call in a `try` throws and when it does not comes from the calls in that `try`: `let threw = false; try { load(); } catch { threw = true; }`, then an assertion on `threw`.

- **What the set-up says (CP002, CP003)**: some tests can fail under one runner and not under another. `analyzer::setup` reads the `test_command` and the configuration files between a test and the project's root: whether Jest runs in jsdom, where an `expect` in an RxJS subscriber is reported to the window and fails nothing; which files pytest collects, and whether something awaits its `async def` tests; and whether Maven runs the JUnit tests, which skips a `@Nested` class that is not an inner one. A test counts as one that does not run, or whose failure is lost, only when every file and option that could say otherwise was read and says no. A command that is not understood as a whole, a file that is too large, a parent `pom.xml` from elsewhere or a plugin that is not known leaves it open, and nothing is then held against the test. What is not read at all is listed under CP002 and CP003 in [RULES.md](RULES.md).

## Cross-File TS/JS Test-Helper Resolution

`resolve_ts_helper_exports` summarizes exported helper functions in test-helper modules (`tests/helpers.ts`, `*helper*`, `*fixture*`, `*support*`):

- Exports backed by real production module calls (including two-pass chained helper calls) resolve to `ValueOrigin::ProductionDerived`.
- Pure fixture builders with no production calls or external side effects resolve to `ValueOrigin::LocalPure`, catching tests that assert solely on static helper fixtures while allowing prod-backed helper wrappers cleanly.
- Production source modules (`src/auth.ts`, etc.) are never classified as `LocalPure` fixture helpers.

## Abstention Boundaries

- Unresolved local/module helpers without summaries default conservatively to `ValueOrigin::Unknown` rather than `LocalPure`, preventing false positives.
- Dynamic reflection, complex multi-hop dynamic dispatch, and inter-procedural data-flow outside TS/JS exported helper summaries remain out of static scope and should be paired with runtime coverage (`--coverage` or `--collect-coverage`), mutation testing (`--mutate`), or behavioral contracts (`--run-contracts`).
