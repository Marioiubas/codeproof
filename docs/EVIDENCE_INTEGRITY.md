# Evidence integrity

What each digest and signature in CodeProof covers, what it does not, and how a gate uses them (v0.23).

A digest shows that bytes did not change after it was taken. A signature shows *who* took it. Neither shows that the evidence is true: a signed report of a test run is still only as good as the run. CodeProof never treats a digest as proof of correctness.

## Verification reports (`.codeproof/report.json`)

| Field | Covers | Does not cover |
|---|---|---|
| `proof_hash` | The whole report with `proof_hash` and `signature` cleared. | Anything outside the report. It is unkeyed: anyone who edits the report can recompute it. |
| `signature` (`verify --sign-key`) | `proof_hash`, signed with Ed25519. | The key's owner: a key id identifies a key, not a person. |
| `source_tree_hash` | Every *scanned* source file (the seven supported languages, minus excludes). | Test data, fixtures, shell drivers, build configuration, files in other languages. |
| `manifest.config_digest` | The active `codeproof.toml`. | |
| `manifest.dependency_digest` | Fourteen manifest and lock file names at the root. | Nested workspaces, `.cargo/config.toml`, tool configs. |
| `manifest.input_tree_digest` | Every non-ignored file under the root, taken before the tests run. `.gitignore` applies inside a git work tree; `.git/` and the default excludes are skipped. | Ignored files, files outside the root, the network, the environment. |

`check-proof` compares each digest with the live tree and labels them by coverage. "Source Tree Fresh" covers scanned source only; "Input Tree Fresh" covers everything else the tests could read, and a mismatch there makes `check-proof` exit 1.

## Acceptance reports

An acceptance report (`schema_version` 1.0) carries no integrity by default: anything could have written it. `codeproof seal <report> [--sign-key <key>]` adds a `seal`:

- `seal.digest`: SHA-256 of the report serialised with `seal` removed;
- `seal.signature` (optional): Ed25519 over the digest.

## How a gate grades evidence

Every report the gate loads gets one integrity grade, recorded in the decision's `evidence` list and printed as `evidence: <path> [grade]`:

| Grade | Meaning | Effect |
|---|---|---|
| `signed` | The seal holds and its signature verifies against `--evidence-key`. | None. |
| `sealed` | The seal holds; no signature was checked, or it did not verify against the key. | A warning-free pass, unless the policy requires signed evidence. |
| `unverified` | No seal (an unsealed acceptance report, or a verification report without `proof_hash`). | A warning. |
| `broken` | The seal does not match the content: the report was edited after it was sealed. | Every passing or informational check becomes inconclusive with an `integrity:` reason. Failing checks stay failing. |

A policy with `require_signed_evidence = true` (in `[policy]`) blocks unless every report is `signed`. Pass the CI key's public half with `gate --evidence-key ci.pub.pem` (or `evidence_key` in the API's `gate` params).

## Approvals (version 2)

`codeproof approve` signs, with the approver's key:

```
["codeproof-approval:v2", <policy digest>, <changes digest>, <approved_by>, <expires_at>]
```

The changes digest has one line per protected path the change touches: `path<TAB>sha256:<content>`, `path<TAB>deleted`, or `path<TAB>symlink:sha256:<target>`. The gate recomputes it from the work tree, so an approval:

- covers the approved bytes only: changing a protected file again after approval blocks;
- names its approver under the signature: editing `approved_by` breaks it;
- expires (`--valid-for`, default 168 hours): extending `expires_at` breaks the signature, and an expired approval blocks.

Commits are deliberately not signed: a rebase that leaves the protected content unchanged stays approved, and one that changes it does not.

Version 1 approvals (before 0.23) bind path names only. They are refused unless the policy sets `[protect] accept_v1_approvals = true`. That switch is for migration; re-approve with `codeproof approve` and remove it.

## Remediation

`codeproof remediation` additionally requires that the fresh decision:

- checked protection at least as strictly as the original (`changed_paths_checked`, `policy_digest_pinned`): fails when the original had a check the fresh one lacks, and is inconclusive when neither had it;
- judged new evidence: a different subject version or digest, or different evidence bytes. Re-gating the same evidence is not a fix.

## Compare

`codeproof compare` reports as regressions:

- requirements present in the baseline and missing from the current report (`removed_requirements`);
- an overall verdict that got worse (`verdict_downgrade`, for example `PASS -> INCONCLUSIVE`);
- a changed `codeproof.toml` (`config_changed`): the current report was judged by a different bar.

## Configuration

Unknown keys in `codeproof.toml` are an error (since 0.23): a misspelt key silently disables the setting it meant. Unknown keys in a release policy have been an error since 0.22.1.

## Not covered

- Who ran a command. Keys identify keys; bind keys to people in your key management.
- Freshness of anything outside the root: services, datasets fetched at test time, the network.
- Truth: a signed report of a flaky or vacuous test suite is still flaky or vacuous. The analysis rules address that, not the seals.
