# Isolated Container Execution (`v0.7.1`)

`ExecutionMode::Isolated` (`--exec-mode isolated`) executes repository test commands, coverage commands, and mutation runs inside an unprivileged **Docker** or **Podman** container (`src/exec.rs`, `src/runner.rs`), failing closed if no container runtime or image is configured.

## Hardened Container Controls

When `ContainerIsolationConfig` runs a command via `docker run` or `podman run`:

- **No network egress**: `--network none`
- **Read-only root filesystem**: `--read-only` with ephemeral `--tmpfs /tmp:rw,nosuid,size=512m`
- **Dropped capabilities & privilege escalation block**: `--cap-drop ALL --security-opt no-new-privileges:true`
- **Resource bounds**: `--pids-limit 256 --memory 2g --cpus 2`
- **A private copy of the work tree** (`v0.38`): `-v <copy>:/workspace -w /workspace`, where `<copy>` is a fresh copy of the repository in a private temporary directory, deleted after the run. The original tree is never mounted writable (see below).
- **Read-only git metadata**: the original `.git` is mounted read-only over the copy (`-v <repo_root>/.git:/workspace/.git:ro`), so hooks, config and refs cannot be planted or rewritten.
- **Output directories**: a private directory CodeProof creates for a run's output outside the tree (the `NODE_V8_COVERAGE` directory of per-test coverage, the cargo target directory of a mutation worker) is mounted read-write at `/codeproof-env/<n>`; paths inside the tree point into the copy.
- **Non-root by default** (`v0.7.1`): `--user <host-uid>:<host-gid>` with `HOME=/tmp`, so the container never runs as root unless CodeProof itself does, and files written into the workspace copy keep host ownership.
- **Argument-injection safe** (`v0.7.1`): container values (image, network, limits, mount path, user) are passed as separate argv entries, may not start with `-`, the mount path may not contain `:`/`,`, and `--` terminates option parsing before the image. A repository's own `codeproof.toml` (`[project].container_image`) therefore cannot smuggle flags such as `--privileged` into `docker run`.
- **Env isolation & secret stripping**: Drops host credential variables (`SECRET`, `TOKEN`, `KEY`, `PASS`, `CREDENTIAL`, `AUTH`, `AWS_*`, `OPENAI_*`, `ANTHROPIC_*`, `GH_*`, `GITHUB_*`) as well as host-specific path variables (`PATH`, `HOME`, `CARGO_HOME`, `RUSTUP_HOME`, etc.), passing only explicit container-safe variables (`NO_COLOR`, `CLICOLOR`, `LANG`, `TERM`, plus policy-remapped workspace variables).
- **Timeout cleanup**: Kills the child process group AND invokes `<docker|podman> rm -f <container_name>` on timeout so orphaned containers cannot persist.

## The Workspace Copy (`v0.38`)

Until 0.37 the repository was bind-mounted read-write, so a hostile test suite could rewrite tracked files in the real tree (the residual risk left by 0.25). Since 0.38 every isolated run (`verify`'s baseline tests, `coverage_command`, per-test coverage, every mutation run) works on a copy (`IsolatedWorkspace` in `src/exec.rs`):

- **Faithful.** Every file and directory is copied, ignored and build directories (`target/`, `node_modules/`) included, so the suite finds what it would find in the original. Permission bits (the executable bit included) and modification times are kept, so build tools do not treat every file as changed. Sockets, FIFOs and devices are skipped.
- **Links are copied as links**, with their target text unchanged, and never followed while copying: a link that points out of the tree cannot pull host files into the copy. Inside the container it resolves in the container's own filesystem.
- **Outputs are read from the copy**: `coverage_command` output and `[project].results` files are read from where the run wrote them, before the copy is deleted.
- **The original is never written.** The copy is removed after the run (also after a timeout, once the container is removed). If CodeProof itself is killed, the copy is left in the temporary directory, but the original tree is still untouched.
- **Cost.** Copying takes time and disk in proportion to the tree, build directories included (Linux shares extents where the filesystem supports reflinks). A large `target/` or `node_modules/` makes every isolated run slower; mutation testing copies once per run.
- **Where.** The copy is made under the system temporary directory (`TMPDIR` on Unix). With a VM-backed runtime (Docker Desktop, a Podman machine) that directory must be shared with the VM; set `TMPDIR` to a shared directory if it is not.

## Fail-Closed Policy

CodeProof **never** fakes isolation or silently downgrades `ExecutionMode::Isolated` to `ExecutionMode::TrustedLocal`:

1. Omitting `--container-image` (and `[project].container_image`) refuses execution immediately.
2. Empty or shell-metacharacter inputs in container fields are rejected before spawning.
3. If `docker info` / `podman info` fails (for instance, daemon stopped or binary absent), `probe_container_runtime` returns an explicit error and halts execution.

## Live Verification

`scripts/isolation-smoke.sh` runs on every CI push (`live container isolation` job) against a real Docker daemon. It executes `fixtures/isolation-probe`, a hostile "test suite" that attempts network egress, rootfs writes, capability use, mounts, `chown`, Docker-socket access, writes to `.git` and reading decoy host credentials, and fails if any attempt succeeds. The probe also rewrites a source file and plants new files in its workspace; the script checks that the host tree's hash (every path and byte, `.git` included) is unchanged afterwards and that the workspace copy was removed. It also asserts that a repository-supplied `--privileged` image is refused, that a missing image fails closed, and that no `codeproof-*` containers are left behind.

```bash
scripts/isolation-smoke.sh target/debug/codeproof mirror.gcr.io/library/alpine:3.20
```

## CLI Usage & Artifact Recording

```bash
codeproof verify . --exec-mode isolated --container-image node:24-alpine --container-runtime docker
```

Container runtime and image metadata are recorded in `manifest.environment` (`container_runtime`, `container_image`) and folded into `manifest.environment.fingerprint` so cache entries and proof checks reflect the execution environment.
