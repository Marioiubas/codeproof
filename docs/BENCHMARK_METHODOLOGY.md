# Benchmark Methodology (`v0.24.0`)

CodeProof Bench (`src/bench.rs`) evaluates static AST and TS/JS data-flow accuracy across three explicitly separated tiers with Wilson score 95% confidence intervals (`wilson_ci_95`, `z = 1.96`).

## Three-Tier Evaluation Design

| Suite Flag | Cases | Composition | Purpose |
| --- | --- | --- | --- |
| `--suite regression` | 210 (114 defective, 96 clean) | `CP001`–`CP008`, `CP016`, `CP017` across Rust, TS, JS, Python, Go, Java | Locked regression baseline: every expected rule must fire (TP 114, FN 0) and no clean case may be flagged (TN 96, FP 0). The 48 cases added in 0.26.0 (T01–T25, U01–U23) are test-declaration forms; the previous release misclassified 30 of them. The 36 added in 0.27.0 (A01–A22, B01–B14) are assertion spellings across all five families; the previous release misclassified 21 of them. |
| `--suite dev` | 80 (41 defective, 39 clean) | `CP009`/`CP012` data-flow cases + edge cases & abstention controls across all 7 languages | Internal development suite used to validate v0.5 rules and clean-control abstention. |
| `--suite heldout --corpus <FILE.json>` | External | Independently authored JSON array (`{ id, language, file_path, expected_defect, source }`) | Independent generalization check; **detectors must never be tuned on a held-out corpus after measuring it**. |

`--suite all` combines `regression`, `dev`, and an optional `--corpus <FILE.json>`.

## Reported Metrics

- **Confusion Matrix**: `TP`, `FP`, `TN`, `FN`
- **Precision, Recall, F1** with **95% Wilson score confidence intervals** (`precision_ci_95`, `recall_ci_95`) overall and per rule
- **False-Verification Rate**: `FN / defective_cases` (proportion of labeled defective samples not flagged by the expected rule)
- **Per-Language Breakdown**: `LangBenchMetrics` (`total_cases`, `tp`, `fp`, `tn`, `fn_count`, `precision`, `recall`)
- **Explicit Unsupported Classes**: documented in `BenchReport.unsupported_defect_classes` (concurrency races, semantic business-logic flaws, equivalent mutants, cross-module interprocedural TS/JS flows)

## Scoring (since 0.24.0)

Detections are scored per **(case, rule)**, not per case:

| Situation | Counted as |
| --- | --- |
| A defective case's expected rule fires | TP for that rule |
| A defective case's expected rule does not fire | FN for that rule |
| Any other rule fires on any case (a clean case, or a second rule on a defective case) | FP for the rule that fired; a defective case's extra rules are listed in `misclassified` with `kind: "wrong_rule"` and counted in `wrong_rule_detections` |
| A clean case with no detection | TN |

Before 0.24.0 a defective case counted as one TP as long as its expected rule fired, so a second rule firing on it was never counted (audit finding O5). The re-score lowers the published precision of the authors' own fixtures. Recall is unchanged:

| Suite | TP | FP (all wrong-rule) | TN | FN | Precision | Recall |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| regression | 30 | 5 | 30 | 0 | 85.7% | 100% |
| regression (0.26.0, 108 cases) | 55 | 5 | 53 | 0 | 91.7% | 100% |
| regression (0.27.0, 144 cases) | 77 | 5 | 67 | 0 | 93.9% | 100% |
| regression (1.0.0-rc.2, 210 cases) | 114 | 0 | 96 | 0 | 100% | 100% |
| dev | 41 | 16 | 39 | 0 | 71.9% | 100% |
| dev (1.0.0-rc.2, 80 cases) | 41 | 0 | 39 | 0 | 100% | 100% |
| dev (1.0.0-rc.9, 80 cases) | 40 | 1 | 39 | 1 | 97.6% | 97.6% |

The wrong-rule detections are rules that co-occur on the same fixture: CP003 (no assertion) next to an expected CP004 (tautological assertion), and CP009 or CP003/CP004 next to an expected CP012. Since 1.0.0-rc.9 it is CP013 next to an expected CP008 (`DEV-D19`, which asserts what its own `jest.fn()` gives back). The miss is `DEV-D28`: it calls the name that `from app.billing import charge_card` bound before `app.billing.charge_card` was patched, which is the original. Whether a co-occurring finding is a defect in its own right is a labelling question the fixtures do not answer, so until they do, the detection counts against precision.

## Undefined ratios are `null`

A ratio with a zero denominator is undefined. It is not 100%:

- `precision`, `recall`, `f1` and `false_verification_rate`, overall, per rule and per language, are `Option<f64>`. The JSON carries `null` and the terminal and Markdown output print `n/a`. Before 0.24.0 an empty corpus reported 100% precision and recall (audit finding O4).
- `precision_ci_95` and `recall_ci_95` are `null` when their denominator is zero.
- `headline_suppressed` is a string, and the headline percentages are not printed, when any rule in the suite has between 1 and 4 expected cases (`MIN_RULE_CASES = 5`) or the corpus is empty. A suite-wide percentage would hide rules measured on one or two fixtures. Read the per-rule rows instead. The JSON still carries the numbers.
- `bench` exits 1 after printing the report when the run is not a measurement: an empty corpus, or a `heldout` corpus with no defective or no clean cases.

## Corpus drift (`scripts/corpus.sh`)

The corpus job scans pinned real repositories and compares them with `corpus/baseline.json`. It fails when:

- a rule's count rises above the baseline;
- a rule's count drops by more than 10% and by more than 2 findings;
- files scanned or tests found drop by more than 2%;
- a baseline repository produced no result, or a scanned repository has no baseline.

Run it with `--update` to accept an intended change.
