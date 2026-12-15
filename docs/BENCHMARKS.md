# CodeProof Bench

> **Read this first.** The bench measures *conformance*: whether each rule fires on fixtures the CodeProof authors wrote to exhibit (or avoid) that rule's defect. 100% here means the rules behave as specified on known cases. It is **not** an estimate of precision or recall on real code, and small per-rule `n` means wide confidence intervals (one case gives a 95% recall interval of roughly [21%, 100%]). `codeproof bench` prints each rule's `n` and interval, and `n/a` for rules with no cases. The tables below are a v0.4.0 snapshot; run the command for current numbers.
>
> Ground-truth changes are recorded in `CHANGELOG.md` under "Bench ground truth".
>
> For behaviour on real code, see the `real-repository corpus` CI job (`scripts/corpus.sh`), which scans twelve pinned public repositories (six since 0.8, six more for Kotlin, C# and Ruby since 0.30) and tracks per-rule finding counts against `corpus/baseline.json`. Those counts are raw and include known false-positive sources listed in the changelog.


`codeproof bench` (the `regression` suite) executes an in-process 192-case benchmark suite since 0.30.0 (144 in 0.27.0, 108 in 0.26.0, 60 before; 0.30 added 16 Kotlin, 16 C# and 16 Ruby cases) spanning Rust, TypeScript, JavaScript, Python, Go, Java, Kotlin, C# and Ruby via `src/bench.rs`. The v0.4.0 snapshot below covers the original 60.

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

## Corpus triage: Kotlin, C# and Ruby repositories (0.30.0)

`corpus/baseline.json` records the findings below for the six repositories added in 0.30. Every finding was read by hand against its rule's definition. "True positive by rule" means the code matches what the rule describes. It does not mean the project's authors consider it a bug: a test that passes when nothing throws is still a test without an assertion.

| Repository | Rule | Count | Verdict |
| --- | --- | ---: | --- |
| square/kotlinpoet | `placeholder_impl` | 8 | True positive: `TODO("Not implemented yet…")` branches in production code. |
| square/kotlinpoet | `skipped_test` | 7 | True positive: `@Ignore`d tests. |
| square/kotlinpoet | `weak_oracle` | 1 | True positive: the test's only check is `assertNotNull`. |
| JakeWharton/timber | `placeholder_impl` | 3 | True positive by rule: empty methods in `FakeCrashLibrary.java`, a sample stub. |
| jbogard/MediatR | `skipped_test` | 4 | True positive: `[Fact(Skip = "Needs license")]` and similar. |
| jbogard/MediatR | `swallowed_error` | 1 | True positive: `catch (Exception) {}` in `ServiceRegistrar.cs`. |
| FluentValidation/FluentValidation | `assertionless_test` | 12 | True positive by rule: "does not throw" tests with no assertion. |
| FluentValidation/FluentValidation | `skipped_test` | 1 | True positive: a skipped benchmark. |
| rack/rack | `assertionless_test` | 4 | True positive by rule: lint, multipart and tempfile tests that rely on no exception. |
| rack/rack | `swallowed_error` | 1 | True positive: bare `rescue` with an empty body in `show_exceptions.rb`. |
| jnunemaker/httparty | `assertionless_test` | 4 | 3 true positive (2 "does not throw" constructor tests, 1 WebMock stub never verified). 1 is a deliberate reflexivity check ("always equals itself"), reported by rule design. |
| jnunemaker/httparty | `tautological_assertion` | 2 | Same reflexivity spec as above: `expect(x).to eq(x)` is meant there. Reported by rule design; a known limitation. |

Before the baseline was recorded, the first scan of these repositories surfaced false positives. These sources were fixed, and `tests/v300_languages_tests.rs` (`corpus_false_positives_stay_fixed`) keeps them fixed:
- Android Lint `.expect*()` chains;
- Kotlin `check()`, and `assertFailsWith<E> { }`, which the grammar parses as a comparison;
- Shouldly's static `Should.Throw`;
- RSpec `it(*args, &block)` wrappers;
- SimpleCov `skip { }` filters;
- expectations in `before` hooks;
- `raise NotImplementedError, "#{kind} …"` in abstract dispatch methods.

The six repositories pinned before 0.30 report the same counts as under 0.29.
