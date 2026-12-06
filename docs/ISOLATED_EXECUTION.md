# Isolated Container Execution (`v0.7.0`)

`ExecutionMode::Isolated` (`--exec-mode isolated`) executes repository test commands, coverage commands, and mutation runs inside an unprivileged **Docker** or **Podman** container (`src/exec.rs`, `src/runner.rs`), failing closed if no container runtime or image is configured.

## Hardened Container Controls

When `ContainerIsolationConfig` runs a command via `docker run` or `podman run`:

- **No network egress**: `--network none`
- **Read-only root filesystem**: `--read-only` with ephemeral `--tmpfs /tmp:rw,nosuid,size=512m`
- **Dropped capabilities & privilege escalation block**: `--cap-drop ALL --security-opt no-new-privileges:true`
- **Resource bounds**: `--pids-limit 256 --memory 2g --cpus 2`
- **Explicit workspace bind mount**: `-v <repo_root>:/workspace -w /workspace`
- **Env isolation & secret stripping**: Drops host credential variables (`SECRET`, `TOKEN`, `KEY`, `PASS`, `CREDENTIAL`, `AUTH`, `AWS_*`, `OPENAI_*`, `ANTHROPIC_*`, `GH_*`, `GITHUB_*`) as well as host-specific path variables (`PATH`, `HOME`, `CARGO_HOME`, `RUSTUP_HOME`, etc.), passing only explicit container-safe variables (`NO_COLOR`, `CLICOLOR`, `LANG`, `TERM`, plus policy-remapped workspace variables).
- **Timeout cleanup**: Kills the child process group AND invokes `<docker|podman> rm -f <container_name>` on timeout so orphaned containers cannot persist.

## Fail-Closed Policy

CodeProof **never** fakes isolation or silently downgrades `ExecutionMode::Isolated` to `ExecutionMode::TrustedLocal`:

1. Omitting `--container-image` (and `[project].container_image`) refuses execution immediately.
2. Empty or shell-metacharacter inputs in container fields are rejected before spawning.
3. If `docker info` / `podman info` fails (for instance, daemon stopped or binary absent), `probe_container_runtime` returns an explicit error and halts execution.

## CLI Usage & Artifact Recording

```bash
codeproof verify . --exec-mode isolated --container-image node:24-alpine --container-runtime docker
```

Container runtime and image metadata are recorded in `manifest.environment` (`container_runtime`, `container_image`) and folded into `manifest.environment.fingerprint` so cache entries and proof checks reflect the execution environment.
