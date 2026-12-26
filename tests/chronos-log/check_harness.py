#!/usr/bin/env python3
"""Checks the harness itself: every fault strikes at the step it names, and one that does not is noticed.

  check_harness.py BUILD OUT

It places a kill or a pause at each step of a single command, with no command after it, and looks only at where the
fault struck. What CodeProof makes of such a log is for the campaign, so this prints nothing about it. Then it breaks
the harness on purpose, and each time the run must end as inconclusive.
"""

import argparse
import concurrent.futures
import json
import os
import signal
import sys

import harness

GATE = {"gate": {"verdict": "accept"}}
APPEND = {"append": {"kind": "policy"}}


def scenario(directory, name, workload, faults, lock_wait=2000):
    """Writes a scenario file of one fault or a few."""
    path = os.path.join(directory, name + ".json")
    with open(path, "w") as f:
        json.dump({"schema": "chronos-scenario/1", "model": harness.MODEL, "name": name, "description": "Harness check.",
                   "horizon": 4000, "conditions": {"loss": 0}, "cluster": {"lock_wait": lock_wait},
                   "workload": workload, "faults": faults}, f, indent=2)
    return path


def placements():
    """(name, commands, faults, the command that is struck) for every place a fault can have."""
    dead = {"at": 0, "kind": "kill", "node": "n1", "after": "write-lock"}
    for step in harness.STEPS:
        # These steps need a dead writer's lock.
        waits = step in ("read-holder", "reread-holder", "take-over")
        commands = [{"at": 0, "node": "n1", **APPEND}, {"at": 50, "node": "n2", **GATE}] if waits else [{"at": 0, "node": "n1", **GATE}]
        node, struck, extra = ("n2", 2, [dead]) if waits else ("n1", 1, [])
        whens = [("kill", "before"), ("pause", "before")]
        if step in ("write-lock", "write-entry"):
            whens.append(("kill", "during"))
        if step not in ("write-decision", "exit"):
            whens.append(("kill", "after"))
        for kind, when in whens:
            fault = {"at": 0, "kind": kind, "node": node, when: step, **({"ticks": 50} if kind == "pause" else {})}
            yield f"{kind}-{when}-{step}", commands, extra + [fault], struck


class Written:
    """Stands in for a Bench: the log's state is given, not asked of CodeProof."""

    key_ids = {"k1": "id1", "k2": "id2"}

    def __init__(self, state="valid"):
        self.answer = state

    def state(self, data):
        return "none" if data is None else self.answer


