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

**When 0 tests ran** (1.0.0-rc.6): when the runners say so, and nothing in the output says that some test ran. Known are, among others, Cargo and nextest, Go, pytest and unittest, Node's own runner, Mocha, Jest, Vitest, Deno, Bun and Playwright, Maven and Gradle, Minitest, test-unit and RSpec, PHPUnit, .NET, CTest and GoogleTest, XCTest and Swift Testing, and ScalaTest. A run in which every test was skipped counts as none where the runner says how many ran. Older versions of unittest do not: `Ran 1 test`, `OK (skipped=1)` can be one skipped test, or one that ran beside a skipped class. Only an explicit zero counts: many set-ups print no numbers (`mvn -q`, a silent reporter, a wrapper script), and then the exit code is the only evidence, which the report says with `traced`. A results file (`[project] results`) that lists a test that ran is believed over the console, and one in which none ran counts as a zero, unless the console says that some did (1.0.0-rc.7).

Since 1.0.0-rc.7 these are zeros too:

- **A run that only lists, compiles or plans.** By the output (`1 test collected`, `Executable unittests …`, `:test SKIPPED`), or by the command: `pytest --co`, `jest --listTests`, `go test -c`, `cargo test --no-run`, `gradle test --dry-run`, `mvn -DskipTests`, `ruby -c` and the like. The command counts only if every part of it does no more than that; beside anything else, known or not, the output decides. Of `npm test` and `yarn test` the parts are the commands that npm and yarn print before they run them, so with `--silent`, behind a pipe or `>`, and in yarn 2 and later, they are not seen. After `gradle build -x test` a task that is not known to only build (`smoke`) may have run tests, so then no zero is claimed. An option in `.mocharc` or `.rspec`, or within a script, is not seen either. If the output then says that a test passed, that is believed, but for `mocha --dry-run`, `rspec --dry-run`, `go test -list` and `go test -exec true`, which say so of tests that they did not run.
- **`node --test` with only the results of files.** Node reports a file as passed when its filter left out every test in it. If the file, or a file beside it that it imports `test`, `it`, `describe` or `suite` from, takes them from `node:test`, and no test of its own is in the output, none ran. A script of plain assertions still counts, and so does a file in which a test may be called as the file is: its name, `__filename`, `import.meta` or `process.argv` stands in it. The `dot` reporter prints no names, so there it cannot be told.
- **The middle of a long output.** Of each stream the first and last 512 KiB are kept, and what lies between is read for whether tests ran, up to 64 MiB of each stream. If there is more, no zero is claimed, since what was not read may hold a test that ran.

The runner's own sum decides. A single line that says `ok` counts only where there is no sum, and never if it is that of a suite or of a test marked `TODO`. A summary that no known runner writes (`5 passed`, `0 skipped`, each on a line of its own) says nothing.

A runner that prints nothing at all, or writes its results only to a file that is not in `[project] results`, cannot be judged by this.

## 2. Three-State Policy Verdict (`Verdict`) & Exit Codes

- `PASS` (**exit `0`**): `threshold_failures` is empty AND `inconclusive_gates` is empty.
- `FAIL` (**exit `1`**): At least one observed failure in `threshold_failures` (failed baseline tests, blocker findings above max threshold, conclusive mutation score below `min_mutation_score`, or `Failed`/`Weak` required requirement).
- `INCONCLUSIVE` (**exit `3`**): No observed failures, but at least one required gate lacks conclusive evidence (e.g., `--skip-tests` when requirements exist, `min_mutation_score` configured without `--mutate` or with 0 conclusive mutants, or zero-test baseline run).
- Error (**exit `2`**): Invalid CLI arguments, missing config file, blocked `ExecutionPolicy`, or internal I/O failure.

## 3. Orthogonal Mutation Metrics

For `K` killed, `S` survived, `T` timeouts, `C` compile errors, and `I` infrastructure errors across `N = K + S + T + C + I` executed mutants:

$$\text{Conclusive Score} = \begin{cases} \text{None} & \text{if } K + S = 0 \\ \frac{K}{K + S} \times 100\% & \text{otherwise} \end{cases} \qquad \text{Conclusive Rate} = \begin{cases} \text{None} & \text{if } N = 0 \\ \frac{K + S}{N} \times 100\% & \text{otherwise} \end{cases}$$

**Tests that share a port** (1.0.0-rc.7). With several `--jobs` (the default), copies of the suite run at the same time. When a run fails and says that a port is in use, the code as it is and then the mutant are run again with nothing else running: if the code as it is fails too, the mutant is an infrastructure error, and otherwise what the mutant does alone counts. A suite that turns out to need one port is run one copy at a time from then on. Other things that copies can share (a database, a file in a fixed place) are not recognised: use `--jobs 1` for such a suite.

Mutation summaries also report `eligible_candidates` (full AST population before `--max-mutants` sampling) alongside `selected_candidates` and `tested`.
