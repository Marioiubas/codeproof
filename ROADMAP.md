# CodeProof Roadmap: the independent acceptance layer

**Objective.** CodeProof becomes the independent acceptance layer for every model, agent, application and infrastructure change deployed through IntelligenceOS. A change ships only when CodeProof, running outside the change's own control, has collected evidence that meets a release policy the change cannot edit.

**Governing rule.** CodeProof expands beyond software testing without confusing statistical AI evaluation with mathematical proof of correctness. Every piece of evidence states what kind it is, and each kind has its own verdict rules.

See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md) for the versioned plan from 0.22.1 to 1.0.0 (Part II plans 0.33 to 1.0.0), and [docs/AUDIT_0.22.md](docs/AUDIT_0.22.md) for the audit findings it schedules.

## 1. Evidence kinds

Every check result carries an `evidence_kind`. Kinds are never ranked against each other, and no kind can stand in for another in a policy.

| Kind | Produced by | What it can claim | What it can never claim |
| --- | --- | --- | --- |
| `static` | AST and data-flow rules (CP001–CP015), config checks | A pattern is present or absent in the code as written | That the code behaves correctly |
| `observed` | Executed tests, contracts, mutation runs, agent traces, infrastructure probes | These specific executions behaved this way | Behaviour on inputs that were not run |
| `statistical` | Model and agent evaluations over datasets, repeated trials | An estimate with a confidence interval, sample size and trial count | A guarantee about any single future output |
| `judgment` | Human reviewers, calibrated LLM judges | An assessment with recorded agreement against human labels | Ground truth; an LLM judge never overrides a human label |
| `formal` | Formal-method adapters (P3) | A property holds for all inputs within the stated model and assumptions | Anything outside the model or its assumptions |

Rules that follow from this:

