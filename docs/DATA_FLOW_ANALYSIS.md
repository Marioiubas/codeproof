# Conservative Data-Flow Analysis (`v0.7.0`)

`src/dataflow.rs` performs conservative intraprocedural reaching-definitions and value-provenance analysis across **TypeScript/TSX/JavaScript**, **Rust**, **Python**, **Go**, and **Java** tests via Tree-sitter (`CP009`, `CP012`, and `CP013`), plus cross-file TS/JS test-helper provenance summaries in `analyze_repo`.

## Core Rules

- **`CP009` (`DisconnectedAssertion`) — Test A**: Asserts only pure local constants, arithmetic/tuples/arrays, pure local closures, or pure fixture helpers (`ValueOrigin::LocalPure`) with no data-flow dependency on production code (excluding `CP004` tautologies and isolated Rust snippets without production imports/siblings).
- **`CP012` (`IgnoredProductionReturn`) — Test B**: Invokes a production function/method (`verifyToken(...)`, `let _ = charge(...)`, `_ = billing.Charge(100)`, `AuthService.verify(...)`) discarding its return value without asserting production-derived or mutated/callback state elsewhere in the test.
- **`CP013` (`CriticalBehaviorHiddenBehindMocks`)**: Test mocks or patches the target module (`vi.mock`, `jest.mock`, `@patch`, `monkeypatch.setattr`) and asserts mocked outputs (`ValueOrigin::MockedProduction`) with zero unmocked `ProductionDerived` assertions.
- **Test C (Clean Behavioral Assertion)**: Asserts production-derived outputs, destructured async values, `.rejects`/`.toThrow()`, `with pytest.raises(...)`, `&mut`/receiver-mutated Rust buffers, callback-captured state, Go `if got := Fn(); got != want { t.Fatal(...) }` / `assert.*`, or Java `new Service()` / `assertThrows(...)`.

## Cross-File TS/JS Test-Helper Resolution

`resolve_ts_helper_exports` summarizes exported helper functions in test-helper modules (`tests/helpers.ts`, `*helper*`, `*fixture*`, `*support*`):

- Exports backed by real production module calls (including two-pass chained helper calls) resolve to `ValueOrigin::ProductionDerived`.
- Pure fixture builders with no production calls or external side effects resolve to `ValueOrigin::LocalPure`, catching tests that assert solely on static helper fixtures while allowing prod-backed helper wrappers cleanly.
- Production source modules (`src/auth.ts`, etc.) are never classified as `LocalPure` fixture helpers.

## Abstention Boundaries

- Unresolved local/module helpers without summaries default conservatively to `ValueOrigin::Unknown` rather than `LocalPure`, preventing false positives.
- Dynamic reflection, complex multi-hop dynamic dispatch, and inter-procedural data-flow outside TS/JS exported helper summaries remain out of static scope and should be paired with runtime coverage (`--coverage` or `--collect-coverage`), mutation testing (`--mutate`), or behavioral contracts (`--run-contracts`).
