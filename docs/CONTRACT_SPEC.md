# Behavioral Contract Specification (`v0.6.0`)

`src/contracts/` defines CodeProof's pluggable `ContractAdapter` trait and three zero-dependency adapters (`http`, `cli`, and `sqlite`) linked to `[[requirements]]` in `codeproof.toml`.

## Adapter Examples (`codeproof.toml`)

```toml
[contract_config]
base_url = "http://127.0.0.1:8080"
allow_remote = false
default_timeout_ms = 5000

# 1. HTTP/1.1 adapter (loopback-only by default)
[[contracts]]
name = "rejects expired token"
requirement_id = "AUTH-01"
kind = "http"
method = "POST"
path = "/verify"
body = '{"token":"expired"}'
expected_status = 401
expect_body_contains = "TOKEN_EXPIRED"
[contracts.expect_json_fields]
valid = false

# 2. CLI command adapter
[[contracts]]
name = "cli health check"
requirement_id = "CLI-01"
kind = "cli"
command = "./bin/app --status --json"
expected_exit_code = 0
expect_stdout_contains = "ok"
[contracts.expect_json_fields]
status = "ok"

# 3. Read-only workspace-confined SQLite adapter
[[contracts]]
name = "active user row invariant"
requirement_id = "DB-01"
kind = "sqlite"
db_path = "data/app.db"
query = "SELECT id, active FROM users WHERE active = 1;"
expect_row_count = 1
[contracts.expect_json_fields]
active = 1
```

## Safety & Execution Guardrails

1. **Opt-In Execution**: Contracts never run unless `--run-contracts` (CLI) or `run_contracts = true` (MCP) is explicitly passed. Otherwise configured contracts record `ContractOutcome::Skipped`.
2. **Execution Policy Enforcement**: `ExecutionMode::StaticOnly` and `--read-only` MCP servers reject or skip contract execution. HTTP and SQLite contracts run on the host, so `ExecutionMode::Isolated` skips them, and so does `ExecutionMode::Brokered` since 1.0.0-rc.6: before, they ran on the host past the broker. A skipped contract is no pass.
3. **HTTP Loopback Default**: `HttpContractAdapter` rejects non-loopback hosts (`127.0.0.1`, `localhost`, `::1`) **before DNS resolution or socket connection** unless `--allow-remote-contracts` is passed; reads are bounded to 1 MiB. The answer ends where its headers say (`Content-Length`, the last chunk), and interim answers (`100`, `103`) are passed over (1.0.0-rc.6).
4. **SQLite Workspace Confinement & Read-Only Mode**: `SqliteContractAdapter` canonicalizes `db_path`, refuses paths escaping the repository root, invokes `sqlite3 -readonly -json` directly without a shell, clears host env secrets, and enforces timeouts.
5. **Policy Interaction**: Failing or errored contracts fail their linked requirement (`EvidenceStatus::Failed`) and fail the overall run (`Verdict::Fail`).