def judged(commands, moves, outputs={}, state="valid"):
    """The checks on events that were made up here. `moves` are (command, step); `kill` ends a command."""
    parsed = {i + 1: harness.Command(i + 1, {"at": 0, "node": "n1", **c}) for i, c in enumerate(commands)}
    processes = {n: harness.Process(c) for n, c in parsed.items()}
    fault = harness.Fault(1, {"at": 0, "kind": "kill", "node": "n1", "before": "exit"})
    order = []
    for n, step in moves:
        c, process = parsed[n], processes[n]
        process.code, process.output = outputs.get(n, (0, ""))
        if step == "kill":
            order.append((("struck", 0, 0, 1, 0, b""), process))
            continue
        data = b"\n" if step == "write-newline" else b""
        if step in ("write-entry", "write-half"):
            record, key = {}, Written.key_ids.get(c.key)
            if c.layer:
                record["policy"] = {"layers": [{"name": c.layer, "key_id": key, "serial": c.serial}]}
            elif c.kind == "revocation":
                record["revoked_key_ids"] = [key]
            elif key:
                record["key_id"] = key
            data = json.dumps({"seq": 0, "record": json.dumps(record)}).encode()
            data = data[: len(data) // 2] if step == "write-half" else data
        order.append((("step", 0, 0, "write-entry" if step == "write-half" else step, 0, data), process))
    checks = harness.Checks(Written(state), argparse.Namespace(faults=[fault]), list(processes.values()), order)
    return {c.split("-")[0]: checks.status(c) for c in harness.CHECKS}, checks


def made_up(check):
    """Each check fails on a run made to break it, and passes on its neighbour that does not."""
    def whole(n, *, read=True):
        start = [(n, "create-lock"), (n, "write-lock")] + ([(n, "read-log")] if read else [])
        return start + [(n, s) for s in ("write-entry", "write-newline", "sync", "reread-lock", "remove-lock", "exit")]

    def gate(serial, key="k1"):
        return {"gate": {"verdict": "accept", "layer": "org", "serial": serial, "key": key}}

    revoke, relies = {"append": {"kind": "revocation", "key": "k1"}}, {"append": {"kind": "approval", "key": "k1"}}
    other = {"append": {"kind": "approval", "key": "k2"}}
    left = [(1, "create-lock"), (1, "write-lock"), (1, "kill")]
    torn = left[:2] + [(1, "read-log"), (1, "write-half"), (1, "kill")]
    late = [(1, "create-lock"), (2, "take-over"), (2, "create-lock"), (2, "exit"), (1, "exit")]
    refused, turned = [(2, "create-lock"), (2, "exit")], [(2, "gate-read"), (2, "exit")]
    cases = (
        ("l1-lost", "l1", "fail", [APPEND, APPEND], whole(1)[:4] + [(1, "exit")] + whole(2), {}, "valid"),
        ("l1-kept", "l1", "pass", [APPEND, APPEND], whole(1) + whole(2), {}, "valid"),
        ("l2-two-holders", "l2", "fail", [APPEND, APPEND], late, {}, "valid"),
        ("l2-one-holder", "l2", "pass", [APPEND, APPEND], whole(1) + whole(2), {}, "valid"),
        ("l3-broken", "l3", "fail", [APPEND], whole(1), {}, "INVALID"),
        ("l3-kept", "l3", "pass", [APPEND], whole(1), {}, "valid"),
        ("l4-lock-left", "l4", "fail", [APPEND, APPEND], left + [(2, "exit")], {2: (2, "is locked by another writer")}, "valid"),
        ("l4-half-left", "l4", "fail", [APPEND, APPEND], torn + [(2, "exit")], {2: (2, "not a log entry")}, "valid"),
        ("l4-goes-on", "l4", "pass", [APPEND, APPEND], left + [(2, "take-over")] + whole(2), {}, "valid"),
        ("l5-relies", "l5", "fail", [revoke, relies], whole(1) + whole(2), {}, "valid"),
        ("l5-other-key", "l5", "pass", [revoke, other], whole(1) + whole(2), {}, "valid"),
        ("l5-refused", "l5", "pass", [revoke, relies], whole(1) + refused, {2: (2, "refusing to log a record that relies on key")}, "valid"),
        ("l5-before", "l5", "not_exercised", [relies, revoke], whole(1) + whole(2), {}, "valid"),
        ("l6-unlogged", "l6", "fail", [GATE], [(1, "exit")], {}, "valid"),
        ("l6-logged", "l6", "pass", [GATE], whole(1), {}, "valid"),
        ("l7-older", "l7", "fail", [gate(5), gate(4)], whole(1) + [(2, "gate-read")] + whole(2), {}, "valid"),
        ("l7-newer", "l7", "pass", [gate(4), gate(5)], whole(1) + [(2, "gate-read")] + whole(2), {}, "valid"),
        ("l7-refused", "l7", "pass", [gate(5), gate(4)], whole(1) + turned, {2: (2, "refusing a rolled-back layer")}, "valid"),
        ("l7-other-key", "l7", "not_exercised", [gate(5), gate(4, "k2")], whole(1) + [(2, "gate-read")] + whole(2), {}, "valid"),
        ("l7-read-first", "l7", "not_exercised", [gate(5), gate(4)], [(2, "gate-read")] + whole(1) + whole(2), {}, "valid"),
        ("l7b-read-first", "l7b", "fail", [gate(5), gate(4)], [(2, "gate-read")] + whole(1) + whole(2), {}, "valid"),
        ("l7b-newer", "l7b", "pass", [gate(4), gate(5)], whole(1) + [(2, "gate-read")] + whole(2), {}, "valid"),
    )
    for name, which, expected, commands, moves, outputs, state in cases:
        found, checks = judged(commands, moves, outputs, state)
        check(f"made-up-{name}", found[which] == expected and not checks.unknown, f"{which} {found[which]} {checks.unknown or ''}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build")
    parser.add_argument("out")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    build = harness.load_build(args.build)
    os.makedirs(args.out)
    checked, failures = [], []

    def check(name, good, found):
        # One write, so that two threads never share a line.
        print(f"{'ok  ' if good else 'FAIL'} {name}: {found}\n", end="", flush=True)
        checked.append(name)
        if not good:
            failures.append(name)

    def placed(case):
        name, commands, faults, struck = case
        run = harness.run_once(build, scenario(args.out, name, commands, faults), os.path.join(args.out, name))
        s, processes, _, troubles, _ = run
        fault, process = s.faults[-1], processes[struck]
        steps = [e[3] for e in process.events if e[0] == "step"]
        at = next((i for i, e in enumerate(process.events) if e[0] == "struck"), None)
        before = [e[3] for e in process.events[:at] if e[0] == "step"]
        right = (before.count(fault.step) == 0 if fault.when == "before" else before[-1:] == [fault.step])
        if fault.kind == "pause":
            right = right and process.code == 0 and fault.step in steps
        else:
            right = right and process.code == -signal.SIGKILL and steps == before
        check(name, right and not troubles, "; ".join(troubles) or f"struck after {before[-1] if before else 'the start'}")

    def noticed(name, lie, commands, faults, expected):
        """The fault lands elsewhere than steps.c says. The run must be inconclusive, and for that reason."""
        path = scenario(args.out, name, commands, faults)
        troubles = harness.run_once(build, path, os.path.join(args.out, name), lie)[3]
        check(name, any(expected in t for t in troubles), "; ".join(troubles) or "NOTHING NOTICED")

    one = [{"at": 0, "node": "n1", **APPEND}]
    cases = [lambda case=case: placed(case) for case in placements()]
    for step in ("create-lock", "write-lock", "write-entry", "write-newline", "sync", "remove-lock"):
        kill = [{"at": 0, "kind": "kill", "node": "n1", "before": step}]
        cases.append(lambda step=step, kill=kill: noticed(f"noticed-late-kill-{step}", "late-kill", one, kill, "strace saw"))
    pause = [{"at": 0, "kind": "pause", "node": "n1", "before": "write-entry", "ticks": 50}]
    cases.append(lambda: noticed("noticed-short-pause", "short-pause", one, pause, "s before write-entry, not"))
    never = [{"at": 0, "kind": "kill", "node": "n1", "before": "take-over"}]
    cases.append(lambda: noticed("noticed-no-strike", None, one, never, "struck nothing"))
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for done in [pool.submit(c) for c in cases]:
            done.result()

    made_up(check)

    # Read, not run: a scenario this harness cannot follow must not turn up in the middle of a campaign.
    read = [harness.Scenario(path) for path in harness.all_scenarios()]
    named = all(s.file == s.name + ".json" for s in read)
    check("scenarios-read", named and read, f"{len(read)} scenarios, {sum(s.known for s in read)} known; none was run here")

    # A key, a policy layer and a revocation: CodeProof must log what the scenario says, or the run is inconclusive.
    layered = {"at": 0, "node": "n1", "gate": {"verdict": "accept", "layer": "org", "serial": 3, "key": "k1"}}
    signed = {"at": 0, "node": "n1", "gate": {"verdict": "accept", "key": "k1"}}
    for name, command in (("layer", layered), ("key", signed),
                          ("approval", {"at": 0, "node": "n1", "append": {"kind": "approval", "key": "k1"}}),
                          ("revocation", {"at": 0, "node": "n1", "append": {"kind": "revocation", "key": "k1"}})):
        path = scenario(args.out, f"fixture-{name}", [command], [])
        _, _, _, troubles, seen = harness.run_once(build, path, os.path.join(args.out, f"fixture-{name}"))
        check(f"fixture-{name}", not troubles and seen == "1:0 log:valid 0", "; ".join(troubles) or seen)

    # Records changed after an honest run: each must be noticed too.
    path = scenario(args.out, "honest", [{"at": 0, "node": "n1", **APPEND}, {"at": 50, "node": "n1", **GATE}], [])
    s, processes, _, troubles, seen = harness.run_once(build, path, os.path.join(args.out, "honest"))
    check("honest", not troubles and seen == "1:0 2:0 log:valid 0,1", "; ".join(troubles) or seen)
    bench = object.__new__(harness.Bench)
    bench.dir = os.path.join(args.out, "honest")
    with open(os.path.join(bench.dir, "log.jsonl"), "rb") as f:
        final = f.read()

    def doubts(change, final=final):
        kept = processes[1].events, processes[1].code
        change(processes[1])
        order = harness.in_order(list(processes.values()), final)
        found = harness.doubts(s, bench, list(processes.values()), final, order)
        processes[1].events, processes[1].code = kept
        return found

    def without(step):
        return lambda p: setattr(p, "events", [e for e in p.events if e[3] != step])

    for name, found in (("newline-event-lost", doubts(without("write-newline"))), ("last-step-lost", doubts(without("exit"))),
                        ("killed-unseen", doubts(lambda p: setattr(p, "code", -signal.SIGKILL))),
                        ("log-changed", doubts(lambda p: None, final.replace(b"decision", b"decisiom", 1)))):
        check(f"noticed-{name}", bool(found), "; ".join(found) or "NOTHING NOTICED")

    # The same two commands without steps.c and strace: the harness changes no result.
    plain = harness.Bench(build, os.path.join(args.out, "plain"))
    plain.setup(s.commands)
    codes = [plain.tool(*plain.line(c))[0] for c in s.commands]
    with open(plain.log, "rb") as f:
        entries = [json.loads(line)["seq"] for line in f]
    with open(plain.log, "rb") as f:
        state = plain.state(f.read())
    check("plain", (codes, entries, state) == ([0, 0], [0, 1], "valid"), f"{codes} {entries} {state}")
    # A gate accepts the fixture without a log, so a gate that fails in a scenario fails because of the log.
    line = plain.line(s.commands[1])
    code = plain.tool(*line[: line.index("--log")])[0]
    check("gate-without-log", code == 0, f"exits {code}")
    print(f"{len(checked)} checks, {len(failures)} failed" if failures else f"{len(checked)} checks: every fault struck where it was named, and every wrong one was noticed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
