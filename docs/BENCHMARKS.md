# CodeProof Bench (v0.4.0)

`codeproof bench` executes an in-process 60-case benchmark suite (`30` deliberately defective cases + `30` clean control cases) spanning Rust, TypeScript, JavaScript, Python, Go, and Java via `src/bench.rs`.

## Measured Results (`cargo run -- bench`)

- **Total Cases:** `60` (`30` defective, `30` clean controls)
- **Confusion Matrix:** `TP = 30`, `FP = 0`, `TN = 30`, `FN = 0`
- **Precision:** `100.00%` | **Recall:** `100.00%` | **F1:** `100.00%`
- **Runtime:** `13 ms`

| Rule | Name | Expected | TP | FP | FN | Precision | Recall |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `CP001` | Placeholder Implementation | 8 | 8 | 0 | 0 | 100.0% | 100.0% |
| `CP002` | Skipped Test | 6 | 6 | 0 | 0 | 100.0% | 100.0% |
| `CP003` | Assertionless Test | 3 | 3 | 0 | 0 | 100.0% | 100.0% |
| `CP004` | Tautological Assertion | 5 | 5 | 0 | 0 | 100.0% | 100.0% |
| `CP005` | Swallowed Error | 4 | 4 | 0 | 0 | 100.0% | 100.0% |
| `CP006` | Mocked Production Logic | 1 | 1 | 0 | 0 | 100.0% | 100.0% |
| `CP007` | Hardcoded Secret | 2 | 2 | 0 | 0 | 100.0% | 100.0% |
| `CP008` | Excessive Mocking | 1 | 1 | 0 | 0 | 100.0% | 100.0% |

## Honest Scope & Unsupported Defect Classes

These numbers measure CodeProof's **8 static AST rules** on curated single-file test cases. They do **not** claim universal bug detection. Known unsupported classes in v0.4.0 include:
- Concurrency race conditions and non-deterministic data races.
- Semantic business-logic or authorization flaws that have real code and non-tautological assertions.
- Semantically equivalent mutants.
- Runtime branch coverage verification (planned for v0.5).