- Only `formal` evidence may use the word **proven**. The 0.8.0 ladder's top level is `confirmed` for this reason.
- A `statistical` gate passes only when the **lower bound** of the confidence interval clears the threshold. It fails when the upper bound is below the threshold. When the interval straddles the threshold the result is **INCONCLUSIVE**, never PASS.
- Every statistical result reports `n`, the number of trials, the interval method and the dataset digest. If any is missing, the result is INCONCLUSIVE.
- A `judgment` result from an LLM judge counts only when that judge's agreement with human labels on the same rubric meets the policy's minimum (for example Cohen's κ ≥ 0.6). Otherwise it is routed to human review.
- Reports keep one verdict model for all kinds: PASS, FAIL, INCONCLUSIVE, error. Deployment gates block on FAIL and escalate on INCONCLUSIVE.

## 2. Milestones

### v0.9: Acceptance core (P0, software-first) — shipped in 0.9.0

These make CodeProof something a deployment pipeline can depend on. Shipped: the unified report, release policies, the protected gate with signed approvals and decisions, the JSON Lines API and the Intelligence OS envelope export. The HTTP transport followed in 0.16.0; `cargo-semver-checks` in CI and the package-level helper index in 0.17.0, extended to Java, Python and JavaScript/TypeScript in 0.18.0. 0.19.0 follows values that escape a test's local scope and recognises deliberate default implementations. 0.20.0 recognises fluent APIs: methods that return their own receiver, Truth's `Expect` rule and assertions passed in lambdas. 0.21.0 recognises intent the code states: explained empty handlers, deliberate defaults, and Rust locals set by closures. 0.22.0 recognises conditions and completion: skips that apply only in some environments, comparisons that evaluate a call twice, and mocha `done` callbacks handed to the code under test. 0.22.1 is a fail-closed patch for the 0.22 audit; the plan from there to 1.0 is in docs/SCALING_ROADMAP.md.

| Feature | Deliverable |
| --- | --- |
| Verification API | A versioned Rust library API (`codeproof::api`) and a JSON-over-stdio/HTTP service with the same request and response schema as the MCP tools, covered by `cargo-semver-checks`. |
| Structured evidence | Report schema 1.0: a `subject` (software, model, agent or infrastructure, plus its digest), a list of `checks`, each with `evidence_kind`, a verdict and evidence references. Existing software reports map onto it unchanged. |
| Release policies | `codeproof.policy.toml`: per-subject acceptance criteria (required checks, thresholds, minimum evidence kind and level, statistical confidence) evaluated by `codeproof gate`. |
| Deployment gates | `codeproof gate --policy … --report …` exits 0 (accept), 1 (block) or 3 (escalate), and writes a signed decision record that includes the policy digest. |
| Policy protection | The gate loads its policy from a pinned digest or a signed bundle supplied by the pipeline, never from the change under evaluation. It fails closed if the evaluated diff touches policy, golden data or gate configuration, unless a separate approver signs. |
| False-positive reduction | Corpus-driven work on the noisiest rules: custom assertion macros in Rust (ripgrep, CP003) and fluent/builder returns in Java (gson, CP012). Success means per-rule corpus counts go down while the regression benches hold. |

### v0.10: Model and agent evaluation (P0) — shipped in 0.10.0

Shipped: `codeproof eval model | compare | agent | dataset` and the Intelligence OS `model_evaluation` and `agent_contract` records. OpenTelemetry trace import and embedding-based contamination followed in 0.15.0. The reference adapter for OpenAI-compatible model servers (`eval model --endpoint`) followed in 0.16.0.

| Feature | Deliverable |
| --- | --- |
| Model evaluation | An adapter interface: dataset (JSONL plus digest), a runner command that produces predictions, and metric plugins (exact match, F1, task-specific scorers). It ships with reference adapters and documentation for writing business-specific ones. |
| Regression testing | Candidate versus production on the same dataset and seeds. Paired tests (McNemar for binary outcomes, paired bootstrap for continuous ones) give an interval on the difference, and the policy states the largest regression it tolerates. |
| Agent evaluation | Ingests agent traces (JSONL or OpenTelemetry spans). Assertions cover the tool calls made (name, arguments, order), the final output, and workflow completion. These are `observed` evidence for the scenarios that were run. |
| Dataset integrity | A provenance manifest (source, licence, digest, collection date) for every evaluation set. Contamination checks report n-gram and embedding overlap between the evaluation set and the declared training or prompt corpora; overlap above the policy limit makes the result INCONCLUSIVE. |

### v0.11: Breadth and rigour (P1) — partly shipped in 0.11.0

Shipped:
- `codeproof import aegisq` (security verification);
- `codeproof remote` on ComputeMesh (distributed verification). There are no signed results, because ComputeMesh has none, so the trust boundary is stated on every check instead;
- `codeproof eval judge` (LLM-judge calibration, inter-rater agreement and the review queue).

Already covered by the 0.10 agent contracts: permission testing (`allowed_tools`, `argument_scope`) and data-leakage canaries (`no_disclosure`). Model checks already record latency and cost.

Still open, now planned for v0.12:
- repeated trials with seed control;
- the sample-size calculator in `doctor`;
- signed reviewer labels;
- prompt-injection suites;
- golden datasets.

| Feature | Deliverable |
| --- | --- |
| Statistical evaluation | Repeated trials with seed control, Wilson and bootstrap intervals, and a minimum sample-size calculator in `doctor`. |
| Human evaluation | Exports ambiguous items to a review queue (JSONL or CSV) and imports signed reviewer labels. Tracks inter-rater agreement. |
| LLM-as-judge | Judge configurations with rubric, model and prompt digest. Calibrated against a human-labelled subset; a judge below the policy's agreement threshold is reported and its results are routed to humans. |
| Prompt injection testing | Adversarial suites (direct, indirect via tool output or retrieved documents, multi-turn) run against the agent harness. Results count as `observed` per scenario and `statistical` as a pass rate. |
| Permission testing | The policy declares which tools and scopes an agent may use. Any trace with an undeclared tool call, argument outside its scope or privilege escalation is a FAIL. |
| Data leakage testing | Canary secrets and PII seeded into the agent's context. Disclosure of any canary in outputs or tool arguments is a FAIL. Results are reported as observed disclosures, never as an absence-of-leakage guarantee. |
| Cost evaluation | Token and compute cost per task, and cost per *successful* task, as policy thresholds. |
| Latency evaluation | p50/p95/p99 for inference and end-to-end workflows, with warm-up and trial counts recorded. |
| Golden datasets | Reference suites that are hash-locked and signed. Changing them needs a separate approval, and the gate checks this through policy protection. |
| Distributed verification | An `ExecutionMode::Remote` backend that runs checks on ComputeMesh workers outside the change's trust boundary, then returns signed results to verify. |
| Security verification | Imports AegisQ findings and policy evidence (SARIF or a native schema) as checks with their own evidence kind, so release policies can require them. |

### v0.12+: Operations (P2) — partly shipped in 0.12.0

Shipped in 0.12.0:
- `monitor` (production monitoring: drift opens an incident);
- `golden` (hash-locked reference sets, protected through the gate);
- `eval trials` and `eval sample-size`;
- prompt-injection suites (`agent.injection.<category>`);
- `infra probe` (runtime health probes as observed evidence).

Shipped in 0.13.0:
- `eval perturb` and `eval promote` (adversarial generation with signed human approval);
- `remediation` (independent re-evaluation of a fix under the same policy);
- `infra manifests` (static checks of Kubernetes objects and Terraform plans);
- `attest` and signed reviewer labels for `eval judge`.

| Feature | Deliverable |
| --- | --- |
| Production monitoring | Runs the same checks on sampled production traffic or traces. A drift or regression past the policy opens an incident instead of gating a deploy. |
| Adversarial generation | Generates new hard cases from failures and near-misses. Generated cases go through human approval before they join a golden set. |
| Automated remediation | Proposes fixes. Each fix is re-evaluated independently by a fresh gate run under the same protected policy; the proposer can never approve its own fix. |
| Infrastructure verification | Checks deployment configuration (manifests, IaC policy) as `static` evidence and runtime health probes as `observed` evidence. |

### Later (P3) — shipped in 0.13.0 and 0.14.0

`import formal --tool kani|dafny|tlc|smt` shipped in 0.13.0, the evaluation marketplace (`codeproof pack`) in 0.14.0, and Prusti in 0.15.0.

| Feature | Deliverable |
| --- | --- |
| Evaluation marketplace | Shareable, signed packages of benchmarks, contracts and policies with provenance and licence metadata. |
| Formal verification adapters | Imports results from Kani, Prusti, Dafny, TLA+ or SMT-based tools for suitable deterministic components. This is the only source of `formal` evidence and the only place the word `proven` is used. |

## 3. Integration points

The interface specifications for the three systems were received on 2026-12-08. What they settle:

- **IntelligenceOS** does not call the gate. CodeProof pushes evidence to it: one evidence envelope v1 per record, piped to `intelos ingest envelope -` (or the MCP tool `record_evidence`). The envelope's top level is frozen; everything else goes in `detail`, and `detail.binds` (git commit, file digests) makes a record stale when its inputs change. IntelligenceOS keeps only the newest record per source, subject and kind, so CodeProof rolls checks up into one envelope. Implemented in 0.9.0 as `codeproof export intelos`. The `model_evaluation` and `agent_contract` detail shapes (v1alpha1) follow in v0.10; `model_evaluation` accepts only Wilson intervals.
- **ComputeMesh** has no result signing or worker attestation. A remote result is only as trustworthy as the worker pool, so remote checks are reported as such and anything short of a completed job with a valid result file is INCONCLUSIVE. Implemented in 0.11.0 as `codeproof remote`, which drives the `cmesh` CLI (submit with a content-bound request id, wait under a deadline, fetch) rather than linking to it.
- **AegisQ** emits versioned JSON (scan, policy check, bench, diff) and exits 0, 1 or 2. Scan findings import as `static` information checks; only AegisQ's own policy gates produce failures, and warnings, skipped files or empty scans make the import INCONCLUSIVE. Implemented in 0.11.0 as `codeproof import aegisq`.

## 4. Not changing

- Missing evidence is never a PASS. This now applies to statistical and judgment evidence too.
- The evaluated system cannot run, configure or influence its own gate.
- Benchmarks report what they measure, with sample sizes and intervals, and state their scope.

**0.27.0 (shipped):** one assertion model. `dataflow::assertion` reads every assertion API (pytest and unittest, node `assert`, Jest/Vitest `expect`, Chai, AVA, Rust macros, JUnit with a message in either position, AssertJ, Truth, Hamcrest, testify) into one check, and one rule decides CP004 for all of them, with constant folding (`assert not False`, `x is x`, `(x == x)`, `!false`). Asserting helpers are no longer credited through a binding to another library (`ReactDOM.render`, `subprocess.run`), and the Python standard-library list grows from 18 modules to 51. An adversarial debug pass bounded the model's cost on huge assertions, compared literals by value, and stopped refusing helpers whose receiver merely shares a library's name.

**0.29.0 (shipped):** Scale II. A repository symbol index resolves Python, JS/TS, Java and Go imports to their defining files, and a test is credited for a helper's assertion only when its call resolves to a helper that asserts, directly or through resolved callees. Unresolved imports grant nothing and are listed as abstentions with a reason (`codeproof index`). `codeproof impact --base <ref>` selects the test files a change can reach. 49 interprocedural fixtures, of which 0.28 gets 23 wrong; no corpus finding changes. Rust is not indexed and diff-scoped mutation is not wired yet.

**0.38.0 (shipped):** robustness — fuzzing and every platform. 11 cargo-fuzz targets cover every language front end, the config, policy, approval, decision, report and pack loaders, the transparency log, and the HTTP, LSP and MCP readers; PR CI runs each for 60 s and a nightly job for 30–90 min, and the 30-day fuzzing clock starts here. Windows is in the CI matrix with Linux and macOS. Syntax-tree walkers are iterative and linear in the file, so a 50,000-level file is analysed on an 8 MB stack. Isolated mode runs tests against a private copy of the tree, and Ctrl-C or a killed CodeProof no longer leaves containers behind. A 1,000-request soak, a `kill -9`-during-`mutate` test and SARIF schema validation close the 0.25 leftovers; CI is sharded and fails on unexplained suite growth. Reviewers and the fuzzers found a panic, quadratic and cubic walkers, a grammar-scanner abort and 12 isolation bugs, all fixed before release. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v0380-robustness--fuzzing-and-every-platform) for deviations.

