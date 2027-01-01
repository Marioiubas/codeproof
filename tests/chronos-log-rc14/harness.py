#!/usr/bin/env python3
"""Runs Chronos scenarios on a real `codeproof` 1.0.0-rc.14 and writes down what happened (see README.md).

It starts one process for each command of a scenario, lets steps.c kill or pause them at the named steps or has the disk
report an error there, and has strace watch from outside. It gives each run's exit statuses, log and checks as a
`chronos-observation/1` file. It does not know what Chronos predicted, and it never says whether a result is good.
"""

import argparse
import concurrent.futures
import datetime
import errno
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PIN = "8cf309c6cac0bf36a20a95d7cdd84220ee82aae3"
MODEL = "codeproof-log-1.0.0-rc.14"
TICK_NS = 10_000_000
# A command that is neither paused nor waiting must end within the scenarios' shortest gap between writers.
ACTIVE_LIMIT_TICKS = 100
# Five seconds for a lock file that names nobody, and a few tries more; both in ticks.
SETTLE, SLACK = 500, 50
STEPS = ("gate-read", "look-lock", "create-lock", "write-lock", "open-lock", "take-lock", "check-lock", "take-over", "read-log",
         "read-clock", "prepare-decision", "open-log", "write-entry", "write-newline", "sync", "take-back", "write-decision",
         "reread-lock", "remove-lock", "exit", "verify-read")
HALVED = ("write-lock", "take-over", "write-entry")
FAILING = ("write-lock", "take-over", "prepare-decision", "write-entry", "sync", "take-back")
CHECKS = ("l1-reported-is-logged", "l2-one-lock-holder", "l3-log-stays-valid", "l5-revoked-key-stays-out",
          "l6-unlogged-gate-fails", "l7-serial-seen-by-gate", "l7b-serial-order-in-log", "l8-refused-leaves-nothing",
          "l9-dead-lock-stops-nobody", "l10-decision-is-logged", "l11-dead-entry-stops-nobody")
L1, L2, L3, L5, L6, L7, L7B, L8, L9, L10, L11 = CHECKS
STATES = {0: "valid", 1: "INVALID", 2: "unreadable"}
# What a refused command prints, and what the checks need to know of it. The first that fits counts.
REASONS = (("is locked by another writer", "locked"), ("could not be taken back", "left-in-log"), ("was not taken back", "left-in-log"),
           ("not a log entry", "unreadable"), ("blank line in the log", "unreadable"), ("the clock says", "clock-behind"),
           ("refusing to append to", "invalid"), ("log.jsonl does not verify", "invalid"),
           ("refusing to log a record that relies", "revoked"), ("revoked at entry", "revoked"),
           ("refusing a rolled-back layer", "rolled-back"), ("the record was not logged", "not-logged"),
           ("the decision was not logged", "not-logged"), ("was cut or exchanged", "log-exchanged"))


class Refused(Exception):
    """The scenario or the setup is not one this harness can run."""


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def need(condition, message):
    if not condition:
        raise Refused(message)


# ---------------------------------------------------------------------------------------------------------- scenario


class Command:
    def __init__(self, number, entry):
        self.number, self.at, self.node = number, entry["at"], entry["node"]
        kinds = [k for k in ("append", "gate", "verify") if k in entry]
        need(len(kinds) == 1 and set(entry) == {"at", "node", kinds[0]}, f"command {number} is not one this harness knows")
        self.verb = kinds[0]
        body = entry[self.verb]
        known = {"append": {"kind", "key"}, "gate": {"verdict", "key", "layer", "serial"}, "verify": set()}[self.verb]
        need(set(body) <= known, f"command {number} has fields this harness does not know")
        self.kind = body.get("kind", "decision" if self.verb == "gate" else None)
        self.key, self.layer, self.serial = body.get("key"), body.get("layer"), body.get("serial")
        need(self.verb != "append" or self.kind in ("policy", "approval", "revocation"), f"command {number}: append {self.kind}")
        need(self.kind != "revocation" or self.key, f"command {number} revokes no key")
        need(self.verb != "gate" or body.get("verdict") == "accept", f"command {number}: only accepting gates")
        need((self.layer is None) == (self.serial is None), f"command {number}: a layer needs a serial")
        need(not self.layer or self.key, f"command {number}: a layer needs a key")


class Fault:
    def __init__(self, number, entry):
        self.number, self.kind, self.node, self.at = number, entry["kind"], entry["node"], entry["at"]
        self.struck = None
        if self.kind == "clock":
            need(set(entry) == {"at", "kind", "node", "by"}, f"fault {number} has unknown fields")
            self.by = entry["by"]
            return
        if self.kind == "fail":
            need(set(entry) == {"at", "kind", "node", "step"}, f"fault {number} has unknown fields")
            self.when, self.step, self.ticks = "at", entry["step"], None
            need(self.step in FAILING, f"fault {number}: the disk has no part in {self.step}")
            return
        need(self.kind in ("kill", "pause"), f"fault {number}: {self.kind}")
        whens = [w for w in ("before", "during", "after") if w in entry]
        need(len(whens) == 1, f"fault {number} names no single moment")
        self.when, self.step = whens[0], entry[whens[0]]
        self.ticks = entry.get("ticks")
        extra = {"ticks"} if self.kind == "pause" else set()
        need(set(entry) == {"at", "kind", "node", self.when} | extra, f"fault {number} has unknown fields")
        need(self.step in STEPS, f"fault {number}: step {self.step}")
        need(self.kind == "kill" or self.when == "before", f"fault {number}: a pause comes before a step")
        need(self.when != "during" or self.step in HALVED, f"fault {number}: nothing is during {self.step}")
        need(self.when != "after" or self.step not in ("exit", "write-newline"), f"fault {number}: after {self.step}")
        need(self.step != "write-newline" or self.kind == "kill", f"fault {number}: an entry and its newline are one write")

    def text(self, base):
        words = [self.number, self.kind, self.when, self.step, base + self.at * TICK_NS]
        return " ".join(map(str, words + ([self.ticks * TICK_NS] if self.kind == "pause" else [])))


