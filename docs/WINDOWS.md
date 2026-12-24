# CodeProof on Windows

Windows is a supported platform from 0.38. CI runs the full test suite,
the benches, self-verification and the proof check on `windows-latest`,
alongside Linux and macOS (`.github/workflows/ci.yml`, job `verify`).

## Same output on every platform

Reports, proof artifacts, SARIF, caches and every hash CodeProof computes
are byte-identical for the same tree on Linux, macOS and Windows:

- **Paths.** Every repository-relative path CodeProof writes (finding
  `file` fields, report and SARIF paths, cache keys, the inputs of the
  source-tree and input-tree digests) uses `/` separators. The conversion
  lives in one module, `src/paths.rs`.
- **Line endings.** The repository's `.gitattributes` sets `* -text`, so
  git checks every file out byte for byte, whatever `core.autocrlf` says.
  Projects you verify on Windows should do the same, or turn
  `core.autocrlf` off: with CRLF conversion, a Windows checkout has
  different bytes, so a different source-tree hash and proof, than a Linux
  checkout of the same commit.

## How test commands run

`test_command`, `coverage_command`, infrastructure probes and model-eval
runners are shell command lines. On Unix they run as `sh -c COMMAND`. On
Windows CodeProof runs them with:

1. `sh.exe -c COMMAND`, using the first `sh.exe` on `PATH`, or else
   `%ProgramFiles%\Git\bin\sh.exe`. Git for Windows installs this shell, so
   on most machines a `test_command` means exactly what it means on Linux
   and macOS (`cargo test && npm test`, `exit 3`, redirections, quoting).
2. Without that shell, `cmd.exe /d /s /c "COMMAND"`. Commands that are a
   single program invocation (`cargo test`, `npm test`, `pytest`) work the
   same; POSIX shell syntax does not.

Inside `sh`, a `\` is an escape character: write Windows paths in a command
with `/` (`C:/work/x`), which Git for Windows' tools accept.

The command's environment is cleared and rebuilt as on Unix (only
allow-listed, non-secret variables pass through). On Windows the system
variables programs need to start at all are added back: `SystemRoot`,
`windir`, `ComSpec`, `PATHEXT`, the profile, AppData and Program Files
directories, and the processor variables. None of them carries a secret.

The command runs in a Windows job object, the counterpart of the Unix
process group: when the command exits or times out, the job is terminated,
which kills every process the command started, including background ones.
A process started in the moment between the command's own start and its
assignment to the job is not in the job; in practice a shell has not yet
started anything by then.

Interrupting CodeProof (Ctrl-C, or the process being ended) kills the job
too: the job is set to kill its processes when its last handle closes, and
Windows closes CodeProof's handle when CodeProof exits, however it exits.
On Unix the same cleanup needs a signal handler (SIGINT, SIGTERM; see
[ISOLATED_EXECUTION.md](ISOLATED_EXECUTION.md#interruption)); on Windows
CodeProof installs none, so an isolated run's workspace copy is left in the
temporary directory when CodeProof is interrupted (its container ends with
its client, as on Unix).

Brokered execution sends `["sh", "-c", COMMAND]` to the broker, whose
sandbox supplies the shell; isolated execution runs `sh -c` inside the
Linux container. Neither depends on the host shell.

## Paths

`src/paths.rs` holds the platform logic, written as string functions so it
is unit-tested on every platform:

- **Verbatim paths.** `std::fs::canonicalize` returns `\\?\C:\...` on
  Windows. CodeProof strips the prefix whenever the path means the same
  without it (`paths::canonicalize`, `paths::strip_verbatim`), so canonical
  paths compare equal to ordinary ones, never leak into output, and can be
  given to programs (`git`, `cmd`) that do not accept verbatim paths.
- **Inside the root.** "Does this path stay inside the repository" checks
  (MCP file access, SQLite contract databases, mutant writes, symlink
  copies) compare canonical paths component by component, ignoring case on
  Windows. A different drive, a UNC share, a drive-relative path (`C:x`) or
  a `..` component is never inside. User-supplied relative paths in pack
  manifests are judged the same on every platform (`C:x` is refused on
  Linux too).
- **Reserved device names.** Git can hold files named `con.py`, `aux.rs`,
  `nul.txt`, `COM1`, `LPT3.log` and so on (any case, any extension).
  Opening one by name on Windows opens the device (reading `CON` waits on
  the console). CodeProof never opens them on Windows: the scanner and the
  mutation sandbox skip them like any unreadable file, and the input-tree
  digest hashes them as empty. Elsewhere they are ordinary files. Note that
  Git for Windows itself refuses to check such paths out.
- **Case.** Repository-relative paths are case-sensitive on every
  platform, as git's are. On a case-insensitive filesystem (the Windows
  and macOS default) only one of `src/A.rs` and `src/a.rs` can exist: it is
  scanned once, under its on-disk name. When git lists both, the input-tree
  digest keeps the spelling found on disk (or, if neither is, the first in
  byte order), so the one file is not hashed twice. Such a tree cannot hash
  the same on Linux, where both files exist. `[protect]` is the exception:
  there, a path that differs only in case, or in how an accented letter is
  written, is the protected one, on every platform.

## Known limitations

- **Symbolic links.** Creating one needs Developer Mode or an
  administrator. The mutation sandbox does not recreate symlinks on Windows
  (on Unix it recreates those that stay inside the project); a test that
  needs one to exist in the sandbox fails there. Git for Windows checks
  symlinks out as plain files unless `core.symlinks` is on, which changes
  the input-tree digest relative to Linux.
- **Stale audit-log locks.** On Unix a lock left by a writer that has died
  is taken over; on Windows it is never taken over automatically and must
  be removed by hand.
- **Isolated execution** needs a Linux container runtime (Docker Desktop
  with Linux containers). The workspace copy is made by path on Windows:
  every directory is checked not to be a link when it is reached, but one
  swapped for a link while the copy runs could still be read through (on
  Unix the copy walks directory handles opened without following links,
  which closes that window). Files read back from the copy (coverage,
  results) are checked component by component not to be links.
- **Tests.** A few tests are Unix-only because the feature they check is:
  POSIX permission bits, FIFOs, `setsid`, the PID namespace, `ulimit -v`,
  `#!/bin/sh` scripts run as executables, and uid/gid mapping. Each says
  why next to its `#[cfg(unix)]`.
- **Paths longer than 260 characters** need `core.longpaths` in git and
  long-path support enabled in Windows.
