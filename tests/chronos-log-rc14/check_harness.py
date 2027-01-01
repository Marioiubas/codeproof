#!/usr/bin/env python3
"""Checks the harness itself: every fault strikes at the step it names, and one that does not is noticed.

  check_harness.py BUILD OUT

It places a kill, a pause or an error of the disk at each step of a single command, with no command after it, and looks
only at where the fault struck. What CodeProof makes of it is for the campaign, so this prints nothing about it. Then it
breaks the harness on purpose, and each time the run must end as inconclusive.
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
        node, struck, extra, commands = "n1", 1, [], [{"at": 0, "node": "n1", **GATE}]
        if step in ("open-lock", "take-over"):
            # These steps need a dead writer's lock.
            node, struck, extra = "n2", 2, [dead]
            commands = [{"at": 0, "node": "n1", **APPEND}, {"at": 50, "node": "n2", **GATE}]
        elif step == "take-back":
            extra = [{"at": 0, "kind": "fail", "node": "n1", "step": "write-entry"}]
        elif step == "verify-read":
            node, struck = "n2", 2
            commands = [{"at": 0, "node": "n1", **APPEND}, {"at": 50, "node": "n2", "verify": {}}]
        places = [("kill", "before")]
        if step != "write-newline":
            places.append(("pause", "before"))
        if step in harness.HALVED:
            places.append(("kill", "during"))
        if step not in ("exit", "write-newline"):
            places.append(("kill", "after"))
        if step in harness.FAILING:
            places.append(("fail", "step"))
        for kind, when in places:
            fault = {"at": 0, "kind": kind, "node": node, when: step, **({"ticks": 50} if kind == "pause" else {})}
            yield f"{kind}-{when}-{step}".replace("-step-", "-at-"), commands, extra + [fault], struck


class Written:
    """Stands in for a Bench: the log's state is given, not asked of CodeProof."""

    key_ids = {"k1": "id1", "k2": "id2"}

    def __init__(self, state="valid"):
        self.answer = state

    def state(self, data):
        return "none" if data is None else self.answer


def name_of(n):
    return f"{n} host\n".encode()


