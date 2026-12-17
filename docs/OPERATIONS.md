# Running CodeProof for an organisation

This guide covers what 0.32 added for running CodeProof as a shared service:
the HTTP server, layered policies, the transparency log, key revocation,
the fleet view and the CI and editor integrations. Each section states what
the feature guarantees and what it does not.

## The HTTP server

```bash
codeproof api --listen 0.0.0.0:8787 --allow-remote --root /srv/repos \
  --tenants /etc/codeproof/tenants.toml --workers 8 --queue 64
```

### Requests and probes

| Route | Token | Answered on |
|---|---|---|
| `POST /v1` | yes | the analysis pool |
| `GET /v1/version` | yes | the connection thread |
| `GET /metrics` | yes | the connection thread |
| `GET /healthz` | no | the connection thread |
| `GET /readyz` | no | the connection thread |

- `/healthz` returns 200 while the process accepts connections.
- `/readyz` returns 503 when no worker is running or the queue is full.
- Both probes carry no data, so orchestrators can call them without a token.

### Capacity

| Limit | Flag | Default | Beyond it |
|---|---|---|---|
| Connections open at once | `--max-connections` | 256 | 503, at once |
| Connections from one address | `--per-ip` | 64 | 503, at once |
| Analysis threads | `--workers` | one per CPU, at most 32 | — |
| Analysis requests waiting | `--queue` | 64 | 503, at once |

- A connection must deliver its whole request within 30 seconds of connecting, however slowly it sends bytes.
- Bodies are capped at 1 MiB and headers at 16 KiB.
- Analysis runs on the worker pool, never on the connection threads. A burst therefore cannot start unbounded work, and a slow client holds only a small reader thread.
- Behind a load balancer, every client arrives from the balancer's address. Set `--per-ip` to at least `--max-connections` there, and enforce per-client limits at the balancer.

### Tenants

```toml
[[tenant]]
name = "payments"
token_env = "CP_TOKEN_PAYMENTS"   # the token stays in the environment
rate_per_minute = 120             # token bucket; bursts up to this size
max_in_flight = 4                 # analysis requests queued or running
```

Each tenant authenticates with its own bearer token. Tokens must be at least 16 characters, and no two tenants may share one.

- **Comparison.** A presented token is compared in constant time against every tenant's token, so response timing does not reveal which tenant's token came close.
- **Rate limit.** A tenant over its request rate gets 429 with `Retry-After`.
- **In-flight cap.** A tenant at its in-flight cap gets 429. One tenant can fill the shared queue only up to its own cap.
- **The queue.** The queue is shared and first come, first served. It is not split per tenant.

### Metrics

`/metrics` returns Prometheus text format:

| Metric | Type | Content |
|---|---|---|
| `codeproof_api_requests_total{route,status,tenant}` | counter | requests answered |
| `codeproof_api_request_seconds_sum`, `codeproof_api_request_seconds_count` | summary | analysis time, by tenant |
| `codeproof_api_connections` | gauge | connections open now |
| `codeproof_api_queue_depth` | gauge | analysis requests waiting |
| `codeproof_api_queue_capacity` | gauge | queue size |
| `codeproof_api_workers` | gauge | workers running |
| `codeproof_api_workers_busy` | gauge | workers analysing now |
| `codeproof_api_tenant_in_flight{tenant}` | gauge | requests per tenant, queued or running |

The `tenant` label is set only after the tenant's token has been checked.

### Not built in

- **TLS, mTLS and OIDC.** Terminate them at a reverse proxy, and have the proxy forward the bearer token.
- **Mapping identities to tokens.** With OIDC, the proxy is where an identity becomes a tenant token.

## Policy layers

An organisation can set a floor that teams and repositories can only raise:

```bash
codeproof attest sign org.toml --purpose policy-layer --sign-key org.pem
codeproof gate --base-policy org.toml --base-policy team.toml \
  --layer-key org.pub.pem --policy codeproof-policy.toml --report evidence.json
```

### Signing

- Each base layer must carry an attestation (`org.toml.att.json`) signed by `--layer-key` with purpose `policy-layer`.
- An unsigned or edited layer is refused.
- The decision record lists every layer under `policy.layers`, with its name, path, digest and signing key.

### Which layer wins

- **Rule with a base rule's id.** It may only tighten that rule:
  - raise `min`, `min_n`, `min_trials`, `min_checks`, `min_confidence`, `min_agreement` or `min_level`;
  - lower `max`;
  - narrow `kinds`.

  Changing a rule's `checks`, `metric` or `subject` is rejected, since it would take the rule off the evidence it governed. So is any loosening, and the gate refuses to run.
