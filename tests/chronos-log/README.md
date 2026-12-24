# Differential harness for the decision log (Chronos)

Chronos, a deterministic simulation laboratory, models how CodeProof's processes share one decision log (`--log`,
`audit append`) and predicts what happens when one of them is killed, paused, or has its clock changed. This harness
does the same to **real `codeproof` processes** and writes down what happened, as `chronos-observation/1` files.
`chronos compare` then sets the two side by side. The harness does not know the predictions and never says whether a
result is good.

It changes nothing in `src/` and is no part of CodeProof's own tests. It needs Linux, gcc, strace and Python 3.

```sh
tests/chronos-log/build.sh BUILD                    # the pinned commit, and the library that places the faults
tests/chronos-log/check_harness.py BUILD OUT        # does every fault strike where it should?
tests/chronos-log/harness.py BUILD OUT --runs 3     # every known scenario in scenarios/
```

**Pin:** `17f32201b9972f4e4c2ec7331f5786f0f3831b12` (1.0.0-rc.5). It is for research only and accepts nothing. rc.6 has
the same `src/accept/translog.rs`.

## What it does

A scenario names commands, the writer that runs each one, and faults. Every command is a process of its own; a writer's
commands run one after the other. One tick is 10 ms, for start times, pauses, clocks and the lock wait. A step of
CodeProof takes as long as it takes.

| Part | Role |
|---|---|
| `steps.c` | Loaded into each process with `LD_PRELOAD`. It recognises the steps CodeProof takes on the log and its lock by their system calls, writes each one down, and strikes at the step a fault names: a real `SIGKILL`, a sleep, or a half write followed by `SIGKILL`. It also shifts the clock. It changes no other result. |
| `strace` | Watches every command that a fault can strike, from outside. The harness reads the steps from its record a second time, without `steps.c`. |
| `harness.py` | Runs the commands, puts all events in one order, and works out the checks `l1` to `l7b`. Whether a log verifies is always asked of the real `codeproof audit verify-log`. |
| `check_harness.py` | Checks the harness itself (below). |

## When a run counts

A run is `success` only if all of this holds. Otherwise it is `inconclusive`, says why, and every check in it is
`not_observable`.

- Every kill and pause struck, at the step it names, and strace saw the same steps and the same end.
- A pause was as long as asked, and a half write really was cut.
- The steps come in an order that CodeProof's source allows.
- Some order of all events explains every result, and gives exactly the bytes that are in the log.
- Each entry carries the time of its writer's clock and the key and policy layer the scenario gives it.
- Every refusal has a reason the harness knows, and no command was busy for more than a second (100 ticks).

`check_harness.py` places a kill and a pause at every step of a single command. Then it makes faults strike elsewhere
than the events say, and changes the records of an honest run; each time the run must become inconclusive. It also tries
each check on made-up events that break it and on some that do not, and runs two commands without `steps.c` and strace
to see that the results are the same.

## Scenarios

The 33 files in `scenarios/` are copies from Chronos. Each one's description says what was known.

**Ten are known.** A trial by hand showed the result before the model was written, so they test this harness, not the
model. Only these run without `--untried`.

| Scenario | Trial | What was seen by hand at the pin |
|---|---|---|
| `clock-back`, `gate-after-clock-back` | T1 | After the clock was set back, an append succeeds and the log no longer verifies. |
| `killed-before-newline` | T2 | A writer killed between its entry and the newline: the next append succeeds and joins the same line. |
| `half-entry` | T3 | A writer killed halfway through its entry: later commands refuse the log. |
| `two-takeovers` | T4 | Two writers take over one dead lock, and one removes the other's live lock. |
| `empty-lock`, `unreadable-lock`, `gate-cannot-lock` | T5 | A lock without a readable holder is never taken over. |
| `control-two-appends`, `control-same-delays` | controls | Nothing goes wrong. |

**The other 23 wait for the campaign.** No trial has shown their result, or only a part of it. They run only with
`--untried`, and only after Chronos has committed the campaign's file with its predictions.

| Scenarios | What they try |
|---|---|
| `killed-before-*` (10, without `-newline`) | A writer killed at each other step. |
| `takeover-after-newline`, `takeovers-on-one-line`, `control-takeover` | One and two takeovers of a dead lock at other moments. |
| `revoked-*`, `floors-*` | Revoked keys and policy serials, with one writer or two at once. |
| `gate-joins-line`, `clock-corrected` | T2 with a gate as the next writer; a clock that ran ahead and is corrected. |
| `no-delay-*` | Writers that start together, without any pause. |

Whether any of this is a defect is for CodeProof's maintainer to decide.

## What it keeps

Each observation names the binary by its SHA-256 (`binary_sha256`), and the source it was built from by the SHA-256 of
`git archive --format=tar` of the pin (`archive_sha256`), because no release archive was used.

`OUT/observations/SCENARIO/run-N.json` is the observation. `OUT/raw/SCENARIO/run-N/` keeps the log, each command's
output, events and strace record, the records and policies, and the public keys. The private keys are made for one run
and deleted at its end.

## Limits

- Linux x86-64 on one host and one local file system. Nothing here shows what a network file system or a power loss does.
- A pause is a sleep inside the process. A suspended machine would look the same to other processes.
- `steps.c` recognises the system calls of this pinned binary. Another version needs `check_harness.py` run again.
- strace and `steps.c` make a command slower, by milliseconds.
