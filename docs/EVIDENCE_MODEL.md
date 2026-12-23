# CodeProof Evidence Model (v0.4.0)

CodeProof separates **what evidence was collected** from **whether policy gates passed**, and never treats missing or inconclusive checks as passing.

## 1. Six-State Requirement Evidence (`EvidenceStatus`)

| State | Meaning |
| --- | --- |
| `Verified` | Static checks passed, mapped active tests >= `min_assertions`, runtime tests executed and passed (>0 tests), and any mapped mutation run produced conclusive kills with 0 survivors. |
| `Failed` | An observed defect or failure occurred: blocker static finding (`PlaceholderImpl`, `HardcodedSecret`), all mapped tests skipped, fewer assertions than `min_assertions`, or baseline test failure. |
| `Weak` | Runtime tests passed, but surviving mutants or non-blocker findings (`SwallowedError`, `ExcessiveMocking`) exist in mapped files. |
| `Inconclusive` | Runtime tests timed out or executed 0 tests, or mapped mutation candidates produced 0 conclusive outcomes. |
| `NotTested` | No tests matched the requirement, or runtime test execution did not run (`--skip-tests` or missing `test_command`). |
| `NotApplicable` | Configured requirement does not apply to the target policy. |

**When 0 tests ran** (1.0.0-rc.6): when the runners say so, and nothing in the output says that some test ran. Known are Cargo and nextest, Go, pytest and unittest, Node's own runner, Mocha, Jest, Vitest, Deno, Bun and Playwright, Maven and Gradle, Minitest, test-unit and RSpec, PHPUnit, .NET, CTest and GoogleTest, XCTest and Swift Testing, and ScalaTest. A run in which every test was skipped counts as none where the runner says how many ran. Older versions of unittest do not: `Ran 1 test`, `OK (skipped=1)` can be one skipped test, or one that ran beside a skipped class. Only an explicit zero counts, and not in an output that was cut off at 1 MiB: many set-ups print no numbers (`mvn -q`, a silent reporter, a wrapper script), and then the exit code is the only evidence, which the report says with `traced`. A results file (`[project] results`) that lists a test that ran is believed over the console.

## 2. Three-State Policy Verdict (`Verdict`) & Exit Codes

- `PASS` (**exit `0`**): `threshold_failures` is empty AND `inconclusive_gates` is empty.
- `FAIL` (**exit `1`**): At least one observed failure in `threshold_failures` (failed baseline tests, blocker findings above max threshold, conclusive mutation score below `min_mutation_score`, or `Failed`/`Weak` required requirement).
- `INCONCLUSIVE` (**exit `3`**): No observed failures, but at least one required gate lacks conclusive evidence (e.g., `--skip-tests` when requirements exist, `min_mutation_score` configured without `--mutate` or with 0 conclusive mutants, or zero-test baseline run).
- Error (**exit `2`**): Invalid CLI arguments, missing config file, blocked `ExecutionPolicy`, or internal I/O failure.

## 3. Orthogonal Mutation Metrics

For `K` killed, `S` survived, `T` timeouts, `C` compile errors, and `I` infrastructure errors across `N = K + S + T + C + I` executed mutants:

$$\text{Conclusive Score} = \begin{cases} \text{None} & \text{if } K + S = 0 \\ \frac{K}{K + S} \times 100\% & \text{otherwise} \end{cases} \qquad \text{Conclusive Rate} = \begin{cases} \text{None} & \text{if } N = 0 \\ \frac{K + S}{N} \times 100\% & \text{otherwise} \end{cases}$$

Mutation summaries also report `eligible_candidates` (full AST population before `--max-mutants` sampling) alongside `selected_candidates` and `tested`.