class Scenario:
    def __init__(self, path):
        with open(path, "rb") as f:
            data = f.read()
        self.file, self.sha256, s = os.path.basename(path), hashlib.sha256(data).hexdigest(), json.loads(data)
        need(s["schema"] == "chronos-scenario/1" and s["model"] == MODEL, f"{path} is not a scenario of {MODEL}")
        need(s["conditions"]["loss"] == 0, "a log has no messages to lose")
        self.name, self.horizon, self.description = s["name"], s["horizon"], s["description"]
        self.lock_wait = s["cluster"]["lock_wait"]
        need(self.lock_wait * TICK_NS % 1_000_000_000 == 0, "CodeProof takes the lock wait in whole seconds")
        # Known: a trial by hand showed the result before the predictions were committed.
        self.known = self.description.startswith("Known from ")
        self.commands = [Command(i + 1, c) for i, c in enumerate(s["workload"])]
        self.faults = [Fault(i + 1, f) for i, f in enumerate(s["faults"])]


# ------------------------------------------------------------------------------------------------------------- fixture


class Bench:
    """One run's directory, and everything the commands need in it."""

    def __init__(self, build, directory):
        self.build, self.dir = build, os.path.realpath(directory)
        os.makedirs(self.path("tmp"))
        self.log = self.path("log.jsonl")
        self.env = {"PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": self.dir, "TMPDIR": self.path("tmp")}
        self.key_ids, self.states = {}, {}

    def path(self, *parts):
        return os.path.join(self.dir, *parts)

    def write(self, name, text):
        with open(self.path(name), "w") as f:
            f.write(text)
        return self.path(name)

    def tool(self, *args):
        """Runs CodeProof plainly, outside the scenario."""
        done = subprocess.run([self.build["binary"], "--color", "never", *args], cwd=self.dir, env=self.env,
                              stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
        return done.returncode, done.stdout + done.stderr

    def setup(self, commands):
        self.write("report.json", json.dumps({
            "schema_version": "1.0.0", "tool_version": "chronos-log harness", "generated_at": "2026-12-20T12:00:00Z",
            "subject": {"kind": "software", "name": "harness/fixture", "version": "1"}, "verdict": "pass",
            "checks": [{"id": "fixture.ok", "title": "A check that passed", "kind": "observed", "verdict": "pass"}]}))
        rules = 'version = "1"\nsubjects = ["software"]\nrequire_all_checks_pass = true\n'
        self.write("repo.toml", f'[policy]\nname = "repo"\n{rules}')
        for key in sorted({c.key for c in commands if c.key}):
            code, out = self.tool("keygen", "--out-dir", self.path("keys", key))
            need(code == 0, f"keygen: {out}")
            # The attestation is the plainest place to read the key's id.
            code, out = self.tool("attest", "sign", "--purpose", "harness", "--key", self.private(key), "--signer", key,
                                  "--output", self.path("keys", key, "id.json"), self.path("repo.toml"))
            need(code == 0, f"attest: {out}")
            with open(self.path("keys", key, "id.json")) as f:
                self.key_ids[key] = json.load(f)["key_id"]
        for key, layer, serial in sorted({(c.key, c.layer, c.serial) for c in commands if c.layer}):
            name = self.write(f"{layer}-{serial}.toml", f'[policy]\nname = "{layer}"\nserial = {serial}\n{rules}')
            code, out = self.tool("attest", "sign", "--purpose", "policy-layer", "--key", self.private(key), "--signer", key, name)
            need(code == 0, f"attest: {out}")
        for c in commands:
            if c.verb == "append":
                record = {"n": c.number}
                if c.kind == "revocation":
                    record["revoked_key_ids"] = [self.key_ids[c.key]]
                elif c.key:
                    record["key_id"] = self.key_ids[c.key]
                self.write(f"record-{c.number}.json", json.dumps(record))

    def private(self, key):
        return self.path("keys", key, "codeproof-ed25519.pem")

    def forget_keys(self):
        """The keys were made for this run. Nobody needs them afterwards, and the files are uploaded."""
        for key in self.key_ids:
            if os.path.exists(self.private(key)):
                os.remove(self.private(key))

    def decision(self, c):
        return self.path(f"decision-{c.number}.json")

    def line(self, c):
        """The command line of one command."""
        if c.verb == "verify":
            return ["audit", "verify-log", self.log]
        if c.verb == "append":
            return ["audit", "append", self.log, "--kind", c.kind, self.path(f"record-{c.number}.json")]
        line = ["gate", "--policy", self.path("repo.toml"), "--report", self.path("report.json"), "--repo", self.dir,
                "--decision-out", self.decision(c), "--log", self.log]
        if c.layer:
            public = self.path("keys", c.key, "codeproof-ed25519.pub.pem")
            line += ["--base-policy", self.path(f"{c.layer}-{c.serial}.toml"), "--layer-key", public]
        elif c.key:
            line += ["--sign-key", self.private(c.key)]
        return line

    def state(self, data):
        """What the real `audit verify-log` says of a log with these bytes."""
        if data is None:
            return "none"
        digest = hashlib.sha256(data).hexdigest()
        if digest not in self.states:
            with open(self.path("tmp", "state.jsonl"), "wb") as f:
                f.write(data)
            code, out = self.tool("audit", "verify-log", self.path("tmp", "state.jsonl"))
            need(code in STATES, f"verify-log exits {code}: {out}")
            self.states[digest] = STATES[code]
        return self.states[digest]


# ----------------------------------------------------------------------------------------------------------------- run


class Event:
    """A line of steps.c. `kind` is `loaded`, `struck`, `closed` or `step`; `result` is the step's, or the line's number."""

    def __init__(self, kind, begun, ended, step=None, result=0, inode=0, data=b""):
        self.kind, self.begun, self.ended, self.step = kind, begun, ended, step
        self.result, self.inode, self.data = result, inode, data


class Process:
    """One command as it ran: its events from steps.c, its end, and strace's view of it."""

    def __init__(self, command):
        self.command, self.events, self.code, self.output = command, [], None, ""
        self.started = self.ended = None
        self.wall, self.offset, self.watched = (0, 0), 0, False

    def steps(self):
        return [e for e in self.events if e.kind == "step"]


def start(bench, scenario, process, faults, base, lie):
    c = process.command
    name = bench.path(f"command-{c.number}")
    env = {
        "LD_PRELOAD": bench.build["steps"],
        "CHRONOS_LOG": bench.log,
        "CHRONOS_EVENTS": name + ".events",
        "CHRONOS_READS": {"verify": "verify-read", "gate": "gate-read", "append": ""}[c.verb],
        "CHRONOS_FAULTS": ";".join(f.text(base) for f in faults if f.kind != "clock"),
        "CHRONOS_CLOCK": str(process.offset),
        "CODEPROOF_LOG_LOCK_WAIT_SECS": str(scenario.lock_wait * TICK_NS // 1_000_000_000),
    }
    if c.verb == "gate":
        env["CHRONOS_DECISION"] = bench.decision(c)
    if lie:
        env["CHRONOS_LIE"] = lie
    line = [bench.build["binary"], "--color", "never", *bench.line(c)]
    # strace slows a process down, so it watches only the commands that a fault can strike.
    process.watched = bool(env["CHRONOS_FAULTS"])
    if process.watched:
        watch = ["strace", "-f", "-ttt", "-y", "-s", "0", "-o", name + ".strace",
                 "-e", "trace=openat,write,fsync,unlink,statx,renameat,flock,ftruncate,close"]
        for key, value in env.items():
            watch += ["-E", f"{key}={value}"]
        line, env = watch + line, {}
    with open(name + ".out", "wb") as out:
        return subprocess.Popen(line, cwd=bench.dir, env={**bench.env, **env}, stdin=subprocess.DEVNULL, stdout=out,
                                stderr=subprocess.STDOUT, start_new_session=True)


def read_events(path):
    events = []
    if not os.path.exists(path):
        return events
    with open(path) as f:
        for line in f:
            word, *rest = line.rstrip("\n").split(" ")
            if word == "step":
                events.append(Event("step", int(rest[0]), int(rest[1]), rest[2], int(rest[3]), int(rest[4]), bytes.fromhex(rest[5])))
            elif word == "closed":
                events.append(Event("closed", int(rest[0]), int(rest[1]), inode=int(rest[2])))
            else:
                events.append(Event(word, int(rest[0]), int(rest[0]), result=int(rest[1])))
    return events


def run_writer(bench, scenario, commands, faults, base, processes, troubles, lie):
    """One writer: its commands one after the other, each in a process of its own."""
    for c in commands:
        time.sleep(max(0, base + c.at * TICK_NS - time.monotonic_ns()) / 1e9)
        process = processes[c.number]
        process.started = time.monotonic_ns()
        clocks = [f for f in faults if f.kind == "clock" and base + f.at * TICK_NS <= process.started]
        process.offset = sum(f.by for f in clocks) * TICK_NS
        wall = time.time_ns()
        child = start(bench, scenario, process, [f for f in faults if f.struck is None], base, lie)
        left = base + scenario.horizon * TICK_NS - time.monotonic_ns()
        try:
            process.code = child.wait(max(1, left / 1e9))
        except subprocess.TimeoutExpired:
            os.killpg(child.pid, signal.SIGKILL)
            child.wait()
            troubles.append(f"command {c.number} was still running at the horizon")
            return
        process.ended, process.wall = time.monotonic_ns(), (wall, time.time_ns())
        name = bench.path(f"command-{c.number}")
        process.events = read_events(name + ".events")
        with open(name + ".out", errors="replace") as f:
            process.output = f.read()
        for e in process.events:
            if e.kind == "struck":
                next(f for f in faults if f.number == e.result).struck = c.number
        if [f for f in faults if f.kind == "clock" and process.started < base + f.at * TICK_NS <= process.ended]:
            troubles.append(f"a clock was to change while command {c.number} ran; only a new process gets a new clock")


# ------------------------------------------------------------------------------------------------------- did it happen?


class Files:
    """The log, the lock file at its path, and who has which lock file locked, as the events so far leave them."""

    def __init__(self, kills):
        self.kills = kills
        self.path, self.locked, self.log, self.kept = None, {}, None, {}

    def possible(self, e, n):
        """Whether event `e` of command `n` can have had its result now."""
        size = -errno.ENOENT if self.log is None else len(self.log)
        if e.kind != "step":
            return True
        if e.step in ("look-lock", "open-lock"):
            return self.path == (e.inode if e.result == 0 else None)
        if e.step == "create-lock":
            return (self.path is None) == (e.result == 0)
        if e.step == "take-lock":
            return (self.locked.get(e.inode) is None) == (e.result == 0)
        if e.step in ("check-lock", "reread-lock"):
            return (self.path == e.inode) == (e.result == 1)
        if e.step == "remove-lock":
            return self.path is not None
        if e.step in ("gate-read", "verify-read", "read-log"):
            return e.result == size
        if e.step == "open-log":
            return (self.log is None) == (e.result == 1)
        return True

    def happen(self, e, n):
        over = e.kind == "closed" or e.kind == "struck" and e.result in self.kills or e.kind == "step" and e.step == "exit"
        if over:
            self.locked = {inode: owner for inode, owner in self.locked.items() if owner != n}
        elif e.kind == "struck":
            return
        elif e.step == "create-lock" and e.result == 0:
            self.path = e.inode
        elif e.step == "take-lock" and e.result == 0:
            self.locked[e.inode] = n
        elif e.step == "remove-lock" and e.result == 0:
            self.path = None
        elif e.step == "open-log" and self.log is None:
            self.log = b""
        elif e.step == "write-entry":
            self.kept[n] = self.log
            self.log = (self.log or b"") + e.data
        elif e.step == "take-back" and e.result == len(self.kept.get(n) or b""):
            self.log = self.kept[n] or b""


def in_order(processes, final, kills):
    """All events in one order that explains every result and the log's bytes, or None.

    Events of two processes can overlap. The one that ended first goes first unless its result was impossible then.
    """
    # The system lets a killed process's locks go a moment after the kill.
    for p in processes:
        for e in p.events:
            if e.kind == "struck" and e.result in kills:
                e.ended = e.begun + 5 * TICK_NS
    queues = [[(e, p) for e in p.events if e.kind != "loaded"] for p in processes]
    order, files = [], Files(kills)
    while any(queues):
        heads = sorted((q for q in queues if q), key=lambda q: q[0][0].ended)
        limit = heads[0][0][0].ended
        for q in heads:
            e, p = q[0]
            if e.begun > limit:
                return None
            if files.possible(e, p.command.number):
                break
        else:
            return None
        files.happen(e, p.command.number)
        order.append(q.pop(0))
    return order if files.log == final else None


STRACE = re.compile(r"^(\d+) +(\d+\.\d+) (?:(\w+)\((.*)|(\+\+\+ .*))$")


def seen_by_strace(process, bench):
    """The steps as strace saw them, (step, time, bytes written), and how and when the process ended.

    This reads strace's file alone, so a mistake in steps.c does not repeat here. A clock is read without a system call,
    so `read-clock` is not among them."""
    c = process.command
    steps, end, ended, pending = [], "unknown", 0, {}
    log, lock, decision = bench.log, bench.log + ".lock", bench.decision(c)
    first = {"verify": "verify-read", "gate": "gate-read", "append": None}[c.verb]
    # The lock file is open; checked; the log's reads so far; the log is open to append; an entry was tried; it is there.
    opened = checked = inside = tried = confirmed = False
    absent, append_fd = 0, None
    with open(bench.path(f"command-{c.number}.strace")) as f:
        lines = f.read().splitlines()
    for line in lines:
        resumed = re.match(r"^(\d+) +\d+\.\d+ <\.\.\. \w+ resumed>(.*)$", line)
        if resumed:
            line = pending.pop(resumed[1]) + resumed[2]
        elif line.endswith("<unfinished ...>"):
            pending[line.split()[0]] = line[: -len("<unfinished ...>")]
            continue
        m = STRACE.match(line)
        if not m:
            continue
        if m[5]:
            end, ended = m[5].strip("+ "), float(m[2])
            continue
        at, call, rest = float(m[2]), m[3], m[4]
        # A call that a kill cut off has no result and did not happen.
        if not re.search(r"= -?\d+", rest):
            continue
        ok = " = -1 " not in rest
        named = re.search(r'"([^"]*)"', rest)
        named = named[1] if named and call in ("openat", "statx", "unlink") else None
        held = re.match(r"(\d+)<([^>]*)>", rest)
        fd, held = (held[1], held[2]) if held else (None, None)
        step, size = None, 0
        if call == "openat" and named == lock:
            if "O_EXCL" in rest:
                step, opened = "create-lock", ok
            elif "O_RDWR" in rest:
                step, opened = "open-lock", ok
        elif call == "statx" and named == lock and "NOFOLLOW" in rest:
            if opened:
                step, checked = ("reread-lock" if checked else "check-lock"), True
            elif steps and steps[-1][0] == "create-lock":
                step = None if ok else "open-lock"
            else:
                step = "look-lock"
        elif call == "close" and held == lock:
            opened = checked = False
        elif call == "flock" and held == lock:
            step = "take-lock"
        elif call == "write" and held == lock:
            step = "take-over" if checked else "write-lock"
            size = int(re.search(r"= (\d+)", rest)[1]) if ok else 0
        elif call == "unlink" and named == lock:
            step = "remove-lock"
        elif call == "openat" and named == log:
            if "O_RDONLY" in rest:
                if not tried:
                    step = "read-log" if checked else first
                    inside = inside or checked
            elif "O_CREAT" in rest:
                step, append_fd = "open-log", re.search(r"= (\d+)", rest)[1] if ok else None
        elif call == "statx" and named == log and not ok and "NOFOLLOW" not in rest and not tried:
            if checked and not inside:
                absent += 1
                if absent == 2:
                    step, inside = "read-log", True
            elif not checked and first and first not in [s[0] for s in steps]:
                step = first
        elif call == "write" and held == log:
            step, tried = "write-entry", True
            size = int(re.search(r"= (\d+)", rest)[1]) if ok else 0
        elif call == "fsync" and held == log:
            step = "sync" if fd == append_fd else "take-back"
            confirmed = confirmed or step == "sync"
        elif call == "close" and held == log and fd == append_fd:
            append_fd = None
        elif call == "fsync" and inside and "/.codeproof-" in (held or ""):
            step = "prepare-decision"
        elif call == "renameat" and confirmed and f'"{decision}"' in rest:
            step = "write-decision"
        if step:
            steps.append((step, at, size))
    return steps, end, ended


def visible(e):
    """Whether strace can see this step: it needs a system call, and an error that steps.c made up has none."""
    return e.step not in ("exit", "read-clock") and not (e.step in ("sync", "take-back", "prepare-decision") and e.result < 0)


def witnessed(process, faults, bench):
    """What strace saw differently from what the events say, as sentences. Only for a command it watched."""
    c, wrong = process.command, []
    steps, end, ended = seen_by_strace(process, bench)
    times = [process.wall[0] / 1e9] + [s[1] for s in steps] + [ended]
    said = [e for e in process.steps() if visible(e)]
    if [s[0] for s in steps] != [e.step for e in said]:
        wrong.append(f"command {c.number}: strace saw {' '.join(s[0] for s in steps) or 'no step'}, "
                     f"the events say {' '.join(e.step for e in said) or 'no step'}")
        return wrong
    for s, e in zip(steps, said):
        if e.step in HALVED and s[2] != len(e.data):
            wrong.append(f"command {c.number}: strace saw {s[2]} bytes at {e.step}, the events say {len(e.data)}")
    killed = False
    for i, struck in enumerate(process.events):
        if struck.kind != "struck":
            continue
        fault = next(f for f in faults if f.number == struck.result)
        before = [e for e in process.events[:i] if e.kind == "step"]
        later = next((e for e in process.events[i + 1:] if e.kind == "step"), None)
        last = before[-1].step if before else None
        if fault.kind == "fail":
            if later and (later.step != fault.step or later.result >= 0):
                wrong.append(f"fault {fault.number}: the disk was to report an error at {fault.step}, and {later.step} gave {later.result}")
            if not later:
                wrong.append(f"fault {fault.number}: nothing came after the error")
            continue
        if fault.kind == "pause":
            if later and later.step != fault.step:
                wrong.append(f"fault {fault.number} was to pause before {fault.step} and paused before {later.step}")
            at = sum(visible(e) for e in before)
            if later and times[at + 1] - times[at] < 0.99 * fault.ticks * TICK_NS / 1e9:
                wrong.append(f"fault {fault.number}: strace saw {times[at + 1] - times[at]:.2f} s before {fault.step}, "
                             f"not {fault.ticks * TICK_NS / 1e9} s")
            continue
        killed = True
        # The kill before the last byte of an entry follows the other bytes.
        if fault.step == "write-newline":
            if last != "write-entry" or before[-1].data.endswith(b"\n") or half(before[-1]):
                wrong.append(f"fault {fault.number} was to kill between an entry and its newline")
        elif fault.when != "before" and last != fault.step:
            wrong.append(f"fault {fault.number} was to kill {fault.when} {fault.step} and the last step was {last}")
        elif fault.when == "before" and not could_come_next(last, fault.step, c.verb):
            wrong.append(f"fault {fault.number} was to kill before {fault.step}, which does not come after {last}")
        elif fault.when == "during" and not half(before[-1]):
            wrong.append(f"fault {fault.number}: {fault.step} was written whole")
    if killed != (end == "killed by SIGKILL"):
        wrong.append(f"command {c.number}: strace says {end}, the events say {'killed' if killed else 'not killed'}")
    return wrong


def half(e):
    """Whether these bytes are only the beginning of a lock's line or of an entry."""
    if e.step != "write-entry":
        return not e.data.endswith(b"\n")
    try:
        json.loads(e.data)
        return False
    except ValueError:
        return True


# What can follow each step of an append or a gate, from CodeProof's source at the pin.
NEXT = {
    "gate-read": ("gate-read", "look-lock", "exit"),
    "look-lock": ("create-lock",),
    "create-lock": ("write-lock", "open-lock"),
    "write-lock": ("take-lock",),
    "open-lock": ("take-lock", "look-lock", "exit"),
    "take-lock": ("check-lock", "look-lock", "exit"),
    "check-lock": ("take-over", "read-log", "look-lock", "exit"),
    "take-over": ("read-log",),
    "read-log": ("read-clock", "reread-lock"),
    "read-clock": ("read-clock", "prepare-decision", "open-log", "reread-lock"),
    "prepare-decision": ("open-log", "reread-lock"),
    "open-log": ("write-entry",),
    "write-entry": ("sync", "take-back"),
    "sync": ("write-decision", "reread-lock", "take-back"),
    "take-back": ("reread-lock",),
    "write-decision": ("reread-lock",),
    "reread-lock": ("remove-lock", "exit"),
    "remove-lock": ("exit",),
    "verify-read": ("verify-read", "exit"),
    "exit": (),
}


def could_come_next(last, step, verb):
    if last is None:
        return step == {"gate": "gate-read", "append": "look-lock", "verify": "verify-read"}[verb]
    return step in NEXT[last]


def busy(process, faults):
    """For how many ticks a command was neither paused nor waiting for a lock, its clock, or an unfinished entry."""
    idle = [(e.begun, e.begun + next(f.ticks for f in faults if f.number == e.result) * TICK_NS)
            for e in process.events if e.kind == "struck" and next(f.kind for f in faults if f.number == e.result) == "pause"]
    steps = process.steps()
    for step in ("look-lock", "read-clock"):
        times = [e.begun for e in steps if e.step == step]
        if len(times) > 1:
            idle.append((times[0], times[-1]))
    # A holder of the lock file also waits for the lock on the log itself.
    idle += [(b.ended, e.begun) for b, e in zip(steps, steps[1:]) if e.step == "read-log" and b.step in ("check-lock", "take-over")]
    if process.code == 2 and reason(process) == "locked":
        idle.append((next(e.begun for e in steps if e.step == "look-lock"), steps[-1].begun))
    if reason(process) == "unreadable" and steps and steps[0].step in ("gate-read", "verify-read"):
        # CodeProof looks for one second whether a writer finishes the line.
        idle.append((steps[0].ended, steps[0].ended + 105 * TICK_NS))
    total, reached = process.ended - process.started, process.started
    for begun, ended in sorted(idle):
        begun, ended = max(begun, reached), min(ended, process.ended)
        if ended > begun:
            total, reached = total - (ended - begun), ended
    return total / TICK_NS


def doubts(scenario, bench, processes, order):
    """Why the run did not happen as the scenario says. Any of these makes it inconclusive."""
    out = []
    if order is None:
        out.append("no order of the events explains their results and the log's bytes")
    for f in scenario.faults:
        if f.kind != "clock" and f.struck is None:
            out.append(f"fault {f.number} ({f.kind} {f.when} {f.step}) struck nothing")
    for p in processes:
        c = p.command
        if not p.events:
            out.append(f"command {c.number} left no events")
            continue
        steps = p.steps()
        for before, e in zip([None] + steps, steps):
            last = before.step if before else None
            if not could_come_next(last, e.step, c.verb):
                out.append(f"command {c.number}: {e.step} after {last} is not in the source")
        killed = any(e.kind == "struck" and scenario.faults[e.result - 1].kind == "kill" for e in p.events)
        if killed != (p.code == -signal.SIGKILL):
            out.append(f"command {c.number} ended with {p.code}, the events say {'killed' if killed else 'not killed'}")
        if not killed and (not steps or steps[-1].step != "exit"):
            out.append(f"command {c.number} has no last step")
        if p.watched:
            out += witnessed(p, scenario.faults, bench)
        active = busy(p, scenario.faults)
        if active > ACTIVE_LIMIT_TICKS:
            out.append(f"command {c.number} was busy for {active:.0f} ticks, more than {ACTIVE_LIMIT_TICKS}")
        for e in steps:
            if e.step == "write-entry" and not half(e):
                stamp = json.loads(e.data)["appended_at"]
                m = re.fullmatch(r"(.*?)(?:\.(\d+))?Z", stamp)
                whole = datetime.datetime.fromisoformat(m[1] + "+00:00")
                ns = int(whole.timestamp()) * 10**9 + int((m[2] or "0").ljust(9, "0"))
                if not p.wall[0] + p.offset - 10**7 <= ns <= p.wall[1] + p.offset + 10**7:
                    out.append(f"command {c.number} wrote the time {stamp}, which is not its clock's")
    return out


# -------------------------------------------------------------------------------------------------------------- checks


def reason(process):
    for text, word in REASONS:
        if text in process.output:
            return word
    return None


class Checks:
    """The checks l1 to l11 on one ordered run, as Chronos defines them. Whether a log verifies is asked of CodeProof."""

    def __init__(self, bench, scenario, processes, order):
        self.bench, self.faults = bench, scenario.faults
        self.processes = {p.command.number: p for p in processes}
        self.seen, self.failed = dict.fromkeys(CHECKS, 0), {check: [] for check in CHECKS}
        # The log's bytes, and whose they are: (command, from, to). What they were before each write.
        self.bytes, self.pieces, self.before = None, [], (None, [])
        # Each whole entry's command, by the entry's hash.
        self.wrote, self.writers = {}, set()
        # The lock file at the path: its inode, who made or named it last, and whether that name is whole.
        self.lock = None
        self.holding, self.killed, self.reported, self.decided = set(), {}, set(), set()
        self.read_as, self.left_as, self.seen_by_gate, self.broken_by = {}, {}, {}, None
        self.succeeded = self.refused = self.takeovers = 0
        self.unknown = []
        for i, (e, process) in enumerate(order):
            c = process.command
            if e.kind == "step":
                self.step(c, e)
            elif e.kind == "struck" and self.faults[e.result - 1].kind == "kill":
                self.killed[c.number] = e.begun
                self.holding.discard(c.number)

    def saw(self, check):
        self.seen[check] += 1

    def fail(self, check, message):
        self.failed[check].append(message)

    def entries(self):
        """The commands whose entries are alone and whole on a line of the log, in order. Read from the bytes."""
        found = []
        for line in (self.bytes or b"").split(b"\n"):
            try:
                found.append(self.wrote[json.loads(line)["hash"]])
            except (ValueError, KeyError, TypeError):
                pass
        return found

    def highest(self, commands, c):
        same = [o for o in commands if o.kind == "decision" and o.layer and (o.layer, o.key) == (c.layer, c.key)]
        return max(same, key=lambda o: o.serial, default=None) if c.layer else None

    def still_logged(self):
        for number in sorted(self.reported):
            times = sum(o.number == number for o in self.entries())
            if times != 1:
                self.fail(L1, f"command {number} reported success and is {times} entries of the log")
                self.reported.discard(number)

    def free(self, c, e):
        """Whether this writer goes on as the lock's holder, by what it does next; and whether it made that file itself."""
        events = self.processes[c.number].events
        i = events.index(e)
        made = next((o for o in reversed(events[:i]) if o.step == "create-lock"), None)
        line = next((o.data for o in reversed(events[:i]) if o.step == "write-lock"), None)
        own = e.result == 1 and made is not None and made.result == 0 and made.inode == e.inode and (line or b"").startswith(e.data)
        later = next((o for o in events[i + 1:] if o.kind != "closed"), None)
        step = self.faults[later.result - 1].step if later and later.kind == "struck" else later and later.step
        return own or step in ("take-over", "read-log"), own

    def step(self, c, e):
        n = c.number
        if e.step == "gate-read":
            self.seen_by_gate[n] = self.highest(self.entries(), c)
        elif e.step == "create-lock" and e.result == 0:
            self.lock = (e.inode, n, False)
        elif e.step == "write-lock" and self.lock and self.lock[:2] == (e.inode, n):
            self.lock = (e.inode, n, not half(e))
        elif e.step == "take-over" and self.lock and self.lock[0] == e.inode:
            self.lock = (e.inode, n, not half(e))
        elif e.step == "check-lock":
            free, own = self.free(c, e)
            if not free:
                return
            if not own and self.lock and self.lock[1] in self.killed:
                self.takeovers += 1
                self.saw(L9)
            self.saw(L2)
            if self.holding:
                self.fail(L2, f"command {n} takes the lock while command {min(self.holding)} holds it")
            self.holding.add(n)
        elif e.step == "remove-lock" and e.result == 0:
            self.holding.discard(n)
            if self.holding:
                self.fail(L2, f"command {n} removes the lock file while command {min(self.holding)} holds the lock")
            self.lock = None
        elif e.step == "remove-lock" or e.step == "reread-lock" and e.result == 0:
            self.holding.discard(n)
        elif e.step == "read-log":
            self.read_as[n] = self.bench.state(self.bytes)
        elif e.step == "open-log" and self.bytes is None:
            self.bytes = b""
        elif e.step == "write-entry":
            self.entry(c, e)
        elif e.step == "take-back" and e.result == len(self.before[0] or b""):
            self.bytes, self.pieces = self.before
            self.broken_by = None
            self.still_logged()
        elif e.step == "write-decision":
            self.decided.add(n)
            self.saw(L10)
            if sum(o.number == n for o in self.entries()) != 1:
                self.fail(L10, f"command {n} hands out a decision that is no entry of the log")
        elif e.step == "exit":
            self.exit(c, e)

    def entry(self, c, e):
        n = c.number
        if not half(e):
            entry = json.loads(e.data)
            self.fixture(c, entry)
            earlier = self.entries()
            self.wrote[entry["hash"]] = c
            revoking = [o for o in earlier if o.kind == "revocation"]
            if c.key and revoking:
                self.saw(L5)
            before = next((o for o in revoking if o.key == c.key and c.kind != "revocation"), None)
            if before:
                self.fail(L5, f"command {n} relies on key {c.key}, which command {before.number} revoked before")
            for check, other in ((L7, self.seen_by_gate.get(n)), (L7B, self.highest(earlier, c))):
                if c.verb == "gate" and other:
                    self.saw(check)
                    if other.serial > c.serial:
                        self.fail(check, f"command {n} logs serial {c.serial} after {other.serial} by command {other.number}")
        verified = self.bench.state(self.bytes) in ("none", "valid")
        self.before = (self.bytes, list(self.pieces))
        held = self.bytes or b""
        self.bytes = held + e.data
        self.pieces.append((n, len(held), len(self.bytes)))
        self.writers.add(n)
        self.left_as[n] = self.bench.state(self.bytes)
        if self.left_as[n] == "valid":
            self.broken_by = None
        elif verified:
            self.broken_by = n
        self.still_logged()

    def fixture(self, c, entry):
        """The record must rely on the key and the layer that the scenario gives it."""
        record = json.loads(entry["record"])
        layers = [(l["name"], l["key_id"], l["serial"]) for l in (record.get("policy") or {}).get("layers", [])]
        keys = {record.get("key_id"), (record.get("signature") or {}).get("key_id"), *record.get("revoked_key_ids", [])}
        keys = (keys | {l[1] for l in layers}) - {None}
        wanted = {self.bench.key_ids[c.key]} if c.key else set()
        if keys != wanted or layers != ([(c.layer, self.bench.key_ids[c.key], c.serial)] if c.layer else []):
            self.unknown.append(f"command {c.number} logged a record with keys {sorted(keys)} and layers {layers}")

    def exit(self, c, e):
        n, process = c.number, self.processes[c.number]
        self.holding.discard(n)
        if c.verb == "verify":
            return
        code, why = process.code, reason(process)
        logged = sum(o.number == n for o in self.entries())
        if c.verb == "gate":
            self.saw(L6)
            if code in (0, 3) and not logged:
                self.fail(L6, f"command {n}, a gate, exits {code} and its decision is no entry of the log")
        if self.writers & set(self.killed):
            self.saw(L11)
        if code != 2:
            self.succeeded += 1
            self.saw(L1)
            self.reported.add(n)
            self.still_logged()
            if self.read_as.get(n) in ("none", "valid"):
                self.saw(L3)
                if self.left_as.get(n) != "valid":
                    self.fail(L3, f"command {n} reports success on a log that verified and was then {self.left_as.get(n)}")
            if c.verb == "gate" and n not in self.decided:
                self.fail(L10, f"command {n}, a gate, exits {code} without its decision file")
            return
        self.refused += 1
        if why is None:
            self.unknown.append(f"command {n} exits 2 for a reason this harness does not know")
        if why == "revoked":
            self.saw(L5)
        if why == "rolled-back" and c.layer:
            self.saw(L7)
            self.saw(L7B)
        if why != "left-in-log":
            self.saw(L8)
            if any(owner == n for owner, _, _ in self.pieces):
                self.fail(L8, f"command {n} exits 2 and has something in the log that it does not name")
        if why == "locked" and self.lock and self.lock[1] in self.killed and not self.holding:
            paused = sum(f.ticks for f in self.faults if f.kind == "pause" and f.struck == n)
            waited = (e.begun - max(self.killed[self.lock[1]], process.started)) / TICK_NS - paused
            if waited > (SLACK if self.lock[2] else SETTLE + SLACK):
                self.saw(L9)
                self.fail(L9, f"command {n} waited {waited:.0f} ticks for the lock that command {self.lock[1]} left when it was killed")
        if why in ("unreadable", "invalid") and self.broken_by in self.killed:
            self.fail(L11, f"command {n} refuses the log after what command {self.broken_by} left when it was killed")

    def status(self, check):
        return "fail" if self.failed[check] else "pass" if self.seen[check] else "not_exercised"


# -------------------------------------------------------------------------------------------------------- one whole run


def run_once(build, scenario_path, directory, lie=None):
    """Runs a scenario in a new directory. Returns the scenario, its processes, the checks (or None), and the doubts."""
    bench = Bench(build, directory)
    try:
        return run_in(bench, Scenario(scenario_path), lie)
    finally:
        bench.forget_keys()
        shutil.rmtree(bench.path("tmp"))


def run_in(bench, scenario, lie):
    bench.setup(scenario.commands)
    processes = {c.number: Process(c) for c in scenario.commands}
    troubles, writers = [], {}
    for c in scenario.commands:
        writers.setdefault(c.node, []).append(c)
    base = time.monotonic_ns() + 100_000_000
    threads = [
        threading.Thread(target=run_writer, args=(bench, scenario, commands, [f for f in scenario.faults if f.node == node],
                                                  base, processes, troubles, lie))
        for node, commands in writers.items()
    ]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    final = None
    if os.path.exists(bench.log):
        with open(bench.log, "rb") as f:
            final = f.read()
    started = [p for p in processes.values() if p.ended]
    order = in_order(started, final, {f.number for f in scenario.faults if f.kind == "kill"})
    troubles += doubts(scenario, bench, started, order)
    checks = Checks(bench, scenario, started, order) if order is not None else None
    if checks:
        troubles += checks.unknown
        for c in scenario.commands:
            there = os.path.exists(bench.decision(c)) and os.path.getsize(bench.decision(c)) > 0
            if there != (c.number in checks.decided):
                troubles.append(f"command {c.number}: its decision file is {'' if there else 'not '}there, the events say otherwise")
    return scenario, processes, checks, troubles, outcome(scenario, processes, bench, final)


def outcome(scenario, processes, bench, final):
    """`1:0 2:killed log:valid 0,1`: each command's exit status, what verify-log says at the end, the entries' numbers."""
    parts, numbers = [], []
    for c in scenario.commands:
        code = processes[c.number].code
        parts.append(f"{c.number}:{'-' if code is None else 'killed' if code == -signal.SIGKILL else code}")
    for line in (final or b"").split(b"\n"):
        try:
            numbers.append(str(json.loads(line)["seq"]))
        except ValueError:
            pass
    parts.append(f"log:{bench.state(final)}")
    return " ".join(parts + ([",".join(numbers)] if numbers else []))


def describe(f):
    if f.kind == "clock":
        return f"clock of {f.node} by {f.by * TICK_NS / 1e9:+g} s from tick {f.at}"
    length = f" for {f.ticks * TICK_NS / 1e9:g} s" if f.kind == "pause" else ""
    return f"{f.kind} {f.node} {f.when} {f.step}{length}, from tick {f.at}: struck command {f.struck}"


def observation(build, scenario, processes, checks, troubles, result, number, seconds):
    good = not troubles
    measured = {
        "commands_started": sum(p.started is not None for p in processes.values()),
        "faults_not_struck": sum(f.kind != "clock" and f.struck is None for f in scenario.faults),
    }
    if checks:
        measured |= {"appends_reported": checks.succeeded, "appends_refused": checks.refused, "writers_killed": len(checks.killed),
                     "dead_locks_taken_over": checks.takeovers, "log_lines": len([x for x in (checks.bytes or b"").split(b"\n") if x])}
    return {
        "schema": "chronos-observation/1",
        "evidence_class": "implementation test (CodeProof, local host)",
        "name": f"{scenario.name}-run-{number}",
        "system": {"name": "codeproof", "revision": build["revision"]},
        "harness": {"name": "codeproof tests/chronos-log-rc14", "revision": build["harness_revision"]},
        "scenario": {"file": scenario.file, "sha256": scenario.sha256},
        "time_mapping": f"1 tick = {TICK_NS // 1_000_000} ms for the start of commands, pauses, clocks and the lock wait; "
                        "a step takes as long as it takes",
        "injected": [describe(f) for f in scenario.faults],
        "runs": [{
            "run": 1,
            "outcome": result if good else None,
            "properties": {check: checks.status(check) if good else "not_observable" for check in CHECKS},
            "measurements": measured,
        }],
        "volatile": {
            "harness_run": number,
            "run_status": "success" if good else "inconclusive",
            "inconclusive_because": troubles,
            "outcome_seen": result,
            "violations": {check: found for check, found in checks.failed.items() if found} if checks else {},
            "milliseconds": round(seconds * 1000),
            "harness_changed_since": build["harness_changed"],
            "binary": {k: build[k] for k in ("archive_sha256", "binary_sha256", "rustc", "steps_sha256")},
            "host": " ".join(os.uname()[i] for i in (0, 2, 4)),
            "watched_by_strace": [p.command.number for p in processes.values() if p.watched],
            "exit_reasons": {str(p.command.number): reason(p) for p in processes.values() if p.code == 2},
        },
    }


def all_scenarios():
    folder = os.path.join(HERE, "scenarios")
    return [os.path.join(folder, name) for name in sorted(os.listdir(folder))]


def load_build(directory):
    """What build.sh made, checked against its own record."""
    with open(os.path.join(directory, "build.json")) as f:
        build = json.load(f)
    build["binary"], build["steps"] = (os.path.join(os.path.abspath(directory), n) for n in ("codeproof", "steps.so"))
    for name in ("binary", "steps"):
        need(sha256(build[name]) == build[name + "_sha256"], f"{build[name]} is not what build.sh made")
    git = lambda *a: subprocess.run(["git", "-C", HERE, *a], capture_output=True, text=True).stdout.strip()
    # The last commit that changed this directory. Later commits elsewhere run the same harness.
    build["harness_revision"] = git("log", "-1", "--format=%H", "--", ".") or "0" * 40
    build["harness_changed"] = bool(git("status", "--porcelain", "--", "."))
    return build


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", help="the directory build.sh made")
    parser.add_argument("out", help="a new directory for the results")
    parser.add_argument("scenarios", nargs="*", metavar="SCENARIO", help="scenario files (default: those in scenarios/ whose result is known)")
    parser.add_argument("--runs", type=int, default=1, help="runs of each scenario (default 1)")
    parser.add_argument("--jobs", type=int, default=2, help="runs at the same time (default 2)")
    parser.add_argument("--untried", action="store_true",
                        help="also run scenarios whose result no trial has shown; only for a campaign whose file is committed")
    args = parser.parse_args()
    build = load_build(args.build)
    need(build["revision"] == PIN, f"the build is of {build['revision']}, not of {PIN}")
    todo, left_out = [], 0
    for path in args.scenarios or all_scenarios():
        s = Scenario(path)
        if not (args.untried or s.known):
            need(not args.scenarios, f"{s.name}: {s.description.split('.')[0]}. It waits for its campaign.")
            left_out += 1
            continue
        todo += [(path, s.name, i + 1) for i in range(args.runs)]
    if left_out:
        print(f"{left_out} scenarios wait for their campaign and are not run", flush=True)
    os.makedirs(args.out)

    def one(job):
        path, name, number = job
        begun = time.monotonic()
        directory = os.path.join(args.out, "raw", name, f"run-{number}")
        run = run_once(build, path, directory)
        o = observation(build, *run, number, time.monotonic() - begun)
        target = os.path.join(args.out, "observations", name)
        os.makedirs(target, exist_ok=True)
        with open(os.path.join(target, f"run-{number}.json"), "w") as f:
            json.dump(o, f, indent=2)
            f.write("\n")
        v = o["volatile"]
        said = "\n    ".join([f"{name} run {number}: {v['run_status']}: {v['outcome_seen']}", *v["inconclusive_because"]])
        print(said + "\n", end="", flush=True)
        return v["run_status"] == "success"

    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        good = list(pool.map(one, todo))
    print(f"{sum(good)} of {len(good)} runs happened as their scenarios say")
    return 0 if all(good) else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Refused as e:
        sys.exit(f"refused: {e}")