- **New rule.** It is added.
- **`[policy]` settings.** They combine strictest-wins:
  - `block` beats `escalate`;
  - a `require_*` flag set on any layer applies;
  - the stronger multiplicity procedure applies;
  - the lower family alpha applies;
  - the narrower subject list applies.

  A layer that leaves a setting out never resets it.
- **`[protect]` paths.** They are the union of every layer's paths. Version 1 approvals are accepted only if every layer accepts them.

`codeproof policy resolve org.toml team.toml repo.toml --layer-key org.pub.pem` prints the merged policy.

## Transparency log

```bash
codeproof gate ... --log audit.jsonl          # append each decision
codeproof audit append audit.jsonl --kind approval approval.json
codeproof audit verify-log audit.jsonl
codeproof audit checkpoint audit.jsonl --sign-key log.pem -o cp-2026-12-15.json
codeproof audit verify-log audit.jsonl --checkpoint cp-2026-12-15.json --key log.pub.pem
codeproof audit export audit.jsonl --format siem > audit.ndjson
```

### What each entry holds

- the record exactly as written;
- its SHA-256;
- the previous entry's hash;
- a hash over all of these.

### What `verify-log` detects

- an edited entry;
- a deleted entry;
- reordered entries;
- an entry inserted in the middle.

### What it cannot detect from the log alone

`verify-log` without a checkpoint cannot tell when entries are cut from the end, or when the whole log is replaced by a new chain. A signed checkpoint records the size and head at one moment. Verifying against it detects:

- removal of any entry it covers;
- a different history up to that point.

Keep checkpoints somewhere the log's writer cannot change, such as a WORM bucket or a ticket. Verify against the latest checkpoint.

Integrity holds only up to the last checkpoint stored out of the writer's reach. Anyone who can write the file can rewrite everything after that checkpoint and recompute the chain, and `verify-log` will accept the result. Take checkpoints often, for example after every release or every day.

`audit append --kind decision` refuses a file that is not an intact decision record, so a log entry of that kind always names a record whose digest checked out when it was logged.

### Concurrent writers

Writers on one host are serialised by a lock file (`audit.jsonl.lock`). Do not put the log on a network filesystem shared by several hosts. Instead, send decisions to one writer.

## Key revocation

A revocation list holds one key id (hex) per line, with `#` comments.

| Command | Effect of `--revoked` |
|---|---|
| `gate` | refuses (exit 2) when the evidence key, approver key, a layer key or its own signing key is listed |
| `check-decision` | reports a decision signed by a listed key as not valid |
| `audit verify-log` | fails a checkpoint signed by a listed key |

Rotation is manual:

1. Generate a new key.
2. Distribute the new public key.
3. Add the old key's id to the list.

Signatures do not carry a time the verifier can trust, so a revocation *list* is all-or-nothing: a revoked key's past signatures stop counting too. Revocation in the transparency log (below) keeps earlier signatures valid.

## Keys and trust anchors

Since 0.33.

### Signers

Every option that takes a private key accepts three forms:

