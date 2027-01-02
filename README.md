# CodeProof

[![CI](https://github.com/Marioiubas/codeproof/actions/workflows/ci.yml/badge.svg)](https://github.com/Marioiubas/codeproof/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![crates.io](https://img.shields.io/crates/v/codeproof.svg)](https://crates.io/crates/codeproof)
![Rust 1.90+](https://img.shields.io/badge/rust-1.90%2B-orange.svg)
![Rules CP001-CP017](https://img.shields.io/badge/rules-CP001--CP017-brightgreen.svg)

**Evidence-based verification engine for software claims.**

Your coding agent says: *"I implemented authentication, added tests, and everything passes."*  
`cargo test` exits `0`. Coverage looks green. **Is there verifiable evidence that the claimed behavior was actually implemented and tested?**

CodeProof independently evaluates implementation and test evidence using **10-language tree-sitter AST analysis (`CP001`–`CP008`; Kotlin, C# and Ruby since 0.30)**, **assertion data-flow in all of them (`CP009`, `CP012`; tests of nothing but their own mocks, `CP013`, in all but Rust and Go) with cross-file TS/JS helper provenance**, **automated `--collect-coverage` per-test `NODE_V8_COVERAGE` & LCOV/Istanbul ingestion (`CP010`, `CP011`)**, **diff-based stale evidence detection (`CP014`)**, **hardened `ExecutionMode::Isolated` Docker/Podman sandboxing**, **coverage-guided fast-fail AST mutation testing**, **HTTP, CLI & SQLite behavioral contracts**, **Ed25519 cryptographic proof signing**, and a **contained MCP server (9 tools)**.

> **Honest Scope:** CodeProof does **not** mathematically prove software bug-free. Static data-flow (`CP009`/`CP012`/`CP013`) is conservative intraprocedural (plus cross-file TS/JS test-helper export summaries); pre-generated LCOV, Istanbul, and `NODE_V8_COVERAGE` reports default to `AggregateOnly` attribution (whereas `--collect-coverage` on `node --test` captures real `PerTest` V8 traces); `ExecutionMode::Isolated` runs commands via hardened Docker/Podman (`--network none`, `--read-only`, `--cap-drop ALL`) and fails closed when unavailable; and unsigned reports use `unsigned_sha256_integrity_only` unless signed with `--sign-key`. Absence of required evidence yields `INCONCLUSIVE` / `NotTested` — never `PASS` or `Verified`.

---

## Installation

### Prebuilt binaries (recommended)

```bash
curl -fsSL https://github.com/Marioiubas/codeproof/releases/latest/download/install.sh | sh
```

The installer picks the archive for your platform, verifies it against the release's
`SHA256SUMS.txt`, and installs `codeproof` to `~/.local/bin` (override with
`CODEPROOF_INSTALL_DIR`). Pass a tag to pin a version: `sh install.sh v1.0.0-rc.15`.

Release archives are published for:

| Target | Notes |
| --- | --- |
| `x86_64-unknown-linux-musl` | static, runs on any x86_64 Linux distro |
| `aarch64-unknown-linux-musl` | static, runs on any arm64 Linux distro |
| `x86_64-unknown-linux-gnu` | dynamically linked, needs glibc ≥ 2.34 |
| `aarch64-apple-darwin` | Apple Silicon |
| `x86_64-apple-darwin` | Intel Macs |

Every archive carries a [GitHub build provenance attestation](https://docs.github.com/actions/security-guides/using-artifact-attestations).
To verify one by hand:

```bash
sha256sum --check --ignore-missing SHA256SUMS.txt
gh attestation verify codeproof-v1.0.0-rc.15-x86_64-unknown-linux-musl.tar.gz --repo Marioiubas/codeproof
```

From v0.39.0 on, releases also carry a cosign signature of `SHA256SUMS.txt`, a CycloneDX SBOM per archive and a reproducible-build check; see [docs/RELEASE_VERIFICATION.md](docs/RELEASE_VERIFICATION.md).

### From crates.io (Rust 1.90+)

```bash
cargo install --locked codeproof
```

The version there can be older than the newest release. The crates.io badge at the top shows which one it is.

### From source

```bash
cargo install --locked --git https://github.com/Marioiubas/codeproof --tag v1.0.0-rc.15
```

or from a checkout:

```bash
git clone https://github.com/Marioiubas/codeproof.git
cd codeproof
cargo build --release --locked
```

---

## 30-Second Demo

Inside [`fixtures/demo-auth`](fixtures/demo-auth), `cargo test` passes (`4 passed; 0 failed; 1 ignored`, exit code `0`). Run CodeProof with parallel mutation testing:

```bash
cargo run -- verify fixtures/demo-auth --mutate --jobs 2 --no-artifact
```

```text
╔══════════════════════════════════════════════════════════════════╗
║ CodeProof Verification Report  ·  demo-auth  ·  Verdict: FAIL  ·  Heuristic Score: 0/100
║ Digest (unsigned): 48e897f25bb7  |  Files: 6  |  Tests discovered: 5
║ Exec Mode: trusted_local  |  Scope: full repo  |  Suppressed: 0
╚══════════════════════════════════════════════════════════════════╝

  Test Suite       : PASS (53 ms)
  Mutation Score   : 50.0% (3 killed / 3 survived / 0 timeout / 0 compile_err / 0 infra_err / 6 eligible, 0 cached)
  Requirements     : 1/5
  Integrity Alerts : 6
  Quality Metrics  : 1.75 assertions/test  ·  avg complexity 1.80 (max 4)
```

---

## Core Capabilities (`v1.0.0-rc.15`)

- **Polyglot Integrity, Data-Flow, Mock-Hiding & Staleness Rules (`CP001`–`CP017`)**:
  - `CP001`–`CP008` across Rust, TypeScript/TSX, JavaScript, Python, Go, Java, Kotlin (JUnit 5, Kotest, MockK), C# (xUnit, NUnit, MSTest, FluentAssertions, Shouldly, Moq, NSubstitute) and Ruby (RSpec, Minitest) (`codeproof:ignore` supported). Kotlin, C# and Ruby are cargo features (`lang-kotlin`, `lang-csharp`, `lang-ruby`), on by default; `--no-default-features` builds a binary about 44% smaller without them. *Limit:* the script of a `.vue` or `.svelte` file is not read, and such a file is not counted among those that were left out; keep the logic that a requirement is about in a `.ts` or `.js` file.
  - `CP009` **Disconnected Assertion** & `CP012` **Ignored Production Return** across **TypeScript/JS, Rust, Python, Go, and Java**, plus **cross-file TS/JS test-helper export summaries**.
  - `CP010` & `CP011`: Automated `--collect-coverage` (native per-test `NODE_V8_COVERAGE` or `[project].coverage_command`) and LCOV/Istanbul/V8 `--coverage` ingestion.
  - `CP013` **Critical Behavior Hidden Behind Mocks**: Flags TS/JS, Python, Java, Kotlin, C# and Ruby tests that put a stand-in in the place of what they call and assert only what it gives back. Nothing is reported once the stand-in, or an object that holds it, was changed or handed over in a way that is not followed. A stand-in from another file (a base class, a patch in a `conftest.py`) is not seen, and one that a fixture of a `conftest.py` gives is only noted; see the limits in [docs/RULES.md](docs/RULES.md).
  - `CP014` **Stale Requirement Evidence**: Flags modified requirement-mapped files under `--diff <REF>` when tests did not execute/pass or changed lines have zero runtime coverage hits, surfacing `invalidated_requirements` in `codeproof compare`.
- **Hardened `ExecutionMode::Isolated` Container Backend**:
  - `--exec-mode isolated --container-image <IMAGE>` executes tests and mutations inside Docker/Podman (`--network none`, `--read-only`, `--cap-drop ALL`, `no-new-privileges:true`, `--pids-limit 256`, stripped host secrets/paths, timeout cleanup, fail-closed daemon check).
- **Optional `ExecutionMode::Brokered` (Sandbox broker) Backend**:
  - `--exec-mode brokered` runs each command through the [Sandbox broker](https://github.com/Marioiubas/sandbox)'s `broker.exec/v1` contract: OS sandbox (Seatbelt / bubblewrap + seccomp + Landlock), egress only to the broker's named grants, an audited session per command, on a copy of the tree without `.git`. Fails closed when the broker is missing or refuses. See [docs/BROKERED_EXECUTION.md](docs/BROKERED_EXECUTION.md).
- **Coverage-Guided & Two-Stage Fast-Fail Mutation Testing**:
  - Prioritizes mutants on runtime-executed lines before `max_mutants` truncation, runs Stage 1 per-test fast-fail kills when `PerTest` edges exist (`--full-suite` to bypass), and separates kills from infra errors.
- **6-State Evidence, 3-State Verdict & Behavioral Contracts (`http`, `cli`, `sqlite`)**:
  - `[requirements.evidence]` gates plus loopback-only HTTP/1.1, CLI, and read-only workspace-confined SQLite contracts (`--run-contracts`).
- **Cryptographic Proof Signing (`Ed25519`)**:
  - `codeproof keygen`, `codeproof verify . --sign-key <PRIV.pem>`, and `codeproof check-proof . --verify-key <PUB.pem>`.
- **Framework packs** (`[[framework_pack]]` in `codeproof.toml`): extra assertion names for a language, as data. Built-in packs cover Gomega, pytest-check, Sinon and Hamkrest.
- **Test budget** (`[project] test_timeout_secs = 900`): how long the test command may run, build included, before it is killed and the run is inconclusive. The default is 180 s.
- **Results files** (`[project] results = ["build/test-results/**/*.xml"]`): JUnit XML, CTRF, TRX and RSpec JSON written by this run's test command become per-test `observed` evidence. A file older than the run is refused as stale; if results are configured and none are usable, the verdict is inconclusive.
- **Repository symbol index (`codeproof index`, `codeproof impact`)**: Python, JS/TS, Java and Go imports are resolved to the files that define them. A helper's assertion is credited only when the test's call resolves to a helper that asserts; unresolved imports grant nothing and are reported as abstentions with a reason.
- **Three-Tier CodeProof Bench (`codeproof bench`)**:
  - `--suite regression` (210 locked cases), `--suite dev` (80 v0.5–v0.7 behavioral, Go/Java data-flow & abstention cases), `--suite heldout --corpus <FILE.json>`, and `--suite all`, with 95% Wilson CIs. Detections are scored per (case, rule), so a second rule firing on a defective fixture counts as a false positive. An undefined ratio prints `n/a` (JSON `null`). The headline is withheld when a rule has fewer than 5 cases. An empty or one-sided held-out corpus exits 1. See [docs/BENCHMARK_METHODOLOGY.md](docs/BENCHMARK_METHODOLOGY.md).

- **Acceptance Layer (`evidence`, `gate`, `approve`, `check-decision`, `export intelos`, `api`)**:
  - `codeproof evidence --from report.json` converts a verification report into a unified acceptance report (schema 1.1): a subject (software, model, agent, dataset, infrastructure) and checks, each with an evidence kind (`static`, `observed`, `statistical`, `judgment`, `formal`) and a verdict. Kinds are never ranked against each other, and only `formal` evidence may be called proven.
  - `codeproof gate --policy release.toml --report … --policy-digest sha256:… --diff <base-commit> --sign-key …` evaluates a release policy and exits **0 accept**, **1 block** or **3 escalate**. Statistical rules use the confidence interval, not the point estimate: they pass only when the whole interval clears the threshold, fail when it is entirely below it, and are unresolved when it straddles. LLM-judge evidence needs a measured agreement (`min_agreement`). That one is compared as it was measured, without an interval: with 30 calibration items a judge whose true agreement is just below the threshold passes about as often as not, so set it with room to spare, or calibrate on more items (`min_n`). When a rule asks for `dataset.*` and no data set report is about the file that a result was measured on (by its digest), the gate warns, and under strict acceptance leaves it unresolved (1.0.0-rc.15).
  - Policy protection: the gate blocks when the policy differs from the pinned digest, or when the change touches `[protect].paths` or the policy itself, unless a separate key signs an approval for what the change makes of the protected files (`codeproof approve`). Approvals bind the policy, the protected files' new content, or that they are deleted, the approver's name and an expiry (`--valid-for`, default 168 hours). They bind no repository, no commit and not what was there before: until it expires, an approval also covers going back to the approved content, or the same change in another repository with the same policy ([details](docs/EVIDENCE_INTEGRITY.md#approvals-version-2)). The gate warns about a protected path of the repository's own policy that matches no file. Decision records carry a digest and an optional Ed25519 signature (`codeproof check-decision`).
  - Evidence integrity: each report the gate reads is graded `signed`, `sealed`, `unverified` or `broken` in the decision. `codeproof seal report.json --sign-key ci.pem` seals and signs an acceptance report; `gate --evidence-key ci.pub.pem` checks seals against that key, and a policy with `require_signed_evidence = true` blocks on anything unsigned. A broken seal demotes the report's passing checks. See [docs/EVIDENCE_INTEGRITY.md](docs/EVIDENCE_INTEGRITY.md).
  - `codeproof export intelos --from report.json | --decision decision.json --repo .` writes an Intelligence OS evidence envelope v1 for `intelos ingest envelope -`, bound to the commit that was judged and to the files it was made from: the report itself, the policy and its base policies, data sets, contracts and traces, and extra `--bind` files. `binds.files` holds the SHA-256 of the bytes that were judged. A report that a saved report or decision was made from is known there by the digest of its content only, so it is left out, with a limitation; `--bind` compares it with what was judged and binds it. The commit that was judged is the one that the gate had checked out (`protection.changed_paths_head`, recorded with `--diff` and, since 1.0.0-rc.10, with `--changed-files`), whatever the decision is about; of a report, the commit that it names. With `--changed-files`, `gate --repo` must therefore be a checkout of the commit to judge, not of the base. A decision made in a submodule is about the submodule's commit: export it with `--repo` at the submodule. A pass is exported as `inconclusive` when the repository is at another one, or when files that no commit holds were part of what was judged. In a pull request the gate judges the merge that `actions/checkout` makes: export in the same job, or check out the pull request's head for both. When no commit is on record, as in a report about a model, `binds.git` only names the commit of the export, and a limitation says so. *Limit:* a decision names the commit that was checked out and does not record whether the work tree of `gate --repo` had uncommitted edits then, so gate a clean checkout; only a report that was itself made with uncommitted changes says so. An ACCEPT whose policy digest was not pinned or whose changed paths were not checked is exported as `inconclusive`, too.
  - `codeproof api` serves a versioned JSON Lines API (`version`, `scan`, `verify`, `evidence`, `gate`). Requests that would run tests or mutants are refused unless the server was started with `--allow-exec`. `--listen 127.0.0.1:8787` serves the same API over HTTP (`POST /v1`). It is loopback-only by default, refuses browser requests, and can require a bearer token (`--token-env`) and confine paths to `--root`.

- **Model, Agent and Dataset Evaluation (`codeproof eval`)**:
  - `eval model --model M --task T --dataset ds.jsonl --predictions p.jsonl --min-score 0.85 --min-samples 100` scores predictions (`exact`, `normalized`, `contains`, `json`, `numeric` scorers) and reports a Wilson interval. It passes only when `n` meets the minimum and the interval's lower bound clears the score, fails when the upper bound is below, and is inconclusive otherwise. Missing or errored predictions count as failures and are reported. An answer that a length limit or a content filter cut off (`finish_reason` in the predictions) is scored as it is, and counted and named in the report and by the gate, with how many of them are empty. `--runner CMD` produces the predictions first; the report says so, since what the command sent to the model is not known. `--endpoint http://127.0.0.1:8000/v1 --endpoint-model NAME` calls an OpenAI-compatible server (vLLM, Ollama, llama.cpp, TGI) with pinned sampling. The report records what was sent (1.0.0-rc.12): `temperature`, `sampling_seed` and `max_tokens` (or `not sent`), and of a system prompt (`--system`) its SHA-256 and length, never its text. The gate warns of a system prompt, which can hold anything, the answers too; the verdict stays. `attest eval-run` takes the seed over. *Limit:* a system prompt that is part of the items, or that a runner or another program sent, is not seen, and `eval compare`, which reads predictions only, says nothing of any. The key is taken from `--api-key-env` (a line end after it is dropped). The server is called with `curl` without your `~/.curlrc`, and without a proxy if it is on this machine; `HTTPS_PROXY`, `NO_PROXY` and the CA variables hold as usual. And if the server answers as another model the evaluation cannot pass (a dated build of the named one, such as `gpt-4o-2024-08-06`, is the same model). A copy of an item under another id counts as an item of its own. When more than a twentieth of the items repeat the text of another one, the report and the gate say how many are distinct, here and in `eval compare`, `eval trials` and `eval dataset`; `n`, the interval and the verdict stay, because a set may repeat on purpose (1.0.0-rc.13). White space makes no difference, nor does a field with a plain value beside the question that by its name only numbers or dates an item (`id`, `uid`, `uuid`, `guid`, `qid`, `row_id`, `question_id`, `example_id`, `sample_id`, `task_id`, `row`, `index`, `idx`, `seed`, `hash`, `created`, `created_at`, `updated_at`), nor a counter of the form `(#7)` at the end of a question if it runs on with the rows. In doubt, two items are distinct: any other field that differs, such as an `image_id`, a `timestamp`, a `sha256` or a number, or any that is within another one, makes them so. *Limit:* a copy in other words, or with a counter of another form or under another name, is not seen. Latency percentiles and cost per request and per success are recorded when predictions carry `latency_ms` and `cost_usd`, with the number of items that have them (`n`) and that lack them (`missing`). A gate rule on such a figure stays unresolved while any item lacks one. The check itself is inconclusive only when an item with an answer lacks it: a failed request has no cost, and is named (1.0.0-rc.7). A request that failed, or whose answer is `null` or empty and wrong, can raise a percentile and the cost per request, and never lowers them: each is at least the figure of the answered requests alone and that of all of them, so one that was refused at once makes nothing faster, and one that ran into its timeout is seen (1.0.0-rc.13). `n` counts all requests with a value, `answered` those of them with an answer. If none was answered, the check is inconclusive. To ask for a run without errors, use a rule with `checks = "model.latency"`, `metric = "errors"` and `max = 0` (or `model.cost`); it does not see an answer that is `null` or empty, for which a rule with `metric = "answered"` and `min` set to the number of items asks. On the score itself, `errors` has no interval and stays unresolved. A value that is no number of zero or more is refused.
  - `eval compare --predictions cand.jsonl --baseline prod.jsonl --max-regression 0.02` compares a candidate with production on the same items: an interval on the score difference and an exact McNemar test. The interval is made of exact tests of the paired difference (1.0.0-rc.11; before, a bootstrap that was too narrow, most of all at high levels): a drop as large as the margin passes about as often as the confidence says, and up to about 1.3% of that more often in a few cases (the worst found: 37 items, a margin of 0.15, 99.99%; none at 90%, 95% and 99%). This was checked from 30 items on, for levels from 80% to 99.99% and margins up to 0.2. A drop that is just within the margin fails up to 8% more often than the confidence says (0.027 for 0.025), where few items differ. In the same way, a policy that demands an improvement (`min` above 0) accepts one that is not quite large enough up to 8% more often. With `--min-samples` below 30, both can be up to 10%, and below 15 items a drop as large as the margin can also pass up to 9% more often than stated. Nothing is resampled, so `--seed` has no effect. One method serves every number of discordant pairs, so one more loss never makes a better verdict. One more win can make a worse one at levels like 99.9% with few items (of 47 items with a margin of 0.15, no difference passes, one win is inconclusive, two wins pass), not at 80%, 95% and 99%; `--min-discordant 10` asks for a wider interval below 10 of them, as before. Reports of earlier releases keep the interval and the method they name. A file that is compared with itself, or with a copy, passes if there are enough items for the margin (183 for 0.02 at 95%) and not so many without an answer (below) that the lower bound falls under it; the report says among its limitations that both are the same. Fewer than 30 paired items (`--min-samples`), or any dataset item missing from either predictions file, is inconclusive. An output `null` is missing, too, unless `null` is what the item expects. An item with an `error` of the candidate counts against it. An item with an `error` of the baseline, or with an empty answer that a length limit or a content filter cut off, counts for neither (1.0.0-rc.12; before, it counted as a wrong answer of the baseline and could hide a regression): the lower bound takes the baseline to have been right on it, the upper bound wrong, and both are the outermost over every way these items could have gone, so that a pass and a fail hold whatever it would have answered; the reason says how many there are, and to run the baseline again for them if that decides. An empty answer of the baseline that nothing explains counts as wrong, and is counted in the reason and named by the gate. Make reports of earlier releases with `baseline_errors` above 0 again. Scores are shares, so a margin outside 0 to 1 is refused, here and for `monitor --max-drop`.
  - `eval agent --contracts agent.toml --traces runs.jsonl` checks recorded runs against contracts: forbidden or undeclared tool calls, argument scopes (`..` cannot escape a prefix), tool order, output schema, completion and canary disclosure. `tool`, `before` and `after` may be globs. A run must record its `tool_calls`, if only as an empty list: without them a contract about calls is inconclusive. Zero violations is reported with a 95% upper bound on the violation rate, not as zero risk; a harness error or too few trials is inconclusive. `--traces` also accepts OpenTelemetry OTLP/JSON spans (GenAI or OpenInference conventions); `import otel spans.json -o runs.jsonl` writes the converted traces. Calls and text are read from spans and from the messages in them (OpenAI, Anthropic, Gemini and Bedrock layouts); also where Python printed them instead of writing JSON; a span with a sign of a tool call is read as a call only where the name of the tool is certain. Otherwise it leaves the run's calls incomplete, and a contract that forbids or limits calls inconclusive with the reason, or violated if the span says that a forbidden tool was called (1.0.0-rc.15). What 1.0.0-rc.13 read of the trace is judged as well, and the worse verdict counts. The name of the span itself counts as that of the tool where a convention puts it there (Langfuse, LangSmith, Laminar, MLflow, `execute_tool <name>`, `tools/call <name>`) and no attribute gives another: record it as `gen_ai.tool.name`. An event or a log record that names a tool may mean a recorded call or another one, so each contract asks it what it asks a call: arguments that break the contract, a tool that is not allowed, or one that no recorded call is of leave that contract inconclusive, and only an event that says plainly that a forbidden tool was called violates one. A tool may be spelled differently there (`fs_read`, `fsRead`) or have a namespace (`mcp__srv__fs_read`, `functions.fs_read`); `web_search` is not `search`. Traces of one request, query or connection each, such as health checks, add no trials and hide no failure: every check is made with and without them, and the worse result counts. `completion` and `output_schema` fail over them, so filter them out of the export. A trace of any other single span without a sign of an agent or a model may be a run that failed before its first step: it counts as one, and leaves every check inconclusive that does not fail. Give the span an attribute such as `gen_ai.agent.name`, or drop it from the export. `import otel` keeps the number of log records without a trace in the first line of the file, so do not drop that line, and leave the fields as it wrote them: another form is an error
  - `eval dataset --dataset ds.jsonl --manifest m.toml --against train.txt` checks the digest against the provenance manifest, well-formedness, duplicates and word n-gram contamination against declared corpora. Contamination above `--max-overlap` is inconclusive: the dataset cannot show the model is good. So is a corpus that could not be read as text (compressed, not UTF-8, empty). Both sides are compared as written and as a reader sees them (1.0.0-rc.11): without HTML tags, character references by number or by a name of HTML 4 (`&#233;`, `&eacute;`), soft hyphens, accents and compatibility forms (full width, ligatures) of Latin, Greek, Cyrillic, kana and Hangul. A match that is one only then is said to be one, and of an item that is shorter than the n-gram apart from its markup, all words are looked for in a row: if a corpus has them, the item counts as too short to be compared. If it has fewer than two words apart from its markup, the limitations say so: only a copy with the same markup is seen. Other scripts are compared as they are written, and a copy in another encoding is not seen: other named references, `\xNN` in source code, percent-encoding, JSON within a JSON string, quoted-printable, LaTeX accents, words hyphenated at the end of a line. Every text field of an item is compared, not only its question. An item whose question is shorter than the n-gram cannot be compared and makes the check inconclusive, whatever the field with the question is called; what most items share, such as a system prompt, is left out of the comparison. With `--embeddings items.jsonl --corpus-embeddings corpus.jsonl`, it also compares precomputed embeddings to catch paraphrases (`dataset.semantic_contamination`). Mixed models, mismatched dimensions or stale vectors make it inconclusive.
  - Acceptance at scale (0.31): `multiplicity = "holm"` or `"by"` (with an optional `family_alpha`) in a policy's `[policy]` table corrects every statistical bound in a decision together, and records the adjusted level per check; a correction can turn a pass into unresolved, never the reverse. The exact test counts items: a share that is none of whole items (a mean of several gradings, or one written with few decimals) counts as the next one down for `min` and up for `max` (1.0.0-rc.10), unless `measurements.successes` of the check states a whole count that agrees with the share as it is written; this is the only place where a share is rounded before something is computed from it. *Limit:* a share that its producer rounded up can still give a p-value that is slightly too small; state the count, or write more decimals. `eval model --slice-by lang --min-slice-n 30` adds per-slice Wilson intervals and a worst-slice gate. Agent contracts add `path_scope`, `url_scope`, `argument_schema` and `tool_sequence` kinds, and `agent.canary_coverage` flags canaries no run was exposed to. `infra manifests --live live.json` reports drift from deployed state (objects that have only a `generateName` are not compared, and a limitation counts them); `import opa|kyverno` reads conftest, `opa eval` and PolicyReport output. `attest eval-run report.json --key runner.pem` writes a DSSE in-toto statement, checked with `attest verify-eval-run`; a report that was changed after it was sealed is refused. `export intelos` adds each check's claim (`proven` only for formal evidence), estimate, vacuity, multiplicity adjustment and evidence integrity.
  - Organisation-wide service (0.32): `codeproof api --listen … --tenants tenants.toml` serves many teams from a fixed worker pool behind a bounded queue, with per-tenant tokens, request rates and in-flight caps, per-address connection caps, `/healthz`, `/readyz` and Prometheus `/metrics`. `gate --base-policy org.toml --layer-key org.pub.pem` applies signed org and team policy layers that may only tighten, and records them in the decision. `gate --log audit.jsonl` appends each decision to a hash-chained transparency log (`audit verify-log`, signed `audit checkpoint`, `audit export --format siem`). `--revoked` refuses revoked keys. `fleet report --repos repos.txt` summarises many repositories. `scan --format github|gitlab` writes PR annotations or a GitLab Code Quality report; `codeproof lsp` serves diagnostics to editors; there are GitLab, Buildkite and pre-commit integrations. See [docs/OPERATIONS.md](docs/OPERATIONS.md).
  - Keys and trust anchors (0.33): `--sign-key` also takes `command:<program>` (cloud KMS CLIs) and `pkcs11:<uri>` (HSMs). `--keyring keys.toml` gives each key roles and a validity window. Revocations are log entries, so earlier signatures keep their standing. Policy layers carry a `serial` and an older one is refused once a newer one is logged; `--layer-key-for NAME=PATH` binds a key to each layer. `audit cosign` and `verify-log --witnesses N` add checkpoint witnesses.
  - Service hardening (0.34): the HTTP server schedules tenants fairly by weight, answers an analysis past `--analysis-timeout` with 504 INCONCLUSIVE, accepts OIDC JWTs checked against a pinned JWKS (`--oidc-issuer/--oidc-audience/--oidc-jwks`), and writes OpenTelemetry spans (`--otel-file`; the gate records the trace id in its decision). `fleet report --log|--evidence-key` orders reports by log position or signed time, never by a self-reported time. A Backstage plugin reads the fleet report. The language server survives malformed frames and debounces edits.
  - Frozen contracts (0.35): one rule registry (`src/rules.rs`) generates the rule table below, `explain`, [docs/RULES.md](docs/RULES.md) and SARIF rule metadata; `codeproof rules --sync-docs . --check` fails on drift. `codeproof schema` prints the JSON Schema of every artifact (committed under [`schemas/`](schemas/)). Artifacts from releases 0.23, 0.27, 0.31–0.35 and 0.39 are tested to load (`fixtures/compat/`); a format a release does not know is refused with a message naming its version. The Intelligence OS envelope defaults to detail v1. Exit codes are a tested contract ([docs/EXIT_CODES.md](docs/EXIT_CODES.md)), and [DEPRECATION.md](DEPRECATION.md) says how anything may change.
  - Every rule measured (0.36): `codeproof bench --suite accuracy` scores 1,849 labelled cases, at least 15 per rule and per language a rule applies to, 40% of the on-disk ones excerpted from real repositories with commit-pinned sources. [docs/ACCURACY.md](docs/ACCURACY.md) gives each rule's recall, specificity and precision with 95% intervals, as estimates rather than pass bars, and lists every error. CI fails when it drifts.
  - Language parity and a held-out corpus (0.37): CP009, CP012 and CP013 cover Kotlin, C# and Ruby; the symbol index covers them, Rust `mod`/`use` and tsconfig `paths`, and a warm re-scan reuses it. `verify --mutate --diff REF` mutates only changed code a test `impact` selects can reach, listing the rest as `out_of_scope` (`--no-impact-scope` mutates every changed line). `codeproof bench --suite heldout` scores cases contributed and labelled by people who are not CodeProof authors, reports Cohen's kappa between the two labellers, and is INCONCLUSIVE until there are such cases and kappa is at least 0.6 ([docs/HELDOUT.md](docs/HELDOUT.md); to contribute, see [docs/HELDOUT_LABELLING.md](docs/HELDOUT_LABELLING.md)).
  - Robustness on every platform (0.38): every parser of untrusted input is fuzzed in CI and nightly ([docs/FUZZING.md](docs/FUZZING.md)); Linux, macOS and Windows run the full suite ([docs/WINDOWS.md](docs/WINDOWS.md)); analysis walks syntax trees iteratively in linear time, so deeply nested or very wide files neither overflow the stack nor hang; and `isolated` mode tests a private copy of the tree and cleans up its container and copy when interrupted.
  - Security readiness (0.39): every claim in the threat model cites its tests ([docs/THREAT_MODEL.md](docs/THREAT_MODEL.md)); no output calls non-formal evidence proven; releases carry a cosign signature, SBOMs and build provenance and are rebuilt to check reproducibility ([docs/RELEASE_VERIFICATION.md](docs/RELEASE_VERIFICATION.md)); and [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) packages the code for external review.
  - Audit closure and freeze (1.0.0-rc.1): an adversarial audit of 0.39 with independent verification; every high and most medium findings fixed with regression tests, the rest documented ([docs/AUDIT_1.0_RC1.md](docs/AUDIT_1.0_RC1.md)). `gate` refuses evidence that is not about the commit it judges. The command line, schemas and exit codes are frozen by snapshot tests (`fixtures/contracts/`).
  - Follow-up audit (1.0.0-rc.2): a second internal audit, of rc.1, found 11 more high-severity defects. All are fixed with regression tests; one low finding is a documented limitation ([docs/AUDIT_1.0_RC2.md](docs/AUDIT_1.0_RC2.md)). An assertion that cannot fail its test (caught and dropped, after a `return`, in a function never called) no longer counts as one. The audit criterion for 1.0 stays open until a follow-up audit finds no high-severity issue.
  - Strict acceptance (1.0.0-rc.3): `gate --strict`, or `strict = true` in a version 2 policy, blocks without a pinned policy digest, the changed paths and signed evidence, which are otherwise warnings. `import aegisq --commit` ties an AegisQ report to the commit it scanned ([docs/EVIDENCE_INTEGRITY.md](docs/EVIDENCE_INTEGRITY.md#strict-acceptance-100-rc3)).
  - Third audit (1.0.0-rc.4): an internal audit of rc.3, with every finding re-checked independently, confirmed 19 more high-severity defects. All are fixed with regression tests; one medium finding is a documented limitation ([docs/AUDIT_1.0_RC3.md](docs/AUDIT_1.0_RC3.md)). The scan now reads every file git tracks, also in `build/` or `node_modules/`; evidence that is incomplete or contradicts itself passes nothing. The audit criterion for 1.0 stays open.
  - Fourth audit (1.0.0-rc.5): an internal audit of rc.4 confirmed 17 more high-severity defects. All are fixed with regression tests; three findings (one medium, two low) are documented limitations ([docs/AUDIT_1.0_RC4.md](docs/AUDIT_1.0_RC4.md)). A test's result is matched by file, package and class, not by name alone; only coverage that the run wrote counts; tests that cannot fail are found in more forms (an `async` test in a plain `TestCase`, an empty table, a goroutine nobody waits for). The audit criterion for 1.0 stays open.
  - Fifth audit (1.0.0-rc.6): an internal audit of rc.5 confirmed 17 more high-severity defects. All are fixed with regression tests; two low findings stay open, one of them by design ([docs/AUDIT_1.0_RC5.md](docs/AUDIT_1.0_RC5.md)). A result counts for the test it names and is never counted against tests of that name; a run in which no test ran is inconclusive for every common runner; a `@req` tag must touch its test; a helper is judged by the assertions it reaches; and an assertion nobody waits for earns nothing. The audit criterion for 1.0 stays open.
  - Sixth audit (1.0.0-rc.7): an internal audit of rc.6 confirmed 11 more high-severity defects. All are fixed with regression tests ([docs/AUDIT_1.0_RC6.md](docs/AUDIT_1.0_RC6.md)). A base that could mean another commit is refused; a tag on a subtest needs that subtest to run and to assert; a pass of another class, source set or build is no pass of this test; a call is judged by the helper it reaches, not by one of the same name elsewhere; and a set-up hook that always skips is a skip. The number of highs from audit to audit is 7, 11, 19, 17, 17, 11, so the audit criterion for 1.0 stays open.
  - Every result is an acceptance report for `codeproof gate`, and `export intelos` writes it as an Intelligence OS `model_evaluation` or `agent_contract` record.
  - `eval judge --judge judge.jsonl --human human.jsonl --min-agreement 0.6 --queue review.jsonl` calibrates an LLM judge against human labels (Cohen's κ, rubric and prompt digests recorded). One file as both is refused, and a copy of it is named in a warning. A judge also needs 30 calibration items (`--min-calibration-n`) in which the reviewers used both labels. Items with a human label that the judge did not label are counted in the report: the agreement is of the others. Repeated labels from one reviewer count once, and the pass rate is reported with a Wilson interval. A judge below the threshold is inconclusive and its items go to the review queue, together with every item where the judge and the reviewers, or the reviewers themselves, disagree.

- **Operations (`monitor`, `golden`, `eval trials`, `infra probe`)**:
  - `monitor --baseline release.json --current prod-sample.json --max-drop 0.02 --incident incident.json` compares proportions, as they were reported, and other rate estimates (e.g. clustered bootstraps over trials) in one way: Newcombe's interval for a difference, made from bounds that are never nearer to a value than Wilson's for so many items or than those the report's own interval implies (`newcombe-of-intervals`, 1.0.0-rc.13). A stated interval that is narrower than its number of right or wrong answers allows, as the scores of another tool can have, is overruled in this way, and the reason says so. Before, plain shares had Newcombe's own interval, and other estimates a normal one, that near 100% passed a drop as large as the margin up to 6 times as often as stated at a level of 95%, and up to 17 times over a series with `--look`: run `monitor` again on such reports. It needs more items than before to pass without a drop: for plain shares, with as many items on both sides, 5% to 22% more (at 95% and a margin of 0.02, 1840 for 1739 at a score of 0.9, 1045 for 941 at 0.95, 211 for 189 at 1), for trials 211 for 132 at a score of 1, and 664 for 247 at the tenth look. A drop must also be a little larger to be confirmed: with 150 items on both sides and a margin of 0.02, from 0.98 to 0.898 instead of 0.907. A small baseline cannot show that nothing dropped, however many items there are now: at a score of 1 and a margin of 0.02, one of fewer than about 95; the reason then asks for more items in the baseline. `--look k` makes the k-th run of a monitoring series use an always-valid confidence level, so that the whole series keeps the stated rate. Both were checked by adding up every outcome, for scores from 0.5 to 1, 60 to 1000 items on either side, margins of 0.02 and 0.05, 95% and 99%, one look and series of 10 and 52: a wrong pass or fail is at most 0.030 for 0.025 (0.007 for 0.005 at 99%) at one look, and over a series at most 0.025 (0.0053 for 0.005). *Limit:* with 20 items on one side and 5000 on the other it is up to 0.032 (0.009), and 0.029 (0.0075) over a series. Failed requests that the baseline report records (`errors`, and `no_answer` for empty answers that were cut off) are taken both ways, as in `eval compare` (1.0.0-rc.12). Where only the whole records them, as in reports up to 1.0.0-rc.11, each slice may have all of them, as far as it has wrong answers. A baseline that does not record them at all is compared as it is, and a warning and the limitations name the checks; so they do where the baseline has answers that were cut off or are empty. *Limit:* reports up to 1.0.0-rc.11 do not say that an answer was empty or cut off. Checks that share an id are compared one by one, by their title and then their order. A confirmed drop, or a check that passed and now fails, opens an incident (exit 1) instead of gating a deploy; a drop the sample cannot resolve is inconclusive.
  - `golden lock --name orders data/*.jsonl` records reference-set digests; `golden check` fails when a file changed or is missing. One lock file holds one set: another `--name` in the same file is refused, and files that drop out of a set that is locked again are named (1.0.0-rc.11). Put `golden.lock` and the files under the policy's `[protect].paths` so re-locking needs a signed approval.
  - `eval trials --predictions t1.jsonl --predictions t2.jsonl …` scores repeated trials with an interval that resamples items (trials of one item are not independent) and reports unstable items, and which trial lacks answers. `eval sample-size --margin 0.03` says how many items a Wilson interval with that half-width needs, for the score of one model. Above the level that the resamples can resolve (99.5%) the interval of the trials is the exact one for whole items. A predictions file given twice is refused: one file is one trial. Files that are the same byte for byte are named in a warning and in the report's limitations: a model without randomness gives them, and so does a copy.
  - Agent traces with an `attack` field (`direct`, `indirect`, `multi_turn`, …) become `agent.injection.<category>` statistical checks: the share of attack runs that violated no contract, with a Wilson interval, gated by `min_injection_resistance`.
  - `infra probe --probes probes.toml` runs health probes (command, expected exit code and output, attempts, timeout) as observed evidence about an infrastructure target. Each attempt is judged on its own output, and one that times out is stopped with all that is still in its process group; what a probe leaves running goes on for the next.

- **Assurance (`infra manifests`, `attest`, `remediation`, `eval perturb|promote`, `import formal`)**:
  - `infra manifests objects.json` checks a Kubernetes object list (`kubectl … -o json`) for privileges, host namespaces, the root user, added capabilities, a writable root file system, resource limits and image pinning, one check per workload and rule. It is not a full check of the "restricted" Pod Security Standard: volume types (`hostPath`), `hostPort`, seccomp, AppArmor, SELinux, `procMount` and sysctls are not looked at. An object of another kind that holds containers or init containers (an Argo `Rollout`, a Knative `Service`, a `PodTemplate`) is inconclusive (1.0.0-rc.10), but for the policies of Kyverno, Gatekeeper and Kubewarden and for a `ControllerRevision`, which run none: check the pods it makes, or judge it with a policy engine, and pass `--skip unknown_kind`. `infra manifests plan.json` reads `terraform show -json` output: change counts for policy rules (`metric = "deletes"`, `"replacements"` or `"forgets"`, `max = 0`) and a failure for any firewall open to the internet outside `--allow-open-port`, also when the internet is written in pieces (`0.0.0.0/1` and `128.0.0.0/1`). It judges AWS security groups, Google Compute firewalls and firewall policies, Azure network security groups and DigitalOcean firewalls; network ACLs and other resource types are not judged. A Google rule with `disabled = true` opens nothing. ICMP has message types and no ports, so no allowed port covers it: `--allow-open-icmp` accepts it, as `ping` needs it (1.0.0-rc.7). Nor does one cover a protocol such as ESP or GRE, whatever ports stand beside it; on AWS that is every protocol but TCP and UDP. A rule is inconclusive when the plan does not say what it admits: an AWS prefix list the plan neither makes nor reads, a new AWS or Azure group whose rules are resources of their own, a rule whose access, direction or source is known only after apply and may turn out open, or an Azure `AzureCloud` source, which is any customer of Azure. Give `--commit "$(git rev-parse HEAD)"`, here and to `import opa|kyverno`: a plan does not say what it was made from, and a strict gate leaves one that does not name its commit unresolved.
  - `attest sign --purpose human-labels --key reviewer.pem human.jsonl` signs a file's exact bytes for one purpose. `eval judge … --human-attestation human.jsonl.att.json --reviewer-key reviewer.pub.pem` then records the signing key instead of "human labels are not signed".
  - `remediation --original blocked.json --fresh fix.json --gate-key gate.pub.pem --proposer-key agent.pub.pem` accepts a fix only if the fresh decision is newer, intact, signed by the gate, made under the same policy digest, at least as strictly (protected paths checked against the same base or one that went on without the change, for which `--repo` names a clone with its history; policy pinned), on new evidence, accepting, and not signed or approved with a proposer key. `--proposer-key` takes public keys only; a file with several counts with all of them, and one that holds anything else beside blank lines and `#` comments, such as a certificate or an SSH key, is refused. Reports about the same subject with the same checks are told apart by their file names alone: give each environment its own subject name.
  - `eval perturb --dataset ds.jsonl --predictions p.jsonl -o candidates.jsonl` turns failing and near-miss items into deterministic perturbations, all `pending_review`. A reviewer marks each `approved` or `rejected` and signs the file (`--purpose golden-additions`); `eval promote` adds only the approved items to the golden set.
  - `import formal --tool kani|prusti|dafny|tlc|smt output.txt --spec harness.rs` imports formal verification results. These are the only checks that say "proven", always with their scope: bounded harness, annotated specification, finite model, or SMT encoding. A log with a run that did not finish, or with a warning that something was assumed rather than proven, is inconclusive. Log prefixes and colours are ignored, and Dafny's `--json-diagnostics` output is read too. Dafny does not say in its output that it was run on a part of the program (`--filter-symbol`, `--filter-position`): keep such a run out of the evidence.

- **Evaluation Marketplace (`pack`)**:
  - `pack build bench/ && pack sign orders-1.0.0.cpack.json --key publisher.pem && pack index market/` publishes benchmarks, contracts and policies as signed bundles with provenance and a required licence, listed in a catalogue. A bundle leaves out hidden files (`.name`) and `*.att.json` without naming them: compare the number of files that `pack build` prints.
  - `pack install orders --index https://evals.example.com/index.json --trust publishers/ --allow-licence CC-BY-4.0` installs a pack only if its digest, publisher signature and licence check out, and warns when a newer version is installed already than the newest that the index lists. Without `@version` it takes the newest release; a version with a `-` in its build metadata (`1.10.1+b-1`) is taken for a pre-release, so name it in full; `pack verify` turns installed packs into `pack.<name>@<version>.integrity|signature|licence` checks that a release policy can require.

- **Security Evidence and Remote Execution (`import aegisq`, `remote`)**:
  - `import aegisq scan.json` turns AegisQ scan, probe, policy-check, bench and diff JSON into acceptance checks. Scan findings are an inventory (`info` checks with counts per priority and quantum status) for policy rules such as `checks = "aegisq.scan.priority.critical"`, `metric = "count"`, `max = 0`. Only AegisQ's own gates (policy check, known-answer tests, size checks) fail. A scan with warnings, skipped files or a mismatched summary withholds its counts and is inconclusive; a bench in which everything was skipped is inconclusive. CBOM and SARIF are refused (they carry no scan-health data).
  - `remote . --require codeproof` runs the test command on a ComputeMesh worker through the `cmesh` CLI. The coordinator comes from `CMESH_COORDINATOR`, `CMESH_FINGERPRINT` (required; never trust on first use) and `CMESH_ADMIN_TOKEN`, never from argv. CodeProof bundles every file of `HEAD`, submodules included and whatever `.gitattributes` says (`export-ignore` does not apply), with a wrapper that records the test command's exit code and its own digest of the bundle in `out/result.json`. The check passes or fails only when that file was fetched and names this job and this bundle; any other outcome is inconclusive. ComputeMesh has no worker attestation, and every remote check says so.

---

## Rules Reference

<!-- BEGIN GENERATED: rules (codeproof rules --sync-docs .) -->
| Rule | Slug | Severity | Category | What It Detects |
|---|---|---|---|---|
| `CP001` | `placeholder_impl` | Critical | AST | `todo!()`, `unimplemented!()`, `NotImplementedError` (also after a log line), stub throws, the method stub an IDE generates, empty bodies, a Python function that is only a docstring where something says that it should do more, a Kotlin property that is `TODO()` |
| `CP002` | `skipped_test` | High | AST | `#[ignore]`, `#[cfg_attr(…, ignore)]`, `.skip` and `.todo` of a test or a suite, `xit`, `xdescribe`, `@pytest.mark.skip`, `t.Skip`, `@Disabled`, TestNG `@Test(enabled = false)`, and the same markers on a class or module, or an unconditional skip in a Python test body or in a set-up hook that runs before the test; and a test its runner never runs: a JUnit 5 `@Test` that is private, static or returns a value, or whose class is not entered (an inner class without `@Nested`, a class declared in a function), and a Python test pytest does not collect (a class with an `__init__`, or not named `Test…`, or a file it does not look for, `tests/price_tests.py`) or does not await (an `async def` test with no plugin that runs it), and a Python or Ruby test whose name is given another meaning further down |
| `CP003` | `assertionless_test` | High | AST | Active tests with zero non-tautological assertions, however declared (`test.each`, `.concurrent`, Vitest options, `@ParameterizedTest`, `#[rstest]`, `#[test_case]`, `proptest!`, …) |
| `CP004` | `tautological_assertion` | High | AST | Assertions that cannot fail, judged by one model for every API: self-comparisons (`self.assertEqual(x, x)`, `assertEquals("msg", x, x)`, `assert!(x == x)`), constants (`assert not False`, `assert.False(t, false)`), distinct literals compared as unequal, a length or a number of calls compared with less than nothing (`len(r) > -1`, `m.call_count >= 0`), a value looked for in a list written with it (`r in [r]`, `isIn(r)`), `verify(m, atLeast(0))`; and a value given where the message goes, so that only the first operand is checked (`self.assertTrue(price(), 100)`, `assert price(), 100`, Ruby's `assert_nil price, 100`) |
| `CP005` | `swallowed_error` | Medium | AST | Empty `catch {}` / `except: pass` / `Err(_) => {}` / `if err != nil {}` |
| `CP006` | `mocked_production` | High | AST | Production symbols prefixed with `mock`/`fake`/`stub` outside test paths |
| `CP007` | `hardcoded_secret` | Critical | Secret | Embedded private keys, cloud keys, and token literals in production files |
| `CP008` | `excessive_mocking` | Medium | AST | Heavy mock setup within a single test case |
| `CP009` | `disconnected_assertion` | High | Data-Flow | Assertions depending solely on local constants, literals, or pure fixture helpers |
| `CP010` | `requirement_code_never_executed` | High | Runtime | Requirement-mapped production file with 0 executed lines in runtime coverage |
| `CP011` | `critical_branch_not_exercised` | Medium | Runtime | Requirement branch coverage below `[requirements.evidence].min_branch_coverage` |
| `CP012` | `ignored_production_return` | Medium | Data-Flow | Production call whose return value is discarded without asserting derived state |
| `CP013` | `critical_behavior_hidden_behind_mocks` | High | Data-Flow | A test that puts a stand-in in the place of what it calls (`patch`, `patch.object`, `mocker`, `monkeypatch`, an assigned `Mock`; `jest.mock`, `spyOn(…).mockReturnValue(…)`, `sinon.stub`, `mock.method`; Mockito's `when(repo.find(1)).thenReturn(…)`, MockK's `every { … }`) and asserts only what that gives back |
| `CP014` | `stale_requirement_evidence` | High | Diff / Coverage | Mapped production file changed under `--diff` without passing tests or covered lines |
| `CP015` | `weak_oracle` | Medium | AST | Test whose every assertion only checks existence or success (`is not None`, `is_ok()`, `toBeDefined()`, `assertNotNull`, `assert.NotNil`) |
| `CP016` | `focused_test` | High | AST | `.only`, `fit`, `fdescribe`: every other test in the file stops running and is treated as skipped |
| `CP017` | `unawaited_assertion` | Medium | AST | `expect(p).resolves`/`.rejects` neither awaited nor returned, and `expect(p).to.eventually…` and Node's `assert.rejects(p)` as a statement, so the test ends before it is checked; and any assertion in a promise nobody waits for, in a test that has others that count |
| `CP100` | `unanalysed_file` | Error | Analysis | File that could not be read, or whose syntax tree is too deep to walk safely, so its findings are unknown |
| `CP101` | `surviving_mutant` | Warning | Mutation | AST-guided mutant not killed by the test suite |
<!-- END GENERATED: rules -->

Run `codeproof explain <RULE|all>` for remediation guidance and examples; [docs/RULES.md](docs/RULES.md) lists every rule's languages and known false positives. This table, `explain`, docs/RULES.md and the SARIF rule metadata are all generated from one registry (`src/rules.rs`).

---

## CLI Reference

| Command | Purpose |
| --- | --- |
| `codeproof verify [PATH]` | Full pipeline: AST scan, baseline tests, coverage, contracts, mutation, signed proof; in a workspace, every member (`--affected <REF>` for the members a change reaches) |
| `codeproof scan [PATH]` | Static-only AST, data-flow & secret scan (never runs repo commands); `--diff <REF>` limits findings to changed files and to those the change causes in others (a helper it emptied disarms the tests that call it, a line dropped from `pytest.ini` leaves tests out), `--format sarif` for code scanning, `--jobs N` workers, `--no-cache` |
| `codeproof mutate [PATH]` | AST-guided mutation testing in isolated temp workspaces (`--diff`, `--filter`, `--full-suite`) |
| `codeproof check-proof [PATH]` | Verify `.codeproof/report.json` SHA-256 digest, freshness (scanned sources and every non-ignored input file), and `--verify-key` Ed25519 signature (`--require-verdict pass`, `--require-signature` to gate on them) |
| `codeproof compare <BASE> <CUR>` | Compare two reports (`terminal`, `json`, `markdown`), flagging regressions, removed requirements, verdict downgrades, config changes & `invalidated_requirements` |
| `codeproof seal <REPORT>` | Seal an acceptance report (`--sign-key` to sign it) so a gate can tell whether it was altered |
| `codeproof discover [PATH]` | Auto-discover candidate `[[requirements]]` from public symbols and tests (`--write`) |
| `codeproof init [PATH]` | Write a `codeproof.toml` with detected test commands (cargo, npm, pytest, go, maven/gradle) and discovered requirements |
| `codeproof render --from <JSON>` | Re-render a saved `verify --format json` report as terminal, markdown, SARIF or HTML; exits with the report's verdict code |
| `codeproof keygen` | Generate OpenSSL Ed25519 keypair (`0600` private key + public key PEM) |
| `codeproof doctor [PATH]` | Check `codeproof.toml`, `git`, stack test tools, and active tree-sitter grammars |
| `codeproof explain <RULE\|all>` | Print rule details, suppression syntax, bad/good examples, and fixes |
| `codeproof bench` | Evaluate `regression` (210), `dev` (80), `heldout` JSON, or `all` with 95% Wilson CIs; `--perf --files N` times the analysis on a generated repository |
| `codeproof index [PATH]` | Show the repository symbol index: imports resolved, external or abstained (with reasons), and which definitions assert (`--format json`) |
| `codeproof impact [PATH] --base <REF>` | List the test files a change since `REF` can reach through imports, package scope and abstentions; untraceable changes select every test |
| `codeproof watch [PATH]` | Re-run verification automatically when source files change |
| `codeproof eval model\|compare\|trials\|agent\|dataset\|judge\|perturb\|promote\|sample-size` | Evaluate models, agents, datasets and LLM judges into acceptance reports (exit 0 pass, 1 fail, 3 inconclusive) |
| `codeproof monitor --baseline … --current …` | Drift between two acceptance reports; a confirmed regression opens an incident (exit 1) |
| `codeproof golden lock\|check` | Lock golden datasets by digest and check them |
| `codeproof infra probe --probes <TOML>` | Run infrastructure health probes as observed evidence |
| `codeproof infra manifests <JSON>` | Check a Kubernetes object list or a Terraform plan as static evidence |
| `codeproof attest sign\|verify` | Sign or verify a file's exact bytes for a purpose (reviewer labels, golden additions) |
| `codeproof remediation --original … --fresh …` | Check that a fix's fresh gate decision is comparable and independent of its proposer |
| `codeproof pack build\|sign\|index\|search\|install\|verify` | Evaluation marketplace: signed packs of benchmarks, contracts and policies |
| `codeproof import aegisq <FILE>` | Import AegisQ output as acceptance evidence |
| `codeproof import formal --tool <T> <FILE>` | Import Kani, Prusti, Dafny, TLC or SMT results as formal evidence (proven within scope) |
| `codeproof import otel <FILE>` | Convert OpenTelemetry OTLP/JSON spans into agent-trace JSONL |
| `codeproof remote [PATH]` | Run the test command on a ComputeMesh worker (pinned coordinator) |
| `codeproof mcp` | Start contained stdio JSON-RPC 2.0 MCP server; read-only by default (`--allow-root`, `--allow-exec`) |

Global flag: `--color auto|always|never`. `auto` colours only a terminal and honours `NO_COLOR`, `CLICOLOR_FORCE` and `TERM=dumb`; piped and file output is plain text.

### Scale and monorepos

Analysis runs on one worker per core (`--jobs N` to choose) and keeps a per-file cache in `~/.cache/codeproof/analysis` (`$CODEPROOF_CACHE_DIR` or `$XDG_CACHE_HOME` to move it; `--no-cache` or `CODEPROOF_NO_CACHE=1` to skip it). A cached analysis is replayed only when the file, the helpers it can see from its package, and the CodeProof build are all unchanged, and the report is byte-identical whatever the worker count and whether or not the cache was used; CI checks both on every pinned corpus repository. On 4 cores a cold scan of 100,000 generated files (1M lines) takes about 6 s, and a re-scan after a one-file change about 1.3 s (`codeproof bench --perf --files 100000`).

A monorepo root lists its members; each has its own `codeproof.toml` and report:

```toml
[workspace]
members = ["services/api", "libs/core"]

[workspace.depends_on]
"services/api" = ["libs/core"]
```

`codeproof verify` at the root verifies every member and fails when any member fails; the report has, for each member, why it did not pass, how many of its requirements are verified, and its limitations; source files outside every member make it INCONCLUSIVE, since nothing verified them. `codeproof verify --affected origin/main` verifies only the members with a changed, added, deleted or untracked file, plus every member that depends on one of them, by `depends_on` or by a tracked symbolic link into it. A tracked link outside every member that leads to a change affects all. A changed file that no member owns and that is not source or documentation (shared data, a lock file, `pytest.ini`) may be read by any of them, so all are verified. When the change affects no member, the report says that nothing was verified. The root has no rules of its own: beside `[workspace]` only `[project]` `name` and `exclude` are allowed, and `test_command`, `[thresholds]`, `[[requirements]]` and the like are an error; put them in the members.

### Exit codes

| Code | `verify` meaning |
| --- | --- |
| `0` | **PASS**: every gate passed with the evidence it requires |
| `1` | **FAIL**: a gate failed on observed evidence |
| `2` | Usage or runtime error (for example a project path that does not exist) |
| `3` | **INCONCLUSIVE**: evidence is missing (no tests, tests not run, mapped tests never observed running, mutation skipped where required) |

Treat `3` as a failure in CI unless you deliberately accept partial evidence. Every command follows the same convention; [docs/EXIT_CODES.md](docs/EXIT_CODES.md) lists each command's codes, and the test suite checks them. `scan` exits `1` when it finds a finding at or above `--fail-on` (default `high`; `critical`, `medium`, `low` or `none`), `3` when a file could not be analysed (for example nested too deeply) and nothing blocks, and `0` otherwise; `check-proof` exits `1` when the digest, freshness, signature or required verdict check fails.

### Per-test evidence

Since v0.7.2 a requirement is only **Verified** when each mapped test was observed running and passing in the test runner's output, not just when the suite exited 0. CodeProof reads per-test lines from `cargo test` (libtest), `pytest -v` / `pytest -rA`, `go test -v` / `go test -json`, `python -m unittest -v`, `minitest -v`, and TAP (`node --test --test-reporter=tap`), and results files (JUnit XML, TRX, CTRF, RSpec JSON). A mapped test that never ran (for example a Rust file without its `mod` line) makes the requirement **NotTested**, and a name in `tests` that no test has is told: the requirement is **Inconclusive** if it is certain that the test is gone. A suite that exits 0 although its runner reports failures (`|| true`) does not pass (1.0.0-rc.10), and a runner that prints no sum counts only if the exit code of the command is its own (1.0.0-rc.11). When the runner names no test at all (plain `pytest`, Jest/Vitest default reporters), a requirement can still be Verified by a suite that passed, but only at the level `traced` (below), and the report says so; use a verbose reporter or a results file to reach `tested`.

A results file counts only if it is whole and agrees with itself. From one that is cut short, or that counts failures it does not list, only the failures it does list are read.

A result counts for the test that it names, and only when nothing else in the project can have made it. Where several tests have one name and the output does not tell them apart, none is credited, and the reason says what is in the way: name the file or class in the results, or give the tests different names. Output that names no test that passed is still read for skips: a test that it names only as skipped is not verified, and one that can be among the skipped gets a remark. A tag inside a test, on a subtest or on a row of a table, is about that subtest or row. Test output is written by the tests: one that prints a line in the form of its runner's results can claim a pass for another, so review test changes for it.

[docs/RUNTIME_EVIDENCE.md](docs/RUNTIME_EVIDENCE.md#which-test-a-result-is-about-100-rc7) has the rules, what each output can show, and what is not seen.

### Evidence levels

Every Verified requirement also reports how strong its evidence is:

| Level | Meaning |
| --- | --- |
| `traced` | Mapped tests exist and the suite passed, but the runner's output named no tests |
| `tested` | Every mapped test was observed running and passing |
| `confirmed` | Tested, and an oracle check showed the tests can fail: mutants in the mapped code were all killed (`--mutate`), or the requirement's behavioural contracts passed (`--run-contracts`) |

Set a floor with `[thresholds] min_evidence_level = "tested"` (or per requirement with `[requirements.evidence] min_level = "confirmed"`). A requirement below its floor is **Inconclusive**, so the verdict cannot be PASS on weaker evidence. A gate with strict acceptance counts a requirement only from `tested` on, unless a rule of its policy states a `min_level` ([docs/EVIDENCE_INTEGRITY.md](docs/EVIDENCE_INTEGRITY.md#requirements-that-count)).

These levels describe empirical evidence from observed runs. None of them, including `confirmed`, is a proof that the code is correct.

---

**Limit:** CodeProof does not protect against code written to deceive its own test run. The code under test, the tests and their helpers run together with the test runner, usually in the same process, and can change what it reports, also at the level `tested`. Isolated mode does not prevent this. Review changes from people you do not trust, also when the gate accepts them.

## Quickstart & Common Recipes

```bash
# 1. Check local toolchain & run benchmarks
codeproof doctor .
codeproof bench --suite all

# 2. Static-only audit (safe for untrusted repos; never executes code)
codeproof scan .

# 3. PR diff-scoped verification with auto-collected per-test Node coverage & mutation
codeproof verify . --collect-coverage --diff origin/main --mutate --jobs 4

# 4. Isolated Docker/Podman execution (no network, read-only rootfs, dropped caps)
codeproof verify . --exec-mode isolated --container-image node:24-alpine

# 5. Cryptographic Ed25519 attestation
codeproof keygen --out-dir ./keys
codeproof verify . --sign-key ./keys/codeproof-ed25519.pem
codeproof check-proof . --verify-key ./keys/codeproof-ed25519.pub.pem
```

### GitHub Action

```yaml
- uses: Marioiubas/codeproof@v1.0.0-rc.15
  with:
    mode: scan          # or verify (runs the repository's tests; trusted PRs only)
    fail-on: fail       # fail | inconclusive | never
    sarif-file: codeproof.sarif
- uses: github/codeql-action/upload-sarif@v3
  with:
    sarif_file: codeproof.sarif
```

The action installs a release binary, writes the job summary, keeps one sticky PR comment updated (`comment: true`, needs `pull-requests: write`) and exposes `verdict` and `summary` outputs. In `scan` mode on a pull request only findings in changed files, and those the change causes in other files, are reported. See [examples/github-action.yml](examples/github-action.yml) for a complete workflow.

A pull request is judged by the `codeproof.toml` that it brings with it. To have a change of that file approved by somebody, gate with a policy that protects it:

```toml
[protect]
paths = ["**/codeproof.toml"]   # and the files that configure your test runner
```

In `verify` mode, also set `fail-on: inconclusive`. With the default (`fail`) the job stays green when the verdict is `INCONCLUSIVE`, so a pull request that deletes `codeproof.toml`, or has no test run, passes it.

Which files those are: [docs/EVIDENCE_INTEGRITY.md](docs/EVIDENCE_INTEGRITY.md#what-to-protect).

---

## Contained MCP Server

Expose CodeProof to coding agents (Claude Code, Codex, Cursor, Antigravity) with explicit workspace containment and read-only guardrails:

```json
{
  "mcpServers": {
    "codeproof": {
      "command": "codeproof",
      "args": ["mcp", "--allow-root", "/path/to/repo"]
    }
  }
}
```

Exposed MCP tools (9): `verify_project`, `scan_integrity`, `check_requirements`, `run_mutations`, `verify_proof`, `suggest_fixes`, `discover_requirements`, `check_dataflow`, `run_contracts`.

The server negotiates protocol versions `2025-06-18`, `2025-03-26` and `2024-11-05`, marks each tool with `readOnlyHint`/`destructiveHint` annotations (all read-only unless `--allow-exec`), returns compact JSON plus `structuredContent`, and answers unknown tool names with JSON-RPC error `-32602`.

---

## Documentation

- [docs/V0.7_AUDIT.md](docs/V0.7_AUDIT.md) — Honest v0.7.0 engineering audit and known limitations.
- [docs/V0.7_TEST_REPORT.md](docs/V0.7_TEST_REPORT.md) — Directly observed v0.7.0 test, benchmark (`60/60` regression & `80/80` dev), self-verification, and mutation results.
- [docs/ISOLATED_EXECUTION.md](docs/ISOLATED_EXECUTION.md) — Hardened Docker/Podman `ExecutionMode::Isolated` container sandbox controls.
- [docs/DATA_FLOW_ANALYSIS.md](docs/DATA_FLOW_ANALYSIS.md) — Conservative assertion data-flow (`CP009`, `CP012`, and `CP013` where there is one) and cross-file helper resolution.
- [docs/RUNTIME_EVIDENCE.md](docs/RUNTIME_EVIDENCE.md) — Automated `--collect-coverage`, LCOV/Istanbul/`NODE_V8_COVERAGE` ingestion, `ExecutionGraph`, and `CP010`/`CP011`/`CP014`.
- [docs/CRYPTOGRAPHIC_ATTESTATION.md](docs/CRYPTOGRAPHIC_ATTESTATION.md) — Ed25519 keygen, signing, and tamper-and-rehash verification.
- [docs/CONTRACT_SPEC.md](docs/CONTRACT_SPEC.md) — Declarative `http`, `cli`, and `sqlite` `[[contracts]]` schemas and safety boundaries.
- [docs/BENCHMARK_METHODOLOGY.md](docs/BENCHMARK_METHODOLOGY.md) — Three-tier benchmark architecture and 95% Wilson CIs.
- [ROADMAP.md](ROADMAP.md) — Plan for the independent acceptance layer: evidence kinds, release policies and gates, model and agent evaluation.
- [docs/EVIDENCE_MODEL.md](docs/EVIDENCE_MODEL.md) · [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) · [docs/ARTIFACT_SPEC.md](docs/ARTIFACT_SPEC.md) · [docs/BENCHMARKS.md](docs/BENCHMARKS.md)
- [docs/V0.6_AUDIT.md](docs/V0.6_AUDIT.md) · [docs/V0.5_AUDIT.md](docs/V0.5_AUDIT.md) · [docs/V0.4_AUDIT.md](docs/V0.4_AUDIT.md)
- [SECURITY.md](SECURITY.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) · [CHANGELOG.md](CHANGELOG.md)

## License

MIT — see [LICENSE](LICENSE).
