# CodeProof Bench

> **Read this first.** The bench measures *conformance*: whether each rule fires on fixtures the CodeProof authors wrote to exhibit (or avoid) that rule's defect. 100% here means the rules behave as specified on known cases. It is **not** an estimate of precision or recall on real code, and small per-rule `n` means wide confidence intervals (one case gives a 95% recall interval of roughly [21%, 100%]). `codeproof bench` prints each rule's `n` and interval, and `n/a` for rules with no cases. The tables below are a v0.4.0 snapshot; run the command for current numbers.
>
> Ground-truth changes are recorded in `CHANGELOG.md` under "Bench ground truth".
>
> For behaviour on real code, see the `real-repository corpus` CI job (`scripts/corpus.sh`), which scans six pinned public repositories and tracks per-rule finding counts against `corpus/baseline.json`. Those counts are raw and include known false-positive sources listed in the changelog.


`codeproof bench` (the `regression` suite) executes an in-process 144-case benchmark suite (`77` deliberately defective cases + `67` clean control cases since 0.27.0; 108 in 0.26.0, 60 before) spanning Rust, TypeScript, JavaScript, Python, Go, and Java via `src/bench.rs`. The v0.4.0 snapshot below covers the original 60.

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
