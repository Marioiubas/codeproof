# Running CodeProof for an organisation

This guide covers running CodeProof as a shared service: the HTTP server
(with fair scheduling, deadlines, OIDC and tracing from 0.34), layered
policies, the transparency log, keys, the fleet view and the CI and editor
integrations. Each section states what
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

Secure defaults (re-audited in 0.39):
- **Listening.** The server listens on loopback unless `--allow-remote` is given. A non-loopback listener also needs a token (or tenants) and `--root`.
- **`--allow-exec`.** It lets requests run the repository's test, mutation and contract commands. It needs a token (or tenants) on every listener, loopback included, because any local user can reach a loopback port.
- **Refused paths.** A request naming a path outside `--root`, or one that does not exist, gets the same 403 answer either way. The answer never names the root, so a client cannot map the server's filesystem with it. The server's log records the detail. `params` must be an object (1.0.0-rc.4).
- **`gate`.** `policy_repo_path` is not needed: the server finds the policy's place in `repo_root` itself, protects it, and refuses a value that differs. `repo_root` must be the top directory of the repository, not a service's directory in it. For a policy kept in another repository, pass both. `changed_submodules` lists the submodules a change adds, moves, removes or replaces; with `repo_root` and `changed_paths` alone the server cannot know them, so pass them, or use the `gate` command with `--diff`. Both lists take paths from the top of the repository, as git prints them (1.0.0-rc.7). Empty and `.` segments are dropped (`golden//x`, `./golden/x`), and a directory stands for everything below it; write one that is no longer there with a `/` at the end. An absolute path, one with `..`, one that names the repository itself (`.`) and a line in another format are refused. `changed_paths_base` is the commit that the list was made against (1.0.0-rc.9). Pass it with `repo_root`: without it, a changed `.gitattributes` counts as a change of every protected file below it. So it does when a listed `.gitattributes` is at that commit as it is now, because the list was then made against another one ([EVIDENCE_INTEGRITY.md](EVIDENCE_INTEGRITY.md#how-a-protected-file-is-checked-out)).
- **Keys.** `codeproof keygen` creates private keys owner-only and never overwrites one. A signing key file that other users can write is refused.

### Capacity

| Limit | Flag | Default | Beyond it |
|---|---|---|---|
| Connections open at once | `--max-connections` | 256 | 503, at once |
| Connections from one address | `--per-ip` | 64 | 503, at once |
| Analysis threads | `--workers` | one per CPU, at most 32 | — |
| Analysis requests waiting | `--queue` | 64 | 503, at once |

- A connection must deliver its whole request within 30 seconds of connecting, however slowly it sends bytes.
- Bodies are capped at 1 MiB and headers at 16 KiB.
- A field beside `id`, `method` and `params` that is not known is refused (`jsonrpc` and `api_version` are allowed): `strict` belongs in `params`, and beside them it did nothing (1.0.0-rc.7). The MCP server refuses unknown arguments of a tool, and those of a wrong type, in the same way.
- Analysis runs on the worker pool, never on the connection threads. A burst therefore cannot start unbounded work, and a slow client holds only a small reader thread.
- Behind a load balancer, every client arrives from the balancer's address. Set `--per-ip` to at least `--max-connections` there, and enforce per-client limits at the balancer.

### Tenants

```toml
[[tenant]]
name = "payments"
token_env = "CP_TOKEN_PAYMENTS"   # the token stays in the environment
rate_per_minute = 120             # token bucket; bursts up to this size
max_in_flight = 4                 # analysis requests queued or running
weight = 2                        # share of the workers (1 to 100; default 1)
```

Each tenant authenticates with its own bearer token, or, with OIDC (below), with a JWT naming it. A tenant without `token_env` can sign in only through OIDC. Tokens must be at least 16 characters, and no two tenants may share one.

- **Comparison.** A presented token is compared in constant time against every tenant's token, so response timing does not reveal which tenant's token came close.
- **Rate limit.** A tenant over its request rate gets 429 with `Retry-After`.
- **In-flight cap.** A tenant at its in-flight cap gets 429. One tenant can fill the shared queue only up to its own cap.
- **Fair scheduling (0.34).** Each tenant has its own queue, within the shared `--queue` bound. Workers take requests by deficit round-robin: in each round a tenant with waiting requests is served up to `weight` requests before the next tenant's turn. Callers without a tenant (no tenants file) share one queue. A tenant flooding the server therefore delays another by at most the other tenants' weights' worth of requests, however many it sends. The `--queue` bound is shared, so keep each tenant's `max_in_flight` well below it: a tenant allowed to fill the whole queue can still make others wait for a slot (503).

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
| `codeproof_api_tenant_queued{tenant}` | gauge | requests per tenant waiting for a worker (0.34) |
| `codeproof_api_queue_wait_seconds_sum`, `_count` | summary | time waited for a worker, by tenant (0.34) |

Each analysis reply carries `Server-Timing: queue;dur=<ms>, total;dur=<ms>`, so a client can tell queueing from analysis.

The `tenant` label is set only after the tenant's token has been checked.

### Deadlines

```bash
codeproof api --listen … --analysis-timeout 120
```

- An analysis request that has not finished `--analysis-timeout` seconds after it was accepted (queue time included) is answered `504 Gateway Timeout` with `"verdict": "INCONCLUSIVE"` and error code `deadline_exceeded`. A partial analysis is never returned, and never as a pass.
- Analysis checks the deadline between files and between phases (analysis, tests, mutation, contracts), so a worker stops within one file's work and takes the next request. A request whose deadline passes while it is queued is not started.
- The caller waits at most two seconds past the deadline for the worker; a test command already running is bounded by `test_timeout_secs`, not by the deadline.

### OIDC bearer tokens

```bash
codeproof api --listen … --tenants tenants.toml \
  --oidc-issuer https://token.actions.githubusercontent.com \
  --oidc-audience codeproof --oidc-jwks /etc/codeproof/jwks.json \
  --oidc-tenant-claim codeproof_tenant
```

A bearer token with three dot-separated parts is validated as a JWT:

- The algorithm must be `RS256` (RSA ≥ 2048 bits), `ES256` (P-256) or `EdDSA` (Ed25519). `none`, HMAC algorithms and headers with `crit` are refused.
- The key is chosen by `kid` from the pinned JWKS file, or is the only key of the right type. Keys whose `use` is not `sig` are ignored. The signature is checked with the `openssl` command.
- `iss` must equal `--oidc-issuer`; `aud` must equal or contain `--oidc-audience`; `exp` is required; `exp`, `nbf` and `iat` are checked with 60 s leeway.
- The tenant claim must name a tenant in the tenants file (403 otherwise), whose rate, in-flight cap and weight then apply.
- The JWKS file is re-read when it changes, so keys rotate without a restart. CodeProof does not fetch it: pin it from your issuer (for example with a scheduled job) so that which keys are trusted stays your decision.
- A verified token is cached until it expires, so a client reusing a token pays for one signature check.

### Tracing

`--otel-file spans.jsonl` (or `CODEPROOF_OTEL_FILE`) on any command appends OpenTelemetry spans as OTLP/JSON, one `ExportTraceServiceRequest` per line, which an OpenTelemetry Collector's `otlpjsonfile` receiver can ship.

- Every command has a root span (`codeproof verify`, `codeproof gate`, …) with phases beneath it (`verify.analyze`, `verify.tests`, `verify.mutation`, `verify.contracts`, `scan.analyze`, `gate.decide`).
- The server writes an `api.request` span per request (method, route, status, tenant) and an `api.analyse` span on the worker. A W3C `traceparent` header continues the caller's trace; a malformed one starts a new trace.
- With tracing on, `gate` records the trace id in the decision (`trace_id`, covered by the decision digest), so a decision can be found in the traces and the reverse.

### Not built in

- **TLS and mTLS.** Terminate them at a reverse proxy, and have the proxy forward the bearer token.
- **Fetching the JWKS** and **OTLP/HTTP export**: see above; both are left to the operator's tooling.

## Policy layers

An organisation can set a floor that teams and repositories can only raise:

```bash
codeproof attest sign org.toml --purpose policy-layer --key org.pem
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
  A `min_confidence` below 0.80 is a loosening too when the base's rule states none (1.0.0-rc.10): a strict gate leaves an interval below 80% unresolved unless a rule says that it is enough. Let the base state the level that it accepts.
  With strict acceptance, by a layer or by `gate --strict`, so is a `min_level` below `tested` when the base's rule states none (1.0.0-rc.11): the gate then leaves a requirement unresolved whose tests were not seen to run, unless a rule says that less is enough. Without it a level only adds to what the base asks, and is not refused. `policy resolve` does not know the flag: it warns, also in a comment at the top of its output.
- **New rule.** It is added. With `require_all_checks_pass` in the base, one with a `min_confidence` below 0.80 is refused, unless a rule of the base is about the same checks: that rule stays, and asks for the level that it states, or for 80%. The base's rule has to name the same `checks`, or all of them by a pattern (`eval.*` for `eval.accuracy`), and no other `metric` or `subject`. The same holds under strict acceptance for a new rule with a `min_level` below `tested`, also when the base has a rule about `software.verification`, whose verdict rests on all requirements (1.0.0-rc.11).
- **`[policy]` settings.** They combine strictest-wins:
  - `block` beats `escalate`;
  - a `require_*` flag or `strict` set on any layer applies;
  - the stronger multiplicity procedure applies. A statistical check that passes on its own verdict (a rule without a `metric`, `require_all_checks_pass`) then also needs a rule with a `metric` and a bound, in the layer that asks for the correction or one above it, or it is unresolved;
  - the lower family alpha applies;
  - the narrower subject list applies.

  A layer that leaves a setting out never resets it.
- **`[protect]` paths.** They are the union of every layer's paths. Version 1 approvals are accepted only if every layer accepts them.

`codeproof policy resolve org.toml team.toml repo.toml --layer-key org.pub.pem` prints the merged policy. Gate with `--base-policy` rather than with that output: when a base layer sets `multiplicity`, and with it `require_all_checks_pass` or a rule without a `metric`, a single file cannot tell its rules from those of a lower layer, whose bounds would then count as the correction. The command warns about it (1.0.0-rc.7).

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

### What the exit code says

- `0` from `audit append`, or a decision (`0`, `1`, `3`) from `gate --log`: the record is in the log, and the log verifies.
- `2`: the record is not in the log, and the log is as it was. An entry that cannot be written whole (a full disk, a file-size limit, an error of the disk) is taken back.
- `2` with a message that says otherwise (1.0.0-rc.9): `the record is in …` or `the decision is logged as entry N …`. The disk refused to take the entry back, or the decision was logged and could then not be written to standard output or to `--decision-out`: a pipe or device that fails, or a file that can no longer be written or moved to its place. Do not log it again.

An interrupt (SIGINT, SIGTERM, SIGHUP, SIGQUIT) while the entry is being written waits until it is whole, for five seconds at most. The last line on stderr then says what the log holds: the entry, or, if the disk did not answer in that time, that it may be there, or a part of it. Nobody has to read that: if stderr is a pipe that is full, the command ends without it. An interrupt before that logs nothing.

With `--log`, `--decision-out` never holds a decision that is not in the log. Once a gate has decided, it puts an empty file of the same mode and owner in the place of the older decision there, before it signs and waits for the log; where no file was, it makes none. So a gate that then does not log its decision (a log that stays busy, a refusal, no room, an interrupt or SIGKILL), or without `--log` does not write it, leaves no older ACCEPT behind. Its error says that one was removed; a gate that was interrupted or killed says nothing about it. An empty file is no decision: `check-decision` and every other command that reads one exits 2 for it. So test what the file holds, not whether it is there. A gate that fails before it has decided (a missing report, wrong arguments) leaves the file as it was: go by the exit code, not by the file alone. The gate refuses a `--decision-out` that is one of the files it reads (a policy, a report, a key, the keyring and the keys in it, a list), by whatever name or link, before it touches anything.

When the log is the gate's, it writes the decision to a file beside the place, so a full disk is found before anything is logged, and moves it there once the decision is logged. A file that cannot be exchanged (one behind a link outside the repository, or mounted on its own into a container) is emptied instead, and filled with blanks for that moment. One that cannot be emptied either (mounted read-only) stays; the gate then logs nothing, exits 2 and names it. With exit `0`, `1` or `3` the decision was put where the path, as it was given, leads by then, also when directories or links were changed meanwhile. Of gates that share a log and a `--decision-out` and all log, the file has the decision that was logged last.

The limit: of two gates with one `--decision-out`, one that fails can empty the decision that the other has just logged. It is still in the log. Give each gate a path of its own where that matters.

A gate that is killed (SIGKILL, a power cut) in that moment can leave a file `.codeproof-…` beside the place, or the blanks. The file may hold a decision that is not in the log: delete it. Rarely, an interrupt leaves such a file, too; it is empty.

### Concurrent writers

Writers on one host are serialised by a lock of the operating system on `audit.jsonl.lock`, which is there while a writer works. The log needs a file system that supports file locks. Do not put it on a network filesystem shared by several hosts. Instead, send decisions to one writer.

The gate checks revoked keys and the serials of its policy layers again under this lock. If another gate has logged a newer layer meanwhile, it exits 2, logs nothing and leaves no decision at `--decision-out`: run it again with the newer layer. The same goes for a log that was cut or exchanged since the gate read it.

## Key revocation

A revocation list holds one key id (hex) per line, with `#` comments.

| Command | Effect of `--revoked` |
|---|---|
| `gate` | refuses (exit 2) when the evidence key, approver key, a layer key, its own signing key or the key of the log's checkpoint (`--log-key`, since 1.0.0-rc.9) is listed |
| `check-decision` | reports a decision signed by a listed key as not valid |
| `audit verify-log` | fails a checkpoint or witness signed by a listed key, and any logged record (decision, approval, policy) signed by or relying on one |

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

Roles: `evidence`, `approval`, `decision`, `log`, `witness`, `layer:<name>` and `layer:*`. `gate --keyring` refuses a configured key that lacks the role for its use or is outside its window now. That includes `--log-key`, which needs the role `log` (1.0.0-rc.9): **before upgrading**, add that key to the keyring if it is not in it, or the gate exits 2. `check-decision --keyring` requires the decision to be signed, verifies the signature against the keyring's copy of the key, and checks each key the decision relies on at the decision's `decided_at`. `audit verify-log --keyring` requires the checkpoint key to hold `log` and counts only witnesses that hold `witness`. That time is stated by the signer, so the window limits honest use of a key; revocation in the log is what stops a compromised one.

### Revocation in the log

```sh
echo '{"revoked_key_ids": ["3095abbcefcde69c"], "reason": "laptop lost"}' > rev.json
codeproof audit append audit.jsonl --kind revocation rev.json
```

Ids are the 16 hex characters CodeProof prints; any other length is refused. A record with one `"key_id": "<id>"` instead of the list works as well. Other fields are free, but `audit append` refuses a record that names a key where it would not be read (1.0.0-rc.9): `key_id` beside the list, a list that holds anything but ids, a field twice, and, in any field at any depth, whatever looks like a key id or a fingerprint (12 hex characters or more, alone, within a text, or in groups such as `AA:BB:…`; a UUID does not) and is not in the list. The SHA-256 fingerprint of a key in the list counts as that key. Only these fields may hold such a value:

- `reason`, `note`, `notes`, `comment`, `ticket`, `request_id`, `revocation_id`, `url`, `commit`;
- `revoked_by`, `approved_by`, `signed_by`, `signature`;
- `replaced_by`, `new_key_id`;
- for a time in digits, `at`, `at_us`, `date`, `time`, `time_us`, `revoked_at`.

The names are exact, and each may have `revocation_` before it. Whatever else has to be said goes into `note`. In a field called `revoked_keys`, or nearly so, a text without an id is refused as well: it may be one cut short. In a record of another `--kind`, a key id in a field that says `revoked` is refused. *Limit:* a key id in groups with `/` or a line break between them, or with `_` inside other text, is not recognised as one.

The command prints the ids it has revoked, and those that the record only names. A log that holds such a record from an earlier release is read as before: the ids outside `revoked_key_ids` were never revoked. `audit verify-log` names the entry and the field on stderr, until another entry revokes the id.

From that entry on:

- `audit append` refuses a record that relies on the key (its decision signature, approver, a policy layer, a piece of evidence, or the signer of an approval or attestation);
- `audit checkpoint` and `audit cosign` refuse to sign with it, and `verify-log` does not accept it as the key of a checkpoint that covers the revocation, nor count it as a witness;
- `audit verify-log` reports any later entry that relies on it;
- `gate --log audit.jsonl` refuses to use it;
- `check-decision --log audit.jsonl` requires the decision to be in the log, and fails it only if the key was revoked *before* the decision's entry.

### Policy-layer rollback

A layer states its release number as `serial = N` under `[policy]`. The decision records it with the layer. `gate --log` refuses a layer whose serial is lower than the highest the log has recorded for that layer name and layer key, and refuses a layer with no serial once a floor exists. When the gate signs its decisions (`--sign-key`), only logged decisions signed by that key set floors; without a signing key every logged decision counts. `--min-layer-version org=7` sets a floor without a log. A new layer key starts without a logged floor, so pin one when you rotate.

`--layer-key-for org=org.pub.pem --layer-key-for team=team.pub.pem` binds a key to each layer by the name in its `[policy]`. A file that claims the org's name must then carry the org key's attestation; `--layer-key` remains the key for layers without their own. Every name given to `--layer-key-for` or `--min-layer-version` must match a layer, and two layers may not share a name, so a named layer cannot be dropped or replaced by a copy of another. **Name your layers this way.** With `--layer-key` and `--log` alone, another layer signed by the same key passes under its own name; the gate only warns that a layer the log has recorded is missing (1.0.0-rc.4).

### Anchoring the log

The log is what revocation and rollback are checked against, so a deleted or truncated log would forget both. `gate --log audit.jsonl --log-checkpoint cp.json --log-key log.pub.pem` refuses a log that no longer holds the signed checkpoint. A revocation of `log.pub.pem` belongs in the `--revoked` list: one in the log itself is worth as much as the key that vouches for the log. Keep the latest checkpoint where the gate's runner can read it but not change it.

### Witnesses

A witness keeps its own copy of the log and countersigns checkpoints:

```sh
codeproof audit checkpoint audit.jsonl --sign-key log.pem -o cp.json
codeproof audit cosign witness-copy.jsonl --checkpoint cp.json --sign-key witness.pem --previous last-cp.json -o cp.json
codeproof audit verify-log audit.jsonl --checkpoint cp.json --key log.pub.pem --witness-key witness.pub.pem --witnesses 1
```

`cosign` refuses unless the witness's copy verifies and holds the checkpoint's head at its size, and, with `--previous`, still holds the earlier checkpoint (so the log only grew). That one must carry a valid signature of this witness: give the file that `cosign` wrote (1.0.0-rc.13; before, any checkpoint was taken). After a change of the witness's key, name the old public key with `--former-key` (a file with one key; more are refused); the first time, leave `--previous` out. The log's own key never counts as a witness, and one key counts once, however its file is written (a comment above the key, DER). With `--keyring`, each signature of a witness is held against the validity window by the time that it signs itself; the others under the same key id say nothing about it (1.0.0-rc.10). `--key` is refused without `--checkpoint`, which is all that it checks. The keys given with `--witness-key` are always read (1.0.0-rc.12): the result says `N of M given witnesses signed`, a key file that cannot be read is an error, and only `--witnesses N` makes a missing witness INVALID. *Limit:* `gate --log-checkpoint` has no option for witnesses and does not look at them: run `audit verify-log --witnesses N` on the same checkpoint before the gate. A writer that rewrites history after a witnessed checkpoint now needs every witness's cooperation.

### A log that is refused

`gate --log` and `audit append` refuse a log that does not verify. Keep a copy of the file before you change it, and stop every writer first. Verify against your latest checkpoint afterwards.

| Message | Likely cause | Repair |
|---|---|---|
| `not a log entry: EOF while parsing …` on the last line | A writer was killed (SIGKILL, a power cut) halfway through its entry, or the disk refused to take back what was written of one, which the writer said. It had not reported success. | Remove that incomplete last line, and nothing else |
| `the clock says …, but the last entry was appended at …` | The clock is behind, or was ahead when the last entry was written. Nothing was logged | Correct the clock. If the last entry's time is wrong, remove that entry and append its record again. Not possible for an entry that a checkpoint covers: start a new log, append the revocations again, and keep the old log with its checkpoints |
| `not a log entry: trailing characters …` | A writer up to 1.0.0-rc.7 wrote its entry on the line of one that had died before the newline | Put a newline between the two entries, before the second `{"schema":` |
| `appended before the entry it follows` on the last entry | A writer up to 1.0.0-rc.7 wrote it while its clock was behind | Correct the clock. Remove the last entry if it is the only one with this message, and append its record again once the clock is past the entry before it. Not possible for an entry that a checkpoint covers |
| `does not link to the entry before it`, or a wrong sequence number | Two writers, one of them up to 1.0.0-rc.7, took over one stale lock at once, or the log was edited | Treat it as edited until you know better. Start a new log, and keep the old one with its checkpoints |

Up to 1.0.0-rc.7 the last three can follow a command that exited 0. Update every writer of a log, and until then run `codeproof audit verify-log` after each append or gate.

### The lock

The operating system releases the lock when its writer ends, also when it is killed. The file `audit.jsonl.lock` holds the writer's pid, host, start time and PID namespace, and is removed afterwards. One that a killed writer left behind stops nobody on the same host; if it names nobody, the next writer waits five seconds first: when it is empty, or has only NUL bytes or the first part of a name of this host whose process is gone, as a crash of the machine leaves it (1.0.0-rc.11). Other text, a pid alone, any part of a name of another host or PID namespace, and one whose process is running (or whose pid is in use again) is left alone, and on Windows every part of a name: remove such a file by hand once no writer is at work. A writer that has no room for its whole name leaves the file empty (1.0.0-rc.10). (A release up to 1.0.0-rc.7 that stalls for longer than that between making the file and writing its name loses its lock.)

Releases up to 1.0.0-rc.7 go by the file alone, so they wait while a newer one writes. A file that such a release left is taken over only when its writer ran on this host, in the same PID namespace, and has exited; stderr says so. A file from another host, with other content, or that this user may neither write nor remove, is never touched: after `CODEPROOF_LOG_LOCK_WAIT_SECS` (30 s) the writer stops, exits 2 and names the holder. Remove the file by hand once that writer is gone. The same message with `another name` means that the log itself is locked: by a writer that reaches it by another name, or by a program around this command, such as `flock audit.jsonl codeproof …`. Use another file for that.

## Fleet view

```text
# repos.txt: <name> <directory of stored acceptance reports>
payments   reports/payments
search     reports/search
```

```bash
codeproof fleet report --repos repos.txt --format markdown
```

- Each repository is summarised by its latest report. Every file in the directory whose name ends in `.json`, in any case of letters, is read. A subdirectory is not: one that is not listed itself and has (one level down) a report that is not older than the latest is named, and the repository then counts as inconclusive (1.0.0-rc.14). A copy of a report that is in the directory itself, sealed or not, or what `evidence --from` made of it, is not named: `latest.json` beside a history, or `--output report.json` beside `.codeproof/report.json`.
- Which report is latest (0.34):
  - with `--log audit.jsonl`, the report that was the last to be cited by a decision in the transparency log for the first time (the log must verify). A later decision about an older report does not make that one the latest: after a release that failed, gating the report of the previous one again, for a rollback, leaves the repository at FAIL until there is a new report. A report no logged decision cites is listed but can never be latest;
  - with `--evidence-key KEY`, the report with the latest signed time among reports whose seal verifies against `KEY`. Unsigned reports are listed but can never be latest;
  - otherwise, by the report's own `generated_at` (as before 0.34), and the output says so (`latest_basis: self-reported`).
- A repository whose reports are all unanchored shows `NO ANCHORED REPORT` and counts as inconclusive.
- `fleet report --format json` matches `integrations/backstage/fleet-report.schema.json`; the Backstage plugin in `integrations/backstage` renders it.
- The summary also shows the pass rate, its change since the previous report and the trend. With `--log` or `--evidence-key` only anchored reports count for these (1.0.0-rc.11); the number of the others stands beside the trend, and one that states a later time than the latest report is named.
- It names what the latest report is about (`subject`, 1.0.0-rc.7), and lists the directories whose reports of one kind are about more than one subject. A latest report that was most likely stored in the wrong place is named, and a pass of it counts as inconclusive: the same file is also in the directory it belongs to (two directories with that one report and no other say nothing of each other), or all reports before it are about one other thing and another listed repository is the one about this, or two directories are named after each other's subjects. Several models or datasets in one directory, or several services of a monorepo, are no sign of that. *Limit:* a directory with nothing but a report that was written for another repository, and is not in that one's directory, shows only in the subject.
- A repository with no readable report counts as inconclusive, not as passing.
- Unreadable files are listed per repository, not silently dropped.
- With `--log`, it also names a report that the log has and the directory has not (1.0.0-rc.10): one about a subject of that directory that a decision cited for the first time after the latest report there, or together with it, accepted or not. Reports older than the latest may be pruned.
  - Of several missing reports of a subject, only the last one counts: with every file there it would be the latest.
  - If a decision that cites it did not accept, a pass of the repository counts as inconclusive. This also holds when the report is only in another directory of the list, among reports about something else.
  - If every decision that cites it accepted, there is only a note.
  - *Limit:* the note is no sign that the missing report passed. The log has what the decision said, not the verdict of each report, and a policy can accept a report that is FAIL itself, when no rule covers the check that failed. With the file there, the repository would show FAIL. In JSON output these notes are on stderr only.
  - *Limit:* a decision about several reports does not say which of them it did not accept. A missing report that passed, gated together with another subject's failure, makes the pass inconclusive: gate them apart.
  - When the file is there with other contents, the message says that it changed since it was gated. Seal a report before the gate, not after: the log knows it by its digest.
  - A log that gates of pull requests also write to, or one shared with a team that has a subject of the same name, gives these notes and inconclusive results for reports that were never meant to be in the directory. Give those gates a log of their own, or the subjects different names, or store their reports in the directory too.
  - *Limit:* in a directory about several subjects, only what is newer than the latest report of all of them is looked for.

## CI and editor integrations

| Where | How |
|---|---|
| GitHub Actions | `uses: Marioiubas/codeproof@v1.0.0-rc.14`. Annotates findings on the PR (`annotations: true`, the default). Also writes SARIF and a sticky comment. |
| Any GitHub job | `codeproof scan . --format github` prints workflow commands. |
| GitLab CI | `include` `integrations/gitlab/codeproof.gitlab-ci.yml`. It writes a Code Quality report (`--format gitlab`). |
| Buildkite | the plugin in `integrations/buildkite`. Its settings are read under whatever name the agent derives from the plugin's reference, and an unknown setting stops the step (1.0.0-rc.4). `base` is a branch, a full ref or, best, a commit id. The hook asks the server which commit has exactly that name and fetches that commit; `origin/X` (since 1.0.0-rc.9) and `refs/remotes/origin/X` are the server's branch `X`. A ref of another remote (`refs/remotes/upstream/X`), and any other ref that the clone has beside branches and tags, is taken from the clone alone: a step or hook before must have fetched it. A name that the server has as a branch and as a tag at different commits stops the step (1.0.0-rc.7). If only a tag has the name, it is that tag, as with `v1.2.0`: to insist on a branch, write `refs/heads/X` |
| pre-commit | `.pre-commit-hooks.yaml`, hook `codeproof-scan` |
| Editors | `codeproof lsp`: a language server over stdio that publishes scan findings as diagnostics on open, save and change. Edits in a burst are scanned once the editor is quiet for 200 ms (`CODEPROOF_LSP_DEBOUNCE_MS`, at most 5000); a malformed frame is answered with a JSON-RPC parse error (-32700) and the session continues |

### Escaping in annotations

Repository text reaches these outputs. GitHub workflow commands are escaped (`%`, CR, LF, and `:` and `,` in properties), so a crafted test name or message cannot inject a second command.

### GitLab fingerprints

GitLab fingerprints ignore line numbers. A finding that moves is therefore not reported as new.
