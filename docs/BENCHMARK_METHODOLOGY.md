# Benchmark Methodology (`v0.5.0`)

CodeProof Bench (`src/bench.rs`) evaluates static AST and TS/JS data-flow accuracy across three explicitly separated tiers with Wilson score 95% confidence intervals (`wilson_ci_95`, `z = 1.96`).

## Three-Tier Evaluation Design

| Suite Flag | Cases | Composition | Purpose |
| --- | --- | --- | --- |
| `--suite regression` | 60 (30 defective, 30 clean) | `CP001`–`CP008` across Rust, TS, JS, Python, Go, Java | Locked regression baseline; must remain unchanged and 60/60. |
| `--suite dev` | 40 (20 defective, 20 clean) | `CP009`/`CP012` data-flow cases + edge cases & abstention controls across all 7 languages | Internal development suite used to validate v0.5 rules and clean-control abstention. |
| `--suite heldout --corpus <FILE.json>` | External | Independently authored JSON array (`{ id, language, file_path, expected_defect, source }`) | Independent generalization check; **detectors must never be tuned on a held-out corpus after measuring it**. |

`--suite all` combines `regression`, `dev`, and an optional `--corpus <FILE.json>`.

## Reported Metrics

- **Confusion Matrix**: `TP`, `FP`, `TN`, `FN`
- **Precision, Recall, F1** with **95% Wilson score confidence intervals** (`precision_ci_95`, `recall_ci_95`) overall and per rule
- **False-Verification Rate**: `FN / defective_cases` (proportion of labeled defective samples not flagged by the expected rule)
- **Per-Language Breakdown**: `LangBenchMetrics` (`total_cases`, `tp`, `fp`, `tn`, `fn_count`, `precision`, `recall`)
- **Explicit Unsupported Classes**: documented in `BenchReport.unsupported_defect_classes` (concurrency races, semantic business-logic flaws, equivalent mutants, cross-module interprocedural TS/JS flows)