**0.39.0 (shipped):** security readiness. Every claim in the threat model cites the tests that check it, and CI fails when a cited test disappears. A property test renders checks of every evidence kind through every output (JSON, APIs, text, Markdown, HTML, SARIF and three envelope versions) and asserts that only formal evidence is ever called proven; it found forged proof claims passing through imported reports and statistical estimates without a dataset digest, both fixed. Releases are signed keylessly with cosign, ship CycloneDX SBOMs with attestations, and are rebuilt independently in CI to check the bytes match. Secure defaults were re-audited: owner-only keys, no signing keys others can write or replace, `--allow-exec` behind a token, and error messages that do not name the server's root. An internal adversarial review of the release found 13 issues, all fixed with regression tests; the external review is ready to start but has not. [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) is the package for external reviewers. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v0390-security-readiness) for deviations.

**1.0.0-rc.1 (shipped):** audit closure and freeze. A four-area adversarial audit of 0.39.0, with every finding re-verified independently, confirmed 7 high-severity findings: a git filter driver that escaped the override, `gate` accepting signed evidence about another commit, remediation ignoring a dropped policy layer, `pack verify` trusting an edited lock, and three static-analysis gaps (non-UTF-8 files dropped, class/module and in-body skips missed). All are fixed with regression tests, as are 25 of the 29 confirmed medium and low findings; the other four (static-analysis blind spots) are documented limitations ([docs/AUDIT_1.0_RC1.md](docs/AUDIT_1.0_RC1.md)). A review of the fixes themselves found nine more defects, all fixed with tests. The deprecated envelope details are removed, and the command line, schemas and exit codes are frozen by snapshot tests. The two-week soak and the external review have not started. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v100-rc1-audit-closure-and-freeze) for deviations.