| Form | Where the key is | How CodeProof signs |
|---|---|---|
| `path/to/key.pem` | an Ed25519 PEM file | `openssl pkeyutl` |
| `command:/path/to/program` | anywhere the program reaches (a cloud KMS, a vault) | runs `program public-key` (PEM public key on stdout) and `program sign` (message on stdin, hex signature on stdout) in its own process group, each within `CODEPROOF_SIGNER_TIMEOUT_SECS` (60 s); the path must be absolute |
| `pkcs11:token=…;object=…;type=private` | an HSM | `openssl` with the `pkcs11` provider, configured in `OPENSSL_CONF` (module path and PIN source are the operator's) |

A signature from a `command:` or `pkcs11:` signer is verified against the public key the same signer reports before it is used, so a misconfigured signer fails instead of producing records nobody can verify. With SoftHSM, add `pkcs11-module-quirks = no-deinit` to the provider section: without it `openssl` can crash at exit after writing its output, and CodeProof treats that as a failed signature. Signer references are read from the command line only, never from a repository or a request.

### Keyring

```toml
# keys.toml: paths are relative to this file
[[key]]
public_key = "org-2026.pub.pem"
roles = ["layer:org"]
not_before = "2026-01-01T00:00:00Z"
not_after = "2027-01-01T00:00:00Z"

[[key]]
public_key = "ci.pub.pem"
roles = ["decision", "evidence"]
id = "3095abbcefcde69c"   # optional; refused if it does not match the key
```

Roles: `evidence`, `approval`, `decision`, `log`, `witness`, `layer:<name>` and `layer:*`. `gate --keyring` refuses a configured key that lacks the role for its use or is outside its window now. `check-decision --keyring` requires the decision to be signed, verifies the signature against the keyring's copy of the key, and checks each key the decision relies on at the decision's `decided_at`. `audit verify-log --keyring` requires the checkpoint key to hold `log` and counts only witnesses that hold `witness`. That time is stated by the signer, so the window limits honest use of a key; revocation in the log is what stops a compromised one.

### Revocation in the log

```sh
echo '{"revoked_key_ids": ["3095abbcefcde69c"], "reason": "laptop lost"}' > rev.json
codeproof audit append audit.jsonl --kind revocation rev.json
```

Ids are the 16 hex characters CodeProof prints; any other length is refused. From that entry on:

- `audit append` refuses a record that relies on the key (its decision signature, approver, a policy layer, a piece of evidence, or the signer of an approval or attestation);
- `audit checkpoint` and `audit cosign` refuse to sign with it, and `verify-log` does not accept it as the key of a checkpoint that covers the revocation, nor count it as a witness;
- `audit verify-log` reports any later entry that relies on it;
- `gate --log audit.jsonl` refuses to use it;
- `check-decision --log audit.jsonl` requires the decision to be in the log, and fails it only if the key was revoked *before* the decision's entry.

### Policy-layer rollback

A layer states its release number as `serial = N` under `[policy]`. The decision records it with the layer. `gate --log` refuses a layer whose serial is lower than the highest the log has recorded for that layer name and layer key, and refuses a layer with no serial once a floor exists. When the gate signs its decisions (`--sign-key`), only logged decisions signed by that key set floors; without a signing key every logged decision counts. `--min-layer-version org=7` sets a floor without a log. A new layer key starts without a logged floor, so pin one when you rotate.

`--layer-key-for org=org.pub.pem --layer-key-for team=team.pub.pem` binds a key to each layer by the name in its `[policy]`. A file that claims the org's name must then carry the org key's attestation; `--layer-key` remains the key for layers without their own. Every name given to `--layer-key-for` or `--min-layer-version` must match a layer, and two layers may not share a name, so a named layer cannot be dropped or replaced by a copy of another.

### Anchoring the log

The log is what revocation and rollback are checked against, so a deleted or truncated log would forget both. `gate --log audit.jsonl --log-checkpoint cp.json --log-key log.pub.pem` refuses a log that no longer holds the signed checkpoint. Keep the latest checkpoint where the gate's runner can read it but not change it.

### Witnesses

A witness keeps its own copy of the log and countersigns checkpoints:

```sh
codeproof audit checkpoint audit.jsonl --sign-key log.pem -o cp.json
codeproof audit cosign witness-copy.jsonl --checkpoint cp.json --sign-key witness.pem --previous last-cp.json -o cp.json
codeproof audit verify-log audit.jsonl --checkpoint cp.json --key log.pub.pem --witness-key witness.pub.pem --witnesses 1
```

`cosign` refuses unless the witness's copy verifies and holds the checkpoint's head at its size, and, with `--previous`, still holds the earlier checkpoint (so the log only grew). The log's own key never counts as a witness, and one key counts once. A writer that rewrites history after a witnessed checkpoint now needs every witness's cooperation.

### Lock takeover

The lock file holds the writer's pid, host, start time and PID namespace. Another writer takes it over only when the holder ran on the same host, in the same PID namespace, and its process has exited, and says so on stderr. A writer removes the lock on exit only if it still holds it. A lock from a live process, from another host, or that cannot be read is never broken: after `CODEPROOF_LOG_LOCK_WAIT_SECS` (30 s) the writer stops and names the holder.

## Fleet view

```text
# repos.txt: <name> <directory of stored acceptance reports>
payments   reports/payments
search     reports/search
```

```bash
codeproof fleet report --repos repos.txt --format markdown
```

- Each repository is summarised by its latest report, by `generated_at`.
- The summary also shows the pass rate and its change since the previous report.
- A repository with no readable report counts as inconclusive, not as passing.
- Unreadable files are listed per repository, not silently dropped.

## CI and editor integrations

| Where | How |
|---|---|
| GitHub Actions | `uses: Marioiubas/codeproof@v0.32.0`. Annotates findings on the PR (`annotations: true`, the default). Also writes SARIF and a sticky comment. |
| Any GitHub job | `codeproof scan . --format github` prints workflow commands. |
| GitLab CI | `include` `integrations/gitlab/codeproof.gitlab-ci.yml`. It writes a Code Quality report (`--format gitlab`). |
| Buildkite | the plugin in `integrations/buildkite` |
| pre-commit | `.pre-commit-hooks.yaml`, hook `codeproof-scan` |
| Editors | `codeproof lsp`: a language server over stdio that publishes scan findings as diagnostics on open and save |

### Escaping in annotations

Repository text reaches these outputs. GitHub workflow commands are escaped (`%`, CR, LF, and `:` and `,` in properties), so a crafted test name or message cannot inject a second command.

### GitLab fingerprints

GitLab fingerprints ignore line numbers. A finding that moves is therefore not reported as new.
