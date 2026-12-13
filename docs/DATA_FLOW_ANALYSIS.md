# Conservative Data-Flow Analysis (`v0.7.0`)

`src/dataflow.rs` performs conservative intraprocedural reaching-definitions and value-provenance analysis across **TypeScript/TSX/JavaScript**, **Rust**, **Python**, **Go**, and **Java** tests via Tree-sitter (`CP009`, `CP012`, and `CP013`), plus cross-file TS/JS test-helper provenance summaries in `analyze_repo`.

## Core Rules

- **`CP009` (`DisconnectedAssertion`) — Test A**: Asserts only pure local constants, arithmetic/tuples/arrays, pure local closures, or pure fixture helpers (`ValueOrigin::LocalPure`) with no data-flow dependency on production code (excluding `CP004` tautologies and isolated Rust snippets without production imports/siblings).
- **`CP012` (`IgnoredProductionReturn`) — Test B**: Invokes a production function/method (`verifyToken(...)`, `let _ = charge(...)`, `_ = billing.Charge(100)`, `AuthService.verify(...)`) discarding its return value without asserting production-derived or mutated/callback state elsewhere in the test.
- **`CP013` (`CriticalBehaviorHiddenBehindMocks`)**: Test mocks or patches the target module (`vi.mock`, `jest.mock`, `@patch`, `monkeypatch.setattr`) and asserts mocked outputs (`ValueOrigin::MockedProduction`) with zero unmocked `ProductionDerived` assertions.
- **Test C (Clean Behavioral Assertion)**: Asserts production-derived outputs, destructured async values, `.rejects`/`.toThrow()`, `with pytest.raises(...)`, `&mut`/receiver-mutated Rust buffers, callback-captured state, Go `if got := Fn(); got != want { t.Fatal(...) }` / `assert.*`, or Java `new Service()` / `assertThrows(...)`.

## Assertion Helpers (all languages)

A call to a helper that asserts counts as an assertion (CP003) and as an assertion of unknown subject (CP009, CP012). `dataflow::helpers` collects, per file, the non-test functions whose body asserts and the names each other function calls; a helper that calls an asserting helper, directly or through others, asserts too. Helpers are visible within the file and across its package (`package_scope`):

| Language | Package | Files that share helpers |
| --- | --- | --- |
| Go | one directory | `_test.go` files |
| Rust | a `tests/` tree; else the crate's `src` tree | every file of a `tests/` tree; test-named source files (functions) and every source file (`macro_rules!` macros) |
| Java | one directory (one package) | test classes (under `src/test/` or named `*Test`, `*Tests`, `*IT`) |
| Python | one directory | test modules and `conftest.py` |
| JavaScript/TypeScript | a test tree (`test/`, `tests/`, `__tests__/`, `spec/`); else one directory | every file of a test tree; elsewhere, test files only |

Production files never share helpers, so a production function that throws or panics is not taken for an assertion. Java also gets a repository-wide index of method names: a call to a name that every declaration in the repository declares `void` discards nothing; a name declared with a return type anywhere stays a possible discarded return.

## Escaping Locals (Go, Python)

A local initialised from a constant is `LocalPure` only while nothing outside the test's straight-line code can change it. A local that escapes becomes `Unknown`, so asserting it is no longer a disconnected assertion (CP009):

- **Go**: its address is taken (`&flag`, `cmd.Flags().BoolVar(&flag, ...)`), or a closure assigns, increments or decrements it.
- **Python**: a nested function or lambda changes it through `nonlocal` or `global`, or it is assigned or mutated inside a nested function, loop, `if`, `try` or `match` body.

In Python, assigning to an attribute or item (`r.limit = 5`, `config["k"] = v`) or calling a mutating method (`items.append(v)`, `d.update(...)`) joins the value's origin into the root object instead of replacing it, so `app.config["X"] = 1` leaves a production-derived `app` production-derived.

## Deliberate Default Implementations (Java, Python)

CP001 does not report a method that exists to be overridden or to refuse an operation on purpose:

- **Java**: an `@Override` method with an empty body or one that throws `UnsupportedOperationException()`, and any refusal that carries a message other than a placeholder phrase (`"Not implemented yet"`, `"TODO"`). A bare `throw new UnsupportedOperationException()` outside an override, and an empty non-override method, remain placeholders.
- **Python**: a method whose body is only a placeholder (`pass`, `...`, `raise NotImplementedError`) is a default when a subclass anywhere in the repository (through any number of levels) overrides it. Classes are matched by name.

## Cross-File TS/JS Test-Helper Resolution

`resolve_ts_helper_exports` summarizes exported helper functions in test-helper modules (`tests/helpers.ts`, `*helper*`, `*fixture*`, `*support*`):

- Exports backed by real production module calls (including two-pass chained helper calls) resolve to `ValueOrigin::ProductionDerived`.
- Pure fixture builders with no production calls or external side effects resolve to `ValueOrigin::LocalPure`, catching tests that assert solely on static helper fixtures while allowing prod-backed helper wrappers cleanly.
- Production source modules (`src/auth.ts`, etc.) are never classified as `LocalPure` fixture helpers.

## Abstention Boundaries

- Unresolved local/module helpers without summaries default conservatively to `ValueOrigin::Unknown` rather than `LocalPure`, preventing false positives.
- Dynamic reflection, complex multi-hop dynamic dispatch, and inter-procedural data-flow outside TS/JS exported helper summaries remain out of static scope and should be paired with runtime coverage (`--coverage` or `--collect-coverage`), mutation testing (`--mutate`), or behavioral contracts (`--run-contracts`).