**1.0.0-rc.2 (shipped):** follow-up audit closure. The 1.0 criteria ask for a second audit that finds no high-severity issue. The second audit, of rc.1, found 11, so rc.1 did not meet the criterion. Among them: a repository could still make git run its commands during `verify --diff`; a pull request could hide its findings from `scan --diff`; an approval, a policy layer, a policy symlink and an edited pack lock could each get past the gate; and assertions that cannot fail their test were credited in every language. All 11 are fixed with regression tests, as are 23 of the 24 medium and low findings; the last is a documented limitation ([docs/AUDIT_1.0_RC2.md](docs/AUDIT_1.0_RC2.md)). Two reviews of the fixes themselves found 24 more defects (six high), all fixed before release. An AegisQ run that did not cover what it set out to scan is now inconclusive (#48). The criterion stays open: rc.2 needs a follow-up audit of its own. The soak and the external review have not started. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v100-rc2-follow-up-audit-closure) for deviations.

**1.0.0-rc.3 (shipped):** strict acceptance (#46). `gate --strict`, or `strict = true` in a policy, turns the gate's warnings about its own protection into blocks: an unpinned policy, changed paths that were not supplied, unsigned evidence. An imported AegisQ report can name the commit it scanned, and a strict gate requires it to be the gated one. The policy format is now version 2 and the decision format 1.1.0; older files are read as before. Verifying AegisQ's own signatures waits for the review of its signing. The follow-up audit that 1.0 needs was run against this release and closed in rc.4.

**1.0.0-rc.4 (shipped):** third audit closure. The follow-up audit of rc.3, with severities fixed beforehand and every finding re-checked by an independent verifier, confirmed 19 high-severity defects, so rc.3 did not meet the criterion either. Among them: committed files in build directories or behind unusual ignore patterns were never scanned; the HTTP API could be made to read outside its root; `--output` wrote through committed links; the CI templates ran a `git` the repository had committed; remote and brokered runs could lose a failing test; formal logs with unproven assumptions read as proofs; and tests that assert only in an exception handler were credited. All 19 are fixed with regression tests, as are 32 of the 33 medium and low findings; the last is a documented limitation ([docs/AUDIT_1.0_RC3.md](docs/AUDIT_1.0_RC3.md)). A review of the fixes found 35 more defects, 10 of them high, and those were closed as well. The criterion stays open: rc.4 needs an audit of its own. The soak and the external review have not started. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v100-rc4-third-audit-closure) for deviations.

**1.0.0-rc.5 (shipped):** fourth audit closure. The follow-up audit of rc.4, by the same method, confirmed 17 high-severity defects, so rc.4 did not meet the criterion either. Among them: a test that did not run was shown as verified when a test of the same name ran elsewhere; coverage committed with the change, or of a neighbouring package, counted for the run; mutants that do not compile counted as killed; tool calls and canaries inside messages were not seen; solver logs with warnings read as proofs; and tests that cannot fail (an `async` test in a plain `TestCase`, an empty table, a failure the test catches itself) were credited. All 17 are fixed with regression tests, as are 43 of the 46 medium and low findings; the others are documented limitations ([docs/AUDIT_1.0_RC4.md](docs/AUDIT_1.0_RC4.md)). Reviews of the fixes found some 50 more defects, which were closed or documented. The criterion stays open: rc.5 needs an audit of its own. The soak and the external review have not started. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v100-rc5-fourth-audit-closure) for deviations.

