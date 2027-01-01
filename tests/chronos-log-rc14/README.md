# Differential harness for the repaired decision log (Chronos)

Chronos, a deterministic simulation laboratory, tested how CodeProof's processes share one decision log at 1.0.0-rc.5
(`tests/chronos-log/`). CodeProof then repaired what was found. This harness does the same kind of test on the repaired
log, at 1.0.0-rc.14: it kills and pauses **real `codeproof` processes**, changes their clocks, has the disk report errors,
and writes down what happened as `chronos-observation/1` files. `chronos compare` then sets them beside what Chronos
predicted. The harness does not know the predictions and never says whether a result is good.

It changes nothing in `src/` and is no part of CodeProof's own tests. It needs Linux, gcc, strace and Python 3.

```sh
tests/chronos-log-rc14/build.sh BUILD                    # the pinned commit, and the library that places the faults
tests/chronos-log-rc14/check_harness.py BUILD OUT        # does every fault strike where it should?
tests/chronos-log-rc14/harness.py BUILD OUT --runs 3     # every known scenario in scenarios/
```

**Pin:** `8cf309c6cac0bf36a20a95d7cdd84220ee82aae3` (1.0.0-rc.14). It is for research only and accepts nothing.

The harness of rc.5 stays as it is. Its files name its revision, and it recognises another order of system calls.

## What it does

A scenario names commands, the writer that runs each one, and faults. Every command is a process of its own; a writer's
commands run one after the other. One tick is 10 ms, for start times, pauses, clocks and the lock wait. A step of
CodeProof takes as long as it takes.

| Part | Role |
|---|---|
| `steps.c` | Loaded into each process with `LD_PRELOAD`. It recognises the steps CodeProof takes on the log and its lock by their system calls, writes each one down, and strikes at the step a fault names: a real `SIGKILL`, a sleep, a half write followed by `SIGKILL`, or an error of the disk (half written and `ENOSPC`, or `EIO`). It also shifts the clock. It changes no other result. |
| `strace` | Watches every command that a fault can strike, from outside. The harness reads the steps from its record a second time, without `steps.c`. |
| `harness.py` | Runs the commands, puts all events in one order, and works out the checks. Whether a log verifies is always asked of the real `codeproof audit verify-log`. |
| `check_harness.py` | Checks the harness itself (below). |

## What it checks

`l1` a reported append stays in the log, once; `l2` one holder of the lock at a time; `l3` a log that verified still does;
`l5` nothing relies on a revoked key; `l6` a gate that cannot log never exits 0 or 3; `l7` and `l7b` no older policy serial
after a newer one; `l8` a command that exits 2 leaves nothing, or says so; `l9` a killed writer's lock file stops nobody;
`l10` a decision file is there only if the decision is logged. These are what CodeProof's documents promise at the pin.
`l11`, that half an entry of a killed writer stops nobody, is **not** promised: the documents say that it does stop
everybody.

## When a run counts

A run is `success` only if all of this holds. Otherwise it is `inconclusive`, says why, and every check in it is
`not_observable`.

- Every fault struck, at the step it names, and strace saw the same steps and the same end.
- A pause was as long as asked, and a half write really was cut.
- The steps come in an order that CodeProof's source allows.
- Some order of all events explains every result, and gives exactly the bytes that are in the log.
- Each entry carries the time of its writer's clock and the key and policy layer the scenario gives it.
- A gate's decision file is there exactly if a step put it there.
- Every refusal has a reason the harness knows, and no command was busy for more than a second (100 ticks).

`check_harness.py` places a kill, a pause and, where the disk has a part, an error at every step of a single command. Then
it makes faults strike elsewhere than the events say, and changes the records of an honest run; each time the run must
become inconclusive. It also tries each check on made-up events that break it and on some that do not, and runs two
commands without `steps.c` and strace to see that the results are the same.

Chronos also ran it on copies of this source from which one repair at a time had been taken out. The check named for that
repair failed each time. Those copies are not in this repository.

## Scenarios

The 82 files in `scenarios/` are copies from Chronos. Each one's description says what was known.

**Six are known**, from trials by hand: `control-two-appends`, `empty-lock`, `half-entry`, `killed-before-newline`,
`nameless-dead`, `nameless-dead-refused`. They test this harness, not the model. Only these run without `--untried`.

**The other 76 wait for the campaign.** They run only with `--untried`, and only after Chronos has committed the
campaign's file with its predictions. 31 of the 82 are those of rc.5; the others are about what the repairs added:
the system's lock on the file, the five seconds for a file that names nobody, taking back an entry when the disk fails,
waiting for a clock that is behind, and the decision that is prepared first and put in its place last.

Whether any of this is a defect is for CodeProof's maintainer to decide.

## What it keeps

Each observation names the binary by its SHA-256 (`binary_sha256`), and the source it was built from by the SHA-256 of
`git archive --format=tar` of the pin (`archive_sha256`), because no release archive was used.

`OUT/observations/SCENARIO/run-N.json` is the observation. `OUT/raw/SCENARIO/run-N/` keeps the log, each command's
output, events and strace record, the records and policies, and the public keys. The private keys are made for one run
and deleted at its end.

## Limits

- Linux x86-64 on one host and one local file system. Nothing here shows what a network file system or a power loss does.
- An error of the disk is made up by `steps.c`. What a failing disk leaves behind may differ.
- A pause is a sleep inside the process. A suspended machine would look the same to other processes.
- `steps.c` recognises the system calls of this pinned binary. Another version needs `check_harness.py` run again.
- strace and `steps.c` make a command slower, by milliseconds.
