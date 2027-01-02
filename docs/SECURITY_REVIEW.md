# Security review package

This is what an external reviewer needs to review CodeProof's security-relevant code, as of 1.0.0-rc.15. CodeProof is a single binary that an organisation runs itself. Nothing here depends on a service run by the authors.

## 1. What CodeProof decides, and why it matters

CodeProof is an acceptance layer. It decides whether a change is accepted, and records why. A wrong PASS is the failure that matters most. In order:

1. A change accepted without the evidence its policy asks for (a bypassed gate, a forged or replayed approval, a statistical result presented as proof).
2. Code from the repository under review running with more privilege than the operator chose, or reaching files and secrets outside it.
3. A record of decisions that can be rewritten without detection.
4. A shared service that one tenant or client can deny to the others, or use to read what it should not.

## 2. Scope

| Area | Entry points | Code | Operator docs |
|---|---|---|---|
| **Gate and evidence** | `codeproof gate`, `verify`, `evidence`, `seal`, `check-decision` | `src/accept/gate.rs`, `src/accept/policy.rs`, `src/accept/evidence.rs`, `src/accept/stats.rs`, `src/accept/intelos.rs`, `src/accept/import/`, `src/accept/runner_files.rs` | [EVIDENCE_MODEL.md](EVIDENCE_MODEL.md), [EVIDENCE_INTEGRITY.md](EVIDENCE_INTEGRITY.md) |
| **Whether a test ran, and whose result it is** | `verify` (reading the output and the results files of a run) | `src/verifier.rs`, `src/run_outcome.rs`, `src/run_config.rs`, `src/zero_tests.rs`, `src/results_import.rs`, `src/observed_match/` | [RUNTIME_EVIDENCE.md](RUNTIME_EVIDENCE.md), [EVIDENCE_MODEL.md](EVIDENCE_MODEL.md) |
| **Evaluations** | `eval`, `import` | `src/accept/eval/` | [EVIDENCE_MODEL.md](EVIDENCE_MODEL.md) |
| **Approvals and attestations** | `approve`, `check-proof`, `attest` | `src/accept/attest.rs`, `src/artifact.rs`, `src/signer.rs` | [CRYPTOGRAPHIC_ATTESTATION.md](CRYPTOGRAPHIC_ATTESTATION.md), [ARTIFACT_SPEC.md](ARTIFACT_SPEC.md) |
| **Sandboxing** | `verify` (test, coverage and contract commands), `mutate`, `--exec-mode isolated`, brokered execution | `src/exec.rs`, `src/runner.rs`, `src/confined.rs`, `src/interrupt.rs`, `src/mutation/`, `src/contracts/`, `src/broker_exec.rs`, `src/git.rs` | [ISOLATED_EXECUTION.md](ISOLATED_EXECUTION.md), [BROKERED_EXECUTION.md](BROKERED_EXECUTION.md) |
| **Server mode** | `codeproof api` (HTTP), `mcp`, `lsp` | `src/api_http.rs`, `src/api.rs`, `src/sched.rs`, `src/oidc.rs`, `src/mcp.rs`, `src/lsp.rs` | [OPERATIONS.md](OPERATIONS.md) |
| **Keys** | `keygen`, signer references (`file`, `command:`, `pkcs11:`), keyrings | `src/accept/keys.rs`, `src/signer.rs`, `src/artifact.rs` | [OPERATIONS.md#keys-and-trust-anchors](OPERATIONS.md#keys-and-trust-anchors) |
| **Transparency log** | `audit append/checkpoint/verify-log/cosign`, `policy` | `src/accept/translog.rs`, `src/accept/policy_layers.rs` | [OPERATIONS.md#transparency-log](OPERATIONS.md#transparency-log) |
| **Untrusted input** | every front end, loader and protocol parser | `src/analyzer/`, `src/walk.rs`, `src/config.rs`, `src/fuzzing.rs` | [FUZZING.md](FUZZING.md) |
| **Releases** | the release workflow, `scripts/install.sh` | `.github/workflows/release.yml` | [RELEASE_VERIFICATION.md](RELEASE_VERIFICATION.md) |

**Out of scope:**
- The tree-sitter grammars' own C code. Their scanner limits are covered where CodeProof works around them.
- The container runtime, the OS and the CI provider.
- TLS termination, which runs in a fronting proxy.

## 3. The threat model

[THREAT_MODEL.md](THREAT_MODEL.md) states each security claim and cites the tests that check it. `tests/v390_security_tests.rs` fails CI when a claim cites no test or when a cited test is removed, renamed, ignored or compiled out, and the suite-growth job checks each citation against the tests cargo actually runs. A useful way to review is to take each claim, read its tests, and look for an input the tests do not cover.

Claims marked `Untested:` describe scope or assumptions, not mechanisms. Each `*Residual:*` note is a known limitation; findings that restate one are already known.

## 4. Build and test

Requirements:
- Rust (stable; the minimum is `rust-version` in `Cargo.toml`), `git`, `openssl`, `sqlite3` and Python 3.
- For isolated mode: Docker or Podman.
- For the PKCS#11 test: SoftHSM2.

Build:

```bash
git clone https://github.com/Marioiubas/codeproof && cd codeproof
```

```bash
cargo build --release --locked
```

Run the suite. The full run takes about 10 minutes on 8 cores; `scripts/test-shards.sh` splits it the way CI does:

```bash
cargo test --release --locked --no-fail-fast
```

Run CodeProof on itself. It should PASS, with every requirement tested:

```bash
target/release/codeproof verify .
```

Run the fuzz targets. This needs nightly Rust and `cargo-fuzz`; see [FUZZING.md](FUZZING.md):

```bash
cd fuzz && cargo +nightly fuzz list
```

Security-focused test files:
- `tests/v072_security_tests.rs`, `tests/v221_fail_closed_tests.rs`, `tests/v250_hostile_tests.rs`;
- `tests/v320_enterprise_tests.rs`, `tests/v330_keys_tests.rs`, `tests/v340_service_tests.rs`;
- `tests/v380_robustness_tests.rs`, `tests/v380_fuzz_regressions_tests.rs`;
- `tests/v390_security_tests.rs`, `tests/v390_evidence_kind_tests.rs`;
- `tests/v100_rc*_exec*_tests.rs`, `tests/v100_rc*_accept*_tests.rs`, `tests/v100_rc*_runs_tests.rs`: the regression tests of the internal audits since 1.0.0-rc.1.

## 5. What has been looked at, and what that is worth

There were twelve internal audits for 1.0, the first of 0.39 and the last of 1.0.0-rc.13 (those of earlier versions are in `docs/` too), each run by the authors with the help of AI agents. Every confirmed high of theirs is fixed; findings, method and limits are in `docs/AUDIT_1.0_*.md`. They are no independent review.

Before 1.0.0-rc.15 their method was tested: of 20 defects planted in a private copy, the auditors found 3. So an area that an audit calls clean is not shown to be clean. Areas where serious defects kept turning up, and where an outside look is worth most:

- whether the result of a run belongs to the test that a requirement names (skipped tests, neighbouring projects, subtests, titles made by loops);
- runs that look complete and are not (dry runs, runs that end themselves, silent commands);
- what git, and the settings of a clone, can make CodeProof do;
- whether evidence is about the commit that the gate judges.

No one outside the project has reviewed this code.

## 6. Known limitations

Each is also stated, with its reasoning, where the threat model covers it:

- **Code that deceives its own test run.** CodeProof does not protect against code written to deceive its own test run. The code under test, the tests and their helpers run together with the test runner, usually in the same process, and can change what it reports, also at the level `tested`. Isolated mode does not prevent this. Review changes from people you do not trust, also when the gate accepts them.
- **`trusted_local` mode runs the repository's commands as the user.** Untrusted pull requests need `isolated` or brokered execution.
- **Process cleanup.** A test process that calls `setsid` leaves the process group CodeProof kills. After SIGKILL of CodeProof itself, a trusted-local command keeps running.
- **Analysis cache.** Entries carry no MAC. Code running as the same user can rewrite them, so gates that run untrusted tests should pass `--no-cache` or give each job a fresh cache directory.
- **Transparency log.** It is local, not public. Its integrity holds up to the last checkpoint stored out of the writer's reach. Witnesses that share one copy of the log add no independence.
- **Revocation and key windows** are checked against times that records state. They bound honest use, not a compromised key.
- **The HTTP server has no TLS.** The per-address connection cap sees a load balancer's address.
- **Isolated mode on Windows** copies the tree by path, so a directory swapped for a link during the copy can still be read through.
- **Static analysis misses some weak tests.** The 1.0.0-rc.1 audit left four medium or low findings open: Ginkgo is not modelled; some JVM and .NET assertion forms are credited without checking anything; JS namespace helpers can borrow another helper's credit; and an `expect` in an unreturned callback counts. They are listed, with what each does, in [AUDIT_1.0_RC1.md](AUDIT_1.0_RC1.md) and under CP003 in [RULES.md](RULES.md). The 1.0.0-rc.2 audit added narrower ones, such as a failure swallowed inside a helper: see [AUDIT_1.0_RC2.md](AUDIT_1.0_RC2.md#known-limitations). So did the 1.0.0-rc.3 audit, such as a test that returns early under a real condition: see [AUDIT_1.0_RC3.md](AUDIT_1.0_RC3.md#known-limitations). Every later audit has such a list; the newest is that of [AUDIT_1.0_RC13.md](AUDIT_1.0_RC13.md#known-limitations).
- **Stale-evidence binding** in `gate` applies to a report about the gated repository (its root inside the work tree, or its commit known to it). A sealed report about another repository is judged on its seal alone.

## 7. Reporting findings

- **Exploitable issues** (gate bypass, sandbox escape, signature forgery, log rewrite): use GitHub's private security advisory reporting on this repository, as [SECURITY.md](../SECURITY.md) says.
- **Everything else:** open an issue titled `security review: <area>: <summary>` with a severity label: `severity:high`, `severity:medium` or `severity:low`.

Severity follows the order in section 1:
- **High:** a wrong PASS or a sandbox escape.
- **Medium:** a log rewrite or denial of a shared service.
- **Low:** hardening.

1.0 waits for every high-severity finding to be fixed with a regression test. A medium finding is either fixed or listed as a documented limitation (see the 1.0 readiness milestone in [SCALING_ROADMAP.md](SCALING_ROADMAP.md)).