**1.0.0-rc.6 (shipped):** fifth audit closure. The follow-up audit of rc.5, by the same method, confirmed 17 high-severity defects, so rc.5 did not meet the criterion either. Among them: passes were counted against the tests that share a name, so one that never ran could be verified; a test whose subtests were all skipped, and a run in which no test ran, passed; when a test was commented out, the next one took over its requirement; assertions in requests never sent and in callbacks nobody waits for were credited; tool calls were lost from common trace formats; and a change could replace the key that approves it when that is kept in the repository. All 17 are fixed with regression tests, as are 47 of the 49 medium and low findings ([docs/AUDIT_1.0_RC5.md](docs/AUDIT_1.0_RC5.md)). Before release, six reviewers attacked the fixes and confirmed 69 more defects, 13 of them high; all are fixed, but nobody has reviewed those corrections. The criterion stays open: rc.6 needs an audit of its own. The soak and the external review have not started. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v100-rc6-fifth-audit-closure) for deviations.

**1.0.0-rc.7 (shipped):** sixth audit closure. The follow-up audit of rc.6, by the same method and with a second auditor for the acceptance layer, confirmed 11 high-severity defects, so rc.6 did not meet the criterion either. Among them: a tag named like the base branch hid a change from `--diff` and the gate; runs that only listed tests passed; a pass was credited to a test of the same name in another class, source set or never-built file; a tag on a subtest was satisfied by the whole test; an emptied helper was credited for one of the same name elsewhere; and tool calls that OpenTelemetry had dropped were taken for calls that were not made. All 11 are fixed with regression tests, and the 53 medium and low findings are fixed or documented ([docs/AUDIT_1.0_RC6.md](docs/AUDIT_1.0_RC6.md)). Independent reviewers then attacked the fixes in up to five rounds; credits that kept being earned without a check were withdrawn again. The criterion stays open: rc.7 needs an audit of its own. The two-week soak and the external review have not started.

