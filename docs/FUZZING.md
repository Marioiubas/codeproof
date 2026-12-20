# Fuzzing

CodeProof reads hostile input: source files from repositories it does not
trust, configuration and policy files, evidence reports, signed records,
and requests from the network, an editor or an agent. From v0.38 every
parser of that input is fuzzed continuously with
[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) (libFuzzer). A
panic, a stack overflow, a hang or unbounded memory on any input is a
bug.

This is 1.0 readiness criterion 5 (robustness): every fuzz target must
have run green for 30 days before 1.0. **The 30-day clock starts at the
0.38.0 release**, counted in consecutive green runs of the nightly job
described below; a crash restarts it once the fix lands.

## Targets

Each target in `fuzz/fuzz_targets/<name>.rs` is one line that calls
`codeproof::fuzzing::run_<name>(data)`. The functions live in
`src/fuzzing.rs` (a hidden module, not a supported API), so the fuzzers and
the stable regression replay run exactly the same code.

| Target | What it reads | Production entry point |
|---|---|---|
| `frontend` | A source file in any supported language: the first byte picks the language (Rust, Python, JavaScript, TypeScript, TSX, Go, Java, Kotlin, C#, Ruby), the second the file path (production or one of the test-file conventions) | `analyzer::analyze_repo_with` on a temporary project (the analysis stack, the package index and every analyzer), then `metrics::compute_quality_metrics`, `mutation::operators::generate_mutants` and `discover::discover_requirements` |
| `config` | `codeproof.toml` | `CodeProofConfig::from_toml_str` (the parsing half of `CodeProofConfig::load`), then the framework packs and exclusion globs it names |
| `policy` | A release policy, or up to three layers (organisation, team, repository) separated by NUL bytes | `Policy::parse`, `policy_layers::merge_all`/`loosenings`, then `gate::decide` against a sample report |
| `approval` | A protected-path approval (v1 or v2) | `serde_json` into `gate::Approval`, then `gate::decide` with it against a change to a protected path |
| `decision` | A gate decision record | `serde_json` into `gate::Decision`, `Decision::verify`, `gate::render_decision` |
| `report` | An evidence report (acceptance or verification) | `evidence::report_from_str` (the parsing half of `load_report_checked`), `gate::decide`; a verification report is also rendered as terminal text, Markdown, SARIF and HTML |
| `pack` | A framework pack (`packs/*.toml`, `[[framework_pack]]`), a policy-pack manifest or a pack bundle | `toml` into `packs::FrameworkPack` with `packs::vocabulary`/`project_markers`; `pack::Manifest::validate`; `pack::load_bundle_bytes` |
| `translog` | Transparency-log lines, then (after a NUL byte) a checkpoint | `translog::parse` (the parsing half of `translog::read`), `translog::verify_parsed` (of `verify_with`) with and without the checkpoint and witnesses, revocations, layer serials, SIEM export |
| `http` | Bytes from a client connection | `api_http::read_request_from` (the request reader, over any `Read`), `authenticate`, `route_label`, and for `POST /v1` the body parser and path confinement |
| `lsp` | Bytes on the language server's stdin | `lsp::read_frame` and `lsp::read_message` until end of input, `uri_to_path`/`path_to_uri` on document URIs |
| `mcp` | Lines on the MCP server's stdin | `mcp::serve_lines` (the loop of `serve_stdio_with_config`, over any `BufRead`) |

What the targets deliberately do not do:

- **No process, no socket, no write outside a fresh temporary directory.**
  `frontend` writes its one file into a `tempfile` directory and `http`
  confines paths to an empty one; both are removed after each input.
- **No signature is verified.** Verification runs `openssl`; every key path
  the targets pass does not exist, so a check fails reading it, before any
  process could start. The signature-checking branches are covered by the
  integration tests instead.
- **MCP tools never reach a project.** The server's allowed root does not
  exist, so every `tools/call` is parsed, validated and dispatched, and
  fails resolving its path. The analysis it would run is the `frontend`
  target's.
- **The LSP server is not driven.** A client's `rootUri` would make it scan
  any directory on the machine; the framing is what reads untrusted bytes.

## Running locally

```bash
rustup toolchain install nightly-2026-12-01 --profile minimal
cargo install cargo-fuzz --locked --version 0.13.2

# Build every target
cargo +nightly-2026-12-01 fuzz build

# Run one target for 5 minutes. New inputs go to the first directory;
# the committed seeds in fuzz/corpus/<target> stay unchanged.
mkdir -p /tmp/corpus-policy
cargo +nightly-2026-12-01 fuzz run policy /tmp/corpus-policy fuzz/corpus/policy -- \
  -max_total_time=300 -timeout=10 -rss_limit_mb=4096

# The front ends: without AddressSanitizer, which makes each of the
# analysis threads (256 MB stacks) ten times slower and checks only
# unsafe Rust anyway (tree-sitter's C is not instrumented), and with a
# 30 s timeout: up to five analysis stages parse the file, and each parse
# may spend its 3 s budget on input a grammar cannot recover from.
mkdir -p /tmp/corpus-frontend
cargo +nightly-2026-12-01 fuzz run -s none frontend /tmp/corpus-frontend fuzz/corpus/frontend -- \
  -max_total_time=300 -timeout=30 -rss_limit_mb=4096

# Replay one input
cargo +nightly-2026-12-01 fuzz run policy fuzz/artifacts/policy/crash-<hash>
```

Do not give `cargo fuzz run` a single corpus directory you want to keep
as it is: libFuzzer writes every new input into the first one.

## When a fuzzer finds a crash

libFuzzer stops, prints the panic or signal, and writes the input to
`fuzz/artifacts/<target>/` (`crash-*`, `timeout-*` or `oom-*`; CI uploads
it as the `fuzz-crash-<target>` artifact). Then:

1. **Save it as a regression first.** Copy the input to
   `fuzz/regressions/<target>/<short-name>` (minimise it first with
   `cargo fuzz tmin <target> <input>` if it is large).
2. **See the replay fail.** `cargo test --release --test
   v380_fuzz_regressions_tests` replays every file under
   `fuzz/regressions/` on stable Rust, through the same
   `codeproof::fuzzing::run_<target>` function. Each input runs in a child
   process, on an 8 MB stack (as libFuzzer's main thread), whose panic hook
   aborts as libFuzzer's does: a panic counts even where CodeProof catches
   it and reports an error (the analyzer contains a panic to the file that
   caused it, the package index drops what panicked), and a stack overflow
   fails that input rather than the whole test binary. An input that takes
   more than 60 s fails too. The new file must make this test fail before
   the fix.
3. **Fix the cause** in the parser or loader, not in the fuzz target, and
   see the replay pass. The input stays in `fuzz/regressions/` for good.

The same test also replays the seed corpora in `fuzz/corpus/`, checks that
every target has a libFuzzer binary, a `[[bin]]` in `fuzz/Cargo.toml` and
seeds, and that the front-end target reaches every language compiled
into the build.

An input whose fix belongs to work in progress elsewhere (for example a
syntax tree deep enough to overflow a recursive walker before the
iterative walkers of 0.38 land) waits in `fuzz/pending/<target>/`, which
the replay does not read, with a note in `fuzz/pending/README.md` saying
what it triggers. It moves to `fuzz/regressions/<target>/` in the change
that fixes it, so the replay test keeps it fixed from then on.

## In CI

- **Every push and pull request** (`.github/workflows/ci.yml`, job
  `fuzz`): one job per target runs it for 60 s from the committed seeds
  (`-max_total_time=60 -timeout=10 -rss_limit_mb=4096`; the front ends
  without AddressSanitizer and with `-timeout=30`, as above). A crash, a
  hang or an out-of-memory fails the job and uploads the input.
- **Nightly** (`.github/workflows/fuzz-nightly.yml`, 01:41 UTC, and on
  demand): every target runs for 30 minutes, the front ends for 90
  (six and a half hours of fuzzing a night). Each starts from the seeds plus
  the corpus the previous nights grew, restored from the Actions cache;
  afterwards the corpus is minimised (`cargo fuzz cmin`) and cached again,
  so coverage accumulates across nights. Crashes fail the job and are
  uploaded as in the PR job.

Both use a dated nightly toolchain (`nightly-2026-12-01`, which
`-Zsanitizer` and libFuzzer need) and an exact cargo-fuzz version, with
every action pinned by commit, as in the rest of the workflows. Moving
the toolchain or cargo-fuzz is a deliberate change to both files and this
page.

`fuzz/` is its own Cargo workspace and is excluded from the published
crate: it does not affect `cargo build`, `cargo test`, `cargo clippy` or
`cargo package` of CodeProof.
