# Fuzz regressions

Every input here once made a fuzz target fail. `tests/v380_fuzz_regressions_tests.rs`
replays each through `codeproof::fuzzing::run_<target>` on every test run;
see `docs/FUZZING.md`.

| Input | Found | What it did | Now |
|---|---|---|---|
| `http/short-http-version` | `http`, positive control of the harness (2026-12-20): a slicing bug (`&version[..7]`) planted in the request reader for the purpose, found in under 2 s | A request line whose version is shorter than `HTTP/1.` | The real reader uses `starts_with` and answers 505; the input guards that path. |
| `frontend/kotlin-unrecoverable-parse-budget` | `frontend` (2026-12-20), libFuzzer timeout at 10 s | C# text analysed as Kotlin, with U+FFFD in it: tree-sitter-kotlin-ng cannot recover, and each of the five stages that parse the file (package index, analyzer, metrics, mutation, discovery) spends its 3 s parse budget, about 13 s in all | Bounded by design (`analyzer::parse_guarded`); the front-end fuzz timeout is 30 s for this reason. The replay keeps it under the replay's 60 s bound. |