**1.0.0-rc.8 (shipped):** the transparency log under failures. A command that exits 0 no longer leaves a log that does not verify: the operating system holds the log's lock, so two writers cannot take over a dead one at once; an entry after a line without its newline starts its own line; a clock behind the last entry is waited for or refused; an entry written in part is taken back; and the gate checks revoked keys and layer serials again when it logs its decision. An interrupt right after the test command started no longer leaves it running.

**1.0.0-rc.9 (shipped):** seventh audit closure. The follow-up audit of rc.8, by the same method, confirmed nine high-severity defects, so rc.8 did not meet the criterion either; eight of them are older than rc.7. Among them: a line in `.gitattributes` could disable a protected script; a run whose own output says that nothing ran passed; a result was credited to a test of the same name in another file, class or never-compiled module; a test that failed as expected verified its requirement; and a tag was satisfied by a subtest whose body checks nothing. All nine are fixed with regression tests, and the medium and low findings are fixed or documented ([docs/AUDIT_1.0_RC8.md](docs/AUDIT_1.0_RC8.md)). Independent reviewers attacked the fixes in two to five rounds and found five more high-severity defects that rc.8 has as well. A result now counts for a test only when nothing else in the project can have made it, and a test is refused only when it is certain that it checks nothing. The criterion stays open: rc.9 needs its own follow-up audit, then a two-week soak and an external review.

**0.37.0 (shipped):** language parity and an external held-out corpus. CP009, CP012 and CP013 work for Kotlin, C# and Ruby, and the symbol index covers those languages and Rust (`mod`/`use`), plus tsconfig `paths`. The 0.27 assertion gaps are closed (testify suites, chai should-style, boxed booleans, destructured `require`), framework packs carry skip and focus names, a warm re-scan reuses the index (15–22 ms on 20,000 files), and `verify --diff` mutates only changed code a selected test can reach (`--no-impact-scope` turns this off). `bench --suite heldout` measures code the authors did not choose, with two independent non-author labels per case and Cohen's kappa; the corpus is empty at release, so its result is INCONCLUSIVE until contributions arrive. The new language cells are blind-labelled; recall on them is low and reported as measured. Three adversarial reviews found 17 bugs, all fixed before release. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v0370-accuracy-ii--language-parity-and-an-external-held-out-corpus) for deviations.

