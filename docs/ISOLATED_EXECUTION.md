# Isolated Container Execution (`v0.7.1`)

`ExecutionMode::Isolated` (`--exec-mode isolated`) executes repository test commands, coverage commands, and mutation runs inside an unprivileged **Docker** or **Podman** container (`src/exec.rs`, `src/runner.rs`), failing closed if no container runtime or image is configured.

## Hardened Container Controls

When `ContainerIsolationConfig` runs a command via `docker run` or `podman run`:

- **No network egress**: `--network none`
- **Read-only root filesystem**: `--read-only` with ephemeral `--tmpfs /tmp:rw,nosuid,size=512m`
- **Dropped capabilities & privilege escalation block**: `--cap-drop ALL --security-opt no-new-privileges:true`
- **Resource bounds**: `--pids-limit 256 --memory 2g --cpus 2`
- **A private copy of the work tree** (`v0.38`): `--mount type=bind,source=<copy>,target=/workspace -w /workspace`, where `<copy>` is a fresh copy of the repository in a private temporary directory, deleted after the run. The original tree is never mounted writable (see below).
- **Read-only git metadata**: the original `.git` is mounted read-only over the copy (`--mount type=bind,source=<repo_root>/.git,target=/workspace/.git,readonly`), so hooks, config and refs cannot be planted or rewritten. A `.git` that is a symbolic link is copied as a link (like every link) and not mounted, since mounting it would expose whatever it points to; git inside the container then finds no repository.
- **Output directories**: a private directory CodeProof creates for a run's output outside the tree (the `NODE_V8_COVERAGE` directory of per-test coverage, the cargo target directory of a mutation worker) is mounted read-write at `/codeproof-env/<n>`; paths inside the tree point into the copy.
- **Bind mounts use `--mount`** (`v0.38`), not `-v`: `-v` splits on `:`, so a temporary directory such as `/tmp/a:b` broke every run. A `--mount` value is one CSV record, so a path holding `,` or `"` is quoted (`"source=/tmp/a,b"`); a path holding a line break is refused.
- **Labels**: every container carries `--label org.codeproof.run=<pid>` and `--label org.codeproof.host=<host>/<pid namespace>`, and is named `codeproof-<pid>-<nanos>`, so leftovers can be identified (`docker ps -a --filter name=codeproof-`).
- **The container ends with its client** (`v0.38`): the command runs under a small `sh` wrapper (`CONTAINER_WRAPPER` in `src/exec.rs`, builtins only) with `--interactive`; CodeProof holds the container's stdin open and never writes to it. When the `docker run` client goes away for any reason, stdin reaches end-of-file and the wrapper kills every process in the container (`kill -9 -1`), so the container exits and `--rm` removes it. The command itself gets `/dev/null` as stdin and its exit status is returned unchanged.
- **Non-root by default** (`v0.7.1`): `--user <host-uid>:<host-gid>` with `HOME=/tmp`, so the container never runs as root unless CodeProof itself does, and files written into the workspace copy keep host ownership.
- **Argument-injection safe** (`v0.7.1`): container values (image, network, limits, mount path, user) are passed as separate argv entries, may not start with `-`, the mount path may not contain `:`/`,`, and `--` terminates option parsing before the image. A repository's own `codeproof.toml` (`[project].container_image`) therefore cannot smuggle flags such as `--privileged` into `docker run`.
- **Env isolation & secret stripping**: Drops host credential variables (`SECRET`, `TOKEN`, `KEY`, `PASS`, `CREDENTIAL`, `AUTH`, `AWS_*`, `OPENAI_*`, `ANTHROPIC_*`, `GH_*`, `GITHUB_*`) as well as host-specific path variables (`PATH`, `HOME`, `CARGO_HOME`, `RUSTUP_HOME`, etc.), passing only explicit container-safe variables (`NO_COLOR`, `CLICOLOR`, `LANG`, `TERM`, plus policy-remapped workspace variables).
- **Timeout cleanup**: Kills the child process group AND invokes `<docker|podman> rm -f <container_name>` on timeout so orphaned containers cannot persist.
- **Runtime failures are execution errors**: `docker run` / `podman run` exit 125 when the runtime itself cannot start the container (an invalid mount, a missing image, a daemon error). That is reported as an error (exit 2), like an unreachable daemon, never as a failing test. A test command that itself exits 125 is reported the same way (never as a pass).

## The Workspace Copy (`v0.38`)