def judged(commands, moves, outputs={}, state="valid"):
    """The checks on events that were made up here. `moves` are (command, step, {inode, result, data, at})."""
    parsed = {i + 1: harness.Command(i + 1, {"at": 0, "node": f"n{i + 1}", **c}) for i, c in enumerate(commands)}
    processes = {n: harness.Process(c) for n, c in parsed.items()}
    faults = [harness.Fault(1, {"at": 0, "kind": "kill", "node": "n1", "before": "exit"}),
              harness.Fault(2, {"at": 0, "kind": "pause", "node": "n2", "before": "look-lock", "ticks": 30})]
    order = []
    for n, step, *more in moves:
        c, process, given = parsed[n], processes[n], dict(*more)
        process.started = 0
        process.code, process.output = outputs.get(n, (0, ""))
        at = given.get("at", 0) * harness.TICK_NS
        if step in ("kill", "pause"):
            number = 1 if step == "kill" else 2
            faults[number - 1].struck = n
            event = harness.Event("struck", at, at, result=number)
        else:
            data = given.get("data", b"")
            if step in ("write-entry", "write-half"):
                record, key = {}, Written.key_ids.get(c.key)
                if c.layer:
                    record["policy"] = {"layers": [{"name": c.layer, "key_id": key, "serial": c.serial}]}
                elif c.kind == "revocation":
                    record["revoked_key_ids"] = [key]
                elif key:
                    record["key_id"] = key
                data = json.dumps({"seq": 0, "hash": f"h{n}", "record": json.dumps(record)}).encode() + b"\n"
                data = data[: len(data) // 2] if step == "write-half" else data
                step = "write-entry"
            event = harness.Event("step", at, at, step, given.get("result", 0), given.get("inode", 0), data)
        process.events.append(event)
        order.append((event, process))
    checks = harness.Checks(Written(state), argparse.Namespace(faults=faults), list(processes.values()), order)
    return {c.split("-")[0]: checks.status(c) for c in harness.CHECKS}, checks


def made_up(check):
    """Each check fails on a run made to break it, and passes on its neighbour that does not."""
    def locks(n):
        """Makes the lock file, whose inode is the command's number, and holds it."""
        return [(n, "create-lock", {"inode": n}), (n, "write-lock", {"inode": n, "data": name_of(n)}), (n, "take-lock", {"inode": n}),
                (n, "check-lock", {"inode": n, "result": 1, "data": name_of(n)})]

    def claims(n, inode, over=True):
        """Opens the lock file that command `inode` made, and takes it over unless it is not free."""
        found = [(n, "create-lock", {"result": -17}), (n, "open-lock", {"inode": inode}), (n, "take-lock", {"inode": inode}),
                 (n, "check-lock", {"inode": inode, "result": 1, "data": name_of(inode)})]
        return found + [(n, "take-over", {"inode": inode, "data": name_of(n)}) if over else (n, "look-lock", {"inode": inode})]

    def stale(n, inode):
        """Locks a file that is no longer at the path, and goes on."""
        return [(n, "check-lock", {"inode": inode, "result": 0, "data": name_of(inode)}), (n, "read-log")]

    def goes_on(n, *steps):
        steps = steps or ("write-entry", "sync", *(["write-decision"] if "gate" in current[n - 1] else []))
        return [(n, s) for s in ("read-log", "open-log", *steps)] + [(n, "reread-lock", {"result": 1}), (n, "remove-lock"), (n, "exit")]

    def whole(n, *steps):
        return locks(n) + goes_on(n, *steps)

    def gate(serial, key="k1"):
        return {"gate": {"verdict": "accept", "layer": "org", "serial": serial, "key": key}}

    def refused(at):
        return [(2, "look-lock", {"inode": 1}), (2, "exit", {"at": at})]

    revoke, relies = {"append": {"kind": "revocation", "key": "k1"}}, {"append": {"kind": "approval", "key": "k1"}}
    other, two = {"append": {"kind": "approval", "key": "k2"}}, [APPEND, APPEND]
    dead = locks(1) + [(1, "kill")]
    nameless = locks(1)[:1] + [(1, "kill")]
    locked, torn = {2: (2, "is locked by another writer")}, {2: (2, "not a log entry")}
    unlogged = {1: (2, "the record was not logged in log.jsonl: No space left on device")}
    left = {1: (2, "The first 9 bytes of the entry are still at the end of the file, because they could not be taken back")}
    rolled = {2: (2, "refusing a rolled-back layer")}
    read_first, read_then = [(2, "gate-read")], lambda: whole(1) + [(2, "gate-read")]
    cases = (
        ("l1-lost", "l1", "fail", two, lambda: whole(1, "sync") + whole(2), {}, "valid"),
        ("l1-twice", "l1", "fail", two, lambda: whole(1, "write-entry", "write-entry"), {}, "valid"),
        ("l1-kept", "l1", "pass", two, lambda: whole(1) + whole(2), {}, "valid"),
        ("l2-two-holders", "l2", "fail", two, lambda: locks(1) + claims(2, 1), {}, "valid"),
        ("l2-live-lock-removed", "l2", "fail", two, lambda: locks(1) + [(2, "remove-lock")], {}, "valid"),
        ("l2-old-file", "l2", "fail", [APPEND, APPEND, APPEND], lambda: whole(1) + locks(2) + stale(3, 1), {}, "valid"),
        ("l2-not-free", "l2", "pass", two, lambda: locks(1) + claims(2, 1, False), {}, "valid"),
        ("l2-one-holder", "l2", "pass", two, lambda: whole(1) + whole(2), {}, "valid"),
        ("l3-broken", "l3", "fail", [APPEND], lambda: whole(1), {}, "INVALID"),
        ("l3-kept", "l3", "pass", [APPEND], lambda: whole(1), {}, "valid"),
        ("l5-relies", "l5", "fail", [revoke, relies], lambda: whole(1) + whole(2), {}, "valid"),
        ("l5-other-key", "l5", "pass", [revoke, other], lambda: whole(1) + whole(2), {}, "valid"),
        ("l5-refused", "l5", "pass", [revoke, relies], lambda: whole(1) + refused(0),
         {2: (2, "refusing to log a record that relies on key")}, "valid"),
        ("l5-before", "l5", "not_exercised", [relies, revoke], lambda: whole(1) + whole(2)[:-1], {}, "valid"),
        ("l6-unlogged", "l6", "fail", [GATE], lambda: [(1, "exit")], {}, "valid"),
        ("l6-logged", "l6", "pass", [GATE], lambda: whole(1), {}, "valid"),
        ("l7-older", "l7", "fail", [gate(5), gate(4)], lambda: read_then() + whole(2), {}, "valid"),
        ("l7-newer", "l7", "pass", [gate(4), gate(5)], lambda: read_then() + whole(2), {}, "valid"),
        ("l7-refused", "l7", "pass", [gate(5), gate(4)], lambda: read_then() + refused(0), rolled, "valid"),
        ("l7-other-key", "l7", "not_exercised", [gate(5), gate(4, "k2")], lambda: read_then() + whole(2), {}, "valid"),
        ("l7-read-first", "l7", "not_exercised", [gate(5), gate(4)], lambda: read_first + whole(1) + whole(2), {}, "valid"),
        ("l7b-read-first", "l7b", "fail", [gate(5), gate(4)], lambda: read_first + whole(1) + whole(2), {}, "valid"),
        ("l7b-newer", "l7b", "pass", [gate(4), gate(5)], lambda: read_then() + whole(2), {}, "valid"),
        ("l8-left", "l8", "fail", [APPEND], lambda: whole(1, "write-half"), unlogged, "unreadable"),
        ("l8-taken-back", "l8", "pass", [APPEND], lambda: whole(1, "write-half", "take-back"), unlogged, "unreadable"),
        ("l8-not-cut", "l8", "fail", [APPEND], lambda: whole(1, "write-half")[:-3] + [(1, "take-back", {"result": 9}), (1, "exit")],
         unlogged, "unreadable"),
        ("l8-said", "l8", "not_exercised", [APPEND], lambda: whole(1, "write-half"), left, "unreadable"),
        ("l9-refused", "l9", "fail", two, lambda: dead + refused(60), locked, "valid"),
        ("l9-refused-early", "l9", "not_exercised", two, lambda: dead + refused(40), locked, "valid"),
        ("l9-refused-paused", "l9", "not_exercised", two, lambda: dead + [(2, "pause")] + refused(60), locked, "valid"),
        ("l9-nameless-refused", "l9", "fail", two, lambda: nameless + refused(560), locked, "valid"),
        ("l9-nameless-early", "l9", "not_exercised", two, lambda: nameless + refused(540), locked, "valid"),
        ("l9-taken-over", "l9", "pass", two, lambda: dead + claims(2, 1) + goes_on(2), {}, "valid"),
        ("l10-unlogged", "l10", "fail", [GATE], lambda: whole(1, "write-decision"), {}, "valid"),
        ("l10-missing", "l10", "fail", [GATE], lambda: whole(1, "write-entry", "sync"), {}, "valid"),
        ("l10-logged", "l10", "pass", [GATE], lambda: whole(1), {}, "valid"),
        ("l11-stops", "l11", "fail", two, lambda: locks(1) + [(1, "write-half"), (1, "kill")] + refused(0), torn, "unreadable"),
        ("l11-goes-on", "l11", "pass", two, lambda: locks(1) + [(1, "write-entry"), (1, "kill")] + claims(2, 1) + goes_on(2), {}, "valid"),
        ("l11-nobody-killed", "l11", "not_exercised", two, lambda: whole(1) + whole(2), {}, "valid"),
    )
    tried = set()
    for name, which, expected, commands, moves, outputs, state in cases:
        current[:] = commands
        found, checks = judged(commands, moves(), outputs, state)
        tried.add((which, expected))
        check(f"made-up-{name}", found[which] == expected and not checks.unknown, f"{which} {found[which]} {checks.unknown or ''}")
    shown = all((c.split("-")[0], status) in tried for c in harness.CHECKS for status in ("pass", "fail"))
    check("made-up-all", shown, f"{len(harness.CHECKS)} checks, each seen to pass and to fail")


# The commands of the made-up run that is being written.
current = []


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

    made_up(check)

    def placed(case):
        name, commands, faults, struck = case
        run = harness.run_once(build, scenario(args.out, name, commands, faults), os.path.join(args.out, name))
        s, processes, _, troubles, _ = run
        fault, process = s.faults[-1], processes[struck]
        at = next((i for i, e in enumerate(process.events) if e.kind == "struck" and e.result == fault.number), None)
        steps = [e.step for e in process.steps()]
        before = [e.step for e in process.events[:at] if e.kind == "step"]
        later = next((e for e in process.events[at:] if e.kind == "step"), None) if at is not None else None
        if fault.kind == "fail":
            right = later is not None and later.step == fault.step and later.result < 0
        elif fault.kind == "pause":
            right = later is not None and later.step == fault.step and process.code != -signal.SIGKILL
        else:
            right = before[-1:] == [fault.step] if fault.when != "before" else fault.step not in before
            right = right and process.code == -signal.SIGKILL and steps == before
        check(name, right and not troubles, "; ".join(troubles) or f"struck after {before[-1] if before else 'the start'}")

    def noticed(name, lie, commands, faults, expected):
        """The fault lands elsewhere than steps.c says. The run must be inconclusive, and for that reason."""
        path = scenario(args.out, name, commands, faults)
        troubles = harness.run_once(build, path, os.path.join(args.out, name), lie)[3]
        check(name, any(expected in t for t in troubles), "; ".join(troubles) or "NOTHING NOTICED")

    one = [{"at": 0, "node": "n1", **APPEND}]
    cases = [lambda case=case: placed(case) for case in placements()]
    for step in ("create-lock", "write-lock", "take-lock", "open-log", "write-entry", "sync", "remove-lock"):
        kill = [{"at": 0, "kind": "kill", "node": "n1", "before": step}]
        cases.append(lambda step=step, kill=kill: noticed(f"noticed-late-kill-{step}", "late-kill", one, kill, "strace saw"))
    for step in ("write-lock", "write-entry", "sync"):
        fail = [{"at": 0, "kind": "fail", "node": "n1", "step": step}]
        cases.append(lambda step=step, fail=fail: noticed(f"noticed-no-error-{step}", "no-error", one, fail, "was to report an error"))
    pause = [{"at": 0, "kind": "pause", "node": "n1", "before": "write-entry", "ticks": 50}]
    cases.append(lambda: noticed("noticed-short-pause", "short-pause", one, pause, "s before write-entry, not"))
    never = [{"at": 0, "kind": "kill", "node": "n1", "before": "take-over"}]
    cases.append(lambda: noticed("noticed-no-strike", None, one, never, "struck nothing"))
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for done in [pool.submit(c) for c in cases]:
            done.result()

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
        order = harness.in_order(list(processes.values()), final, set())
        found = harness.doubts(s, bench, list(processes.values()), order)
        processes[1].events, processes[1].code = kept
        return found

    def without(step):
        return lambda p: setattr(p, "events", [e for e in p.events if e.step != step])

    for name, found in (("entry-event-lost", doubts(without("write-entry"))), ("lock-event-lost", doubts(without("take-lock"))),
                        ("last-step-lost", doubts(without("exit"))),
                        ("killed-unseen", doubts(lambda p: setattr(p, "code", -signal.SIGKILL))),
                        ("log-changed", doubts(lambda p: None, final.replace(b"decision", b"decisiom", 1)))):
        check(f"noticed-{name}", bool(found), "; ".join(found) or "NOTHING NOTICED")
    check("unchanged", not doubts(lambda p: None), "the same records, not changed, raise no doubt")

    # The same two commands without steps.c and strace: the harness changes no result.
    plain = harness.Bench(build, os.path.join(args.out, "plain"))
    plain.setup(s.commands)
    codes = [plain.tool(*plain.line(c))[0] for c in s.commands]
    with open(plain.log, "rb") as f:
        data = f.read()
    entries, state = [json.loads(line)["seq"] for line in data.splitlines()], plain.state(data)
    check("plain", (codes, entries, state) == ([0, 0], [0, 1], "valid"), f"{codes} {entries} {state}")
    # A gate accepts the fixture without a log, so a gate that fails in a scenario fails because of the log.
    line = plain.line(s.commands[1])
    code = plain.tool(*line[: line.index("--log")])[0]
    check("gate-without-log", code == 0, f"exits {code}")
    print(f"{len(checked)} checks, {len(failures)} failed" if failures else f"{len(checked)} checks: every fault struck where it was named, and every wrong one was noticed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