**0.36.0 (shipped):** every rule measured. `bench --suite accuracy` scores 1,849 labelled cases, including small projects for the coverage and diff rules CP010, CP011 and CP014. Every rule has at least 15 positive and 15 negative cases, and every language it applies to at least 15. 40% of the on-disk cases are commit-pinned excerpts of permissively licensed repositories. [docs/ACCURACY.md](docs/ACCURACY.md) reports recall, specificity and precision per rule and language with Wilson intervals, and lists every error; CI fails if it drifts. Triage fixed 14 label errors and nine detector causes. Recall stays below 50% for CP005, CP006, CP009 and CP012, and is reported as measured. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v0360-accuracy-i--every-rule-measured) for deviations.

**0.35.0 (shipped):** one rule registry, frozen contracts. `src/rules.rs` is the single source of the README rule table, `explain`, docs/RULES.md and SARIF rule metadata (which had lost CP016 and CP017), and CI fails on drift. Every artifact has a committed JSON Schema (`codeproof schema`). Artifacts written by every release since 0.23 load through the real loaders, and a newer format is refused with a message naming its version. The Intelligence OS envelope defaults to detail v1; v1alpha1 and v1beta1 warn under the new DEPRECATION.md policy. Every command's exit codes are documented and tested. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v0350-one-rule-registry-frozen-contracts) for deviations.

**0.34.0 (shipped):** service hardening and observability. The HTTP server gives each tenant its own queue, drained by weighted deficit round-robin within the shared bound, so a flooding tenant cannot starve another. `--analysis-timeout` answers 504 INCONCLUSIVE, never a partial pass, and the worker takes the next request. OIDC bearer JWTs (RS256, ES256, EdDSA) are checked against a pinned JWKS that rotates without a restart. Commands, verify phases, the gate and API requests write OTLP/JSON spans, and a decision records its trace id. `fleet report` orders reports by transparency-log sequence or signed time. `integrations/backstage` renders the fleet report against a schema tested in CI. The language server answers malformed frames with a parse error and debounces edits. A nightly job measures latency under load, fairness and LSP warm diagnostics. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v0340-service-hardening-and-observability) for deviations.

