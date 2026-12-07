# Isolated Container Execution (`v0.7.1`)

`ExecutionMode::Isolated` (`--exec-mode isolated`) executes repository test commands, coverage commands, and mutation runs inside an unprivileged **Docker** or **Podman** container (`src/exec.rs`, `src/runner.rs`), failing closed if no container runtime or image is configured.

## Hardened Container Controls

When `ContainerIsolationConfig` runs a command via `docker run` or `podman run`:

- **No network egress**: `--network none`
- **Read-only root filesystem**: `--read-only` with ephemeral `--tmpfs /tmp:rw,nosuid,size=512m`
- **Dropped capabilities & privilege escalation block**: `--cap-drop ALL --security-opt no-new-privileges:true`
- **Resource bounds**: `--pids-limit 256 --memory 2g --cpus 2`
- **Explicit workspace bind mount**: `-v <repo_root>:/workspace -w /workspace`
- **Non-root by default** (`v0.7.1`): `--user <host-uid>:<host-gid>` with `HOME=/tmp`, so the container never runs as root unless CodeProof itself does, and files written into the workspace keep host ownership.
- **Argument-injection safe** (`v0.7.1`): container values (image, network, limits, mount path, user) are passed as separate argv entries, may not start with `-`, the mount path may not contain `:`/`,`, and `--` terminates option parsing before the image. A repository's own `codeproof.toml` (`[project].container_image`) therefore cannot smuggle flags such as `--privileged` into `docker run`.
- **Env isolation & secret stripping**: Drops host credential variables (`SECRET`, `TOKEN`, `KEY`, `PASS`, `CREDENTIAL`, `AUTH`, `AWS_*`, `OPENAI_*`, `ANTHROPIC_*`, `GH_*`, `GITHUB_*`) as well as host-specific path variables (`PATH`, `HOME`, `CARGO_HOME`, `RUSTUP_HOME`, etc.), passing only explicit container-safe variables (`NO_COLOR`, `CLICOLOR`, `LANG`, `TERM`, plus policy-remapped workspace variables).
- **Timeout cleanup**: Kills the child process group AND invokes `<docker|podman> rm -f <container_name>` on timeout so orphaned containers cannot persist.

## Fail-Closed Policy

CodeProof **never** fakes isolation or silently downgrades `ExecutionMode::Isolated` to `ExecutionMode::TrustedLocal`:

1. Omitting `--container-image` (and `[project].container_image`) refuses execution immediately.
2. Empty or shell-metacharacter inputs in container fields are rejected before spawning.
3. If `docker info` / `podman info` fails (for instance, daemon stopped or binary absent), `probe_container_runtime` returns an explicit error and halts execution.

## Live Verification

`scripts/isolation-smoke.sh` runs on every CI push (`live container isolation` job) against a real Docker daemon. It executes `fixtures/isolation-probe`, a hostile "test suite" that attempts network egress, rootfs writes, capability use, mounts, `chown`, Docker-socket access and reading decoy host credentials, and fails if any attempt succeeds. It also asserts that a repository-supplied `--privileged` image is refused, that a missing image fails closed, and that no `codeproof-*` containers are left behind.

```bash
scripts/isolation-smoke.sh target/debug/codeproof mirror.gcr.io/library/alpine:3.20
```

## CLI Usage & Artifact Recording

```bash
codeproof verify . --exec-mode isolated --container-image node:24-alpine --container-runtime docker
```

Container runtime and image metadata are recorded in `manifest.environment` (`container_runtime`, `container_image`) and folded into `manifest.environment.fingerprint` so cache entries and proof checks reflect the execution environment.