Until 0.37 the repository was bind-mounted read-write, so a hostile test suite could rewrite tracked files in the real tree (the residual risk left by 0.25). Since 0.38 every isolated run (`verify`'s baseline tests, `coverage_command`, per-test coverage, every mutation run) works on a copy (`IsolatedWorkspace` in `src/exec.rs`):

- **Faithful.** Every file and directory is copied, ignored and build directories (`target/`, `node_modules/`) included, so the suite finds what it would find in the original. Permission bits (the executable bit included) and modification times are kept, so build tools do not treat every file as changed. Sockets, FIFOs and devices are skipped.
- **Links are copied as links**, with their target text unchanged, and never followed while copying: a link that points out of the tree cannot pull host files into the copy. Inside the container it resolves in the container's own filesystem.
- **Outputs are read from the copy, never through a link** (`v0.38`): `coverage_command` output, a per-test `NODE_V8_COVERAGE` directory and `[project].results` files are read from where the run wrote them, before the copy is deleted. The container could have planted anything there, so every such file is opened component by component below the copy (or the mounted directory) with `O_NOFOLLOW` (`src/confined.rs`): a symbolic link anywhere in the path is refused, so `lcov.info -> /etc/shadow` cannot pull a host file into the report; only a regular file is read, so `-> /dev/zero` or a FIFO cannot exhaust memory or hang; and the size is capped (512 MiB per coverage file, 64 MiB per results file). A refused coverage file is an error, not a silently truncated or empty report. A `coverage_path` outside the copy is refused in isolated mode.
- **Coverage paths are mapped back onto the repository**: inside the container the tree is at `/workspace` (the configured `workdir_mount`), so coverage tools report `/workspace/src/a.py`; those paths, and paths under the copy's host directory, are made relative (at a component boundary) and matched to the repository's files. Source files needed to interpret V8 coverage are read from the repository, not the copy.
- **Private.** The copy is made in a directory created with mode `0700` on Unix, so other users of the host cannot read the repository through it, whatever the modes inside.
- **The original is never written.** The copy is removed after the run (also after a timeout, once the container is removed, and when the copy itself fails part-way, read-only directories included). If CodeProof is interrupted, see [Interruption](#interruption).
- **A read-only tree** (a `0555` root, read-only directories) is copied faithfully: directory modes are applied after their contents are copied, and the `.git` mount point is created with owner write access restored afterwards.
- **Copying never follows a link** (Unix): directories and files are opened relative to their parent directory's descriptor with `O_NOFOLLOW`, so a directory swapped for a link while the copy runs cannot pull files from outside the tree into the copy; the copy fails instead. Set-id bits are not copied.
- **Cost.** Copying takes time and disk in proportion to the tree, build directories included (Linux shares extents where the filesystem supports reflinks). A large `target/` or `node_modules/` makes every isolated run slower; mutation testing copies once per run.
- **Where.** The copy is made under the system temporary directory (`TMPDIR` on Unix). With a VM-backed runtime (Docker Desktop, a Podman machine) that directory must be shared with the VM; set `TMPDIR` to a shared directory if it is not. A temporary directory *inside* the repository is refused with an error: the copy would sit in the tree it copies (along with other runs' copies and every other temporary file), and output directories created there would be copied instead of mounted. Set `TMPDIR` outside the repository.

## Interruption

A test command runs in its own process group (so a timeout can kill everything it started), which means a terminal's Ctrl-C never reaches it, and a container is not a child of CodeProof at all. Since 0.38 the `codeproof` binary handles **SIGINT and SIGTERM** (`src/interrupt.rs`): it kills the running command's process group (and so the `docker run` client), runs `<runtime> rm -f <container>`, removes the workspace copy (and, for `mutate`, the mutation sandbox), then re-raises the signal, so it exits with the usual status (130 for SIGINT, 143 for SIGTERM). A second signal during the cleanup exits at once. This applies to trusted-local runs and `mutate` as well, whose commands were left running before.

**SIGKILL cannot be handled.** What happens then:

- *Isolated mode:* the `docker run` client loses its stdin (held by CodeProof), the wrapper inside the container kills everything in it, and `--rm` removes the container, normally within a second (checked against Docker 29; the wrapper uses only `sh` builtins, so it does not depend on the image beyond `sh`). The workspace copy is left in the temporary directory (`codeproof-isolated-*`, mode `0700`); the original tree is untouched. Should a container survive anyway (a runtime that does not close stdin when its client dies, a client stopped rather than killed), it keeps running until its command exits, with only the copy and the read-only `.git` to work on; find it with `docker ps -a --filter name=codeproof- --filter label=org.codeproof.run`. Every isolated run starts by sweeping such leftovers: containers carrying this host's `org.codeproof.host` label (host name and PID namespace) and named `codeproof-<pid>-…`, whose process `<pid>` no longer exists, are removed with `rm -f`. Containers of live processes, of other hosts or PID namespaces, and containers without the label are never touched. The sweep runs once per CodeProof process and ignores failures.
- *Trusted-local mode and `mutate`:* the test command's process group keeps running until it exits on its own (it is not CodeProof's child any more), and `mutate`'s sandbox (`.tmp*` in the temporary directory) is left behind. The original tree is untouched (see the kill -9 test in `tests/v380_robustness_tests.rs`).
- *Windows:* CodeProof installs no handler; a local command dies with CodeProof's job object (see [WINDOWS.md](WINDOWS.md)).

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