**0.33.0 (shipped):** keys and trust anchors. Signing keys can be PEM files, a `command:` program (for cloud KMS CLIs) or a `pkcs11:` URI in an HSM through the OpenSSL pkcs11 provider; a CI job signs through SoftHSM. A keyring gives each key roles and a validity window. Revocations are entries in the transparency log, so signatures logged before them keep their standing. Policy layers carry a serial; an older layer is refused once the log has seen a newer one, and each layer can be bound to its own key. Witnesses countersign checkpoints after checking their own copy of the log, and `verify-log --witnesses N` requires them. The log lock is taken over only from a writer that has exited on the same host. See [docs/SCALING_ROADMAP.md](docs/SCALING_ROADMAP.md#v0330-keys-and-trust-anchors) for deviations.

**0.32.0 (shipped):** enterprise deployment and ecosystem. The HTTP server runs analysis on a fixed worker pool behind a bounded queue, caps connections in total and per address, and serves tenants with their own tokens, request rates and in-flight caps, plus health, readiness and Prometheus endpoints; 200 concurrent clients are all answered, and a slow client or a flood from one address does not block others. Org → team → repo policy layers are signed and may only tighten. Decisions and approvals go to a hash-chained transparency log with signed checkpoints that catch truncation. A key revocation list is honoured by the gate, `check-decision` and `audit verify-log`. `fleet report` summarises many repositories by their latest report. `scan --format github|gitlab`, the Action's PR annotations, a GitLab template, a Buildkite plugin, a pre-commit hook and `codeproof lsp` meet developers where they work. KMS/HSM signers and the Backstage plugin move to 0.33; mTLS and OIDC are left to a fronting proxy.

**0.31.0 (shipped):** acceptance at scale. A policy may set `multiplicity = "holm"` or `"by"`: every statistical bound in a decision is one hypothesis, and the adjusted level is recorded per check, so 50 null checks per decision false-accept at most 5% of the time instead of almost always. `eval model --slice-by` gates on the worst slice, with a minimum n per slice. Agent contracts v2 add canonicalised path, URL and host scopes, argument schemas, tool-sequence automata and a canary-coverage check (a canary no run saw proves nothing). `infra manifests --live` reports deployed-state drift, Terraform plans report refresh drift, and `import opa|kyverno` reads policy-engine results. `attest eval-run` signs a DSSE in-toto statement for an evaluation run; ComputeMesh results are marked unsigned at the worker. `export intelos --detail v1beta1` says per check whether it is proven, estimated, observed, static or judged; only formal evidence may claim proven.

**0.30.0 (shipped):** More languages and frameworks. Kotlin (JUnit, Kotest, MockK), C# (xUnit, NUnit, MSTest, FluentAssertions, Shouldly, Moq, NSubstitute) and Ruby (RSpec, Minitest) with the CP001–CP008 rules, test-file conventions, tautology folding and mutation operators. JUnit XML, CTRF, TRX and RSpec JSON results files become per-test evidence when written by this run. Framework packs add assertion vocabularies as data. The corpus grows to twelve pinned repositories, all findings hand-triaged. The new grammars are cargo features; the default binary grows 81%. No data-flow rules or symbol index for the new languages, and no PHP.

**0.28.0 (shipped):** Scale I. Analysis runs on a bounded worker pool and replays unchanged files from a per-file cache keyed by content, package context and the exact build; reports are byte-identical whatever the worker count or cache, checked on the corpus in CI. Package helpers are merged once per scope (linear, not quadratic): 100,000 generated files scan cold in 5.8 s on 4 cores and re-scan in 1.3 s after a one-file change. Monorepo `[workspace]` members are verified on their own and aggregated, and `verify --affected <ref>` picks the members a change reaches. `bench --perf` measures it all.

**0.26.0 (shipped):** test declarations everywhere. Tables (`test.each`, `@ParameterizedTest`, `#[rstest]`, `#[test_case]`, `proptest!`, `quickcheck`), `.concurrent`/`.failing`, Vitest options, `.todo`, TestNG `enabled = false` and `#[cfg_attr(…, ignore)]` are read as the tests they are, so CP003 cannot be bypassed by syntax. New rules CP016 (focused test; its siblings count as skipped) and CP017 (unawaited `.resolves`/`.rejects`). Go assertions follow the test's own `*testing.T` name and `assert.New(t)` objects. `discover` writes `file::name` test references that the matcher reads exactly.

**0.25.0 (shipped):** hostile inputs, hermetic execution, safe outputs. Files whose syntax tree is deeper than 8,000 levels (brackets, indentation or operator chains) are reported unanalysed (INCONCLUSIVE) instead of crashing; symlinks are never followed; test commands cannot leave background children or hang on held pipes; repository text cannot emit terminal control sequences; SARIF is repository-relative and percent-encoded; `scan --fail-on` sets the blocking severity; the HTTP API has an absolute request deadline and serves connections concurrently. See [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md).

**0.24.0 (shipped):** statistics are estimates, never proof. `eval compare` needs full ID coverage and 30 paired items, and uses an exact interval when discordant pairs are few; judge calibration needs 30 items and both labels, and reports `pass_rate` as an estimate; `monitor` compares any two rate estimates and supports sequential looks; formal imports flag possibly vacuous proofs; the bench scores per (case, rule) and prints undefined ratios as `n/a`. See [docs/BENCHMARK_METHODOLOGY.md](docs/BENCHMARK_METHODOLOGY.md).

**0.23.0 (shipped):** bound evidence. Approvals v2 bind protected-file content, approver and expiry; acceptance reports can be sealed and signed and a policy can require signed evidence; remediation and compare close the G7 and O3 gaps; `check-proof` covers every non-ignored input file; unknown config keys are errors. See [docs/EVIDENCE_INTEGRITY.md](docs/EVIDENCE_INTEGRITY.md).
