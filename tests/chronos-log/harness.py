#!/usr/bin/env python3
"""Runs Chronos scenarios on a real `codeproof` binary and writes down what happened (see README.md).

It starts one process for each command of a scenario, lets steps.c kill or pause them at the named steps, and has
strace watch from outside. It gives each run's exit statuses, log and checks as a `chronos-observation/1` file. It does
not know what Chronos predicted, and it never says whether a result is good.
"""

import argparse
import concurrent.futures
import datetime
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
PIN = "17f32201b9972f4e4c2ec7331f5786f0f3831b12"
MODEL = "codeproof-log-1.0.0-rc.5"
TICK_NS = 10_000_000
# A command that is neither paused nor waiting for the lock must end within the scenarios' shortest gap between writers.
ACTIVE_LIMIT_TICKS = 100
STEPS = ("gate-read", "write-decision", "create-lock", "write-lock", "read-holder", "reread-holder", "take-over", "read-log",
         "write-entry", "write-newline", "sync", "reread-lock", "remove-lock", "exit")
CHECKS = ("l1-reported-is-logged", "l2-one-lock-holder", "l3-log-stays-valid", "l4-next-writer-goes-on",
          "l5-revoked-key-stays-out", "l6-unlogged-gate-fails", "l7-serial-seen-by-gate", "l7b-serial-order-in-log")
STATES = {0: "valid", 1: "INVALID", 2: "unreadable"}
# What a refused command prints, and what the checks need to know of it.
REASONS = (("is locked by another writer", "locked"), ("not a log entry", "unreadable"), ("blank line in the log", "unreadable"),
           ("refusing to append to", "invalid"), ("log.jsonl does not verify", "invalid"), ("refusing to log a record that relies", "revoked"),
           ("was revoked at entry", "revoked"), ("refusing a rolled-back layer", "rolled-back"))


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
        need(self.kind in ("kill", "pause"), f"fault {number}: {self.kind}")
        whens = [w for w in ("before", "during", "after") if w in entry]
        need(len(whens) == 1, f"fault {number} names no single moment")
        self.when, self.step = whens[0], entry[whens[0]]
        self.ticks = entry.get("ticks")
        extra = {"ticks"} if self.kind == "pause" else set()
        need(set(entry) == {"at", "kind", "node", self.when} | extra, f"fault {number} has unknown fields")
        need(self.step in STEPS, f"fault {number}: step {self.step}")
        need(self.kind == "kill" or self.when == "before", f"fault {number}: a pause comes before a step")
        need(self.when != "during" or self.step in ("write-lock", "write-entry"), f"fault {number}: nothing is during {self.step}")
        need(self.when != "after" or self.step not in ("write-decision", "exit"), f"fault {number}: after {self.step}")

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
        # Known: a trial by hand showed the whole result before the model was written.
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
        self.key_ids = {}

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

    def line(self, c):
        """The command line of one command."""
        if c.verb == "verify":
            return ["audit", "verify-log", self.log]
        if c.verb == "append":
            return ["audit", "append", self.log, "--kind", c.kind, self.path(f"record-{c.number}.json")]
        line = ["gate", "--policy", self.path("repo.toml"), "--report", self.path("report.json"), "--repo", self.dir,
                "--decision-out", self.path(f"decision-{c.number}.json"), "--log", self.log]
        if c.layer:
            public = self.path("keys", c.key, "codeproof-ed25519.pub.pem")
            line += ["--base-policy", self.path(f"{c.layer}-{c.serial}.toml"), "--layer-key", public]
        elif c.key:
            line += ["--sign-key", self.private(c.key)]
        return line

    def state(self, data, cache={}):
        """What the real `audit verify-log` says of a log with these bytes."""
        if data is None:
            return "none"
        digest = hashlib.sha256(data).hexdigest()
        if digest not in cache:
            with open(self.path("tmp", "state.jsonl"), "wb") as f:
                f.write(data)
            code, out = self.tool("audit", "verify-log", self.path("tmp", "state.jsonl"))
            need(code in STATES, f"verify-log exits {code}: {out}")
            cache[digest] = STATES[code]
        return cache[digest]


# ----------------------------------------------------------------------------------------------------------------- run


class Process:
    """One command as it ran: its events from steps.c, its end, and strace's view of it."""

    def __init__(self, command):
        self.command, self.events, self.code, self.output = command, [], None, ""
        self.started = self.ended = None
        self.wall, self.offset, self.watched = (0, 0), 0, False


def start(bench, scenario, process, faults, base, lie):
    c = process.command
    name = bench.path(f"command-{c.number}")
    env = {
        "LD_PRELOAD": bench.build["steps"],
        "CHRONOS_LOG": bench.log,
        "CHRONOS_EVENTS": name + ".events",
        "CHRONOS_READS": "verify-read" if c.verb == "verify" else "gate-read",
        "CHRONOS_FAULTS": ";".join(f.text(base) for f in faults if f.kind != "clock"),
        "CHRONOS_CLOCK": str(process.offset),
        "CODEPROOF_LOG_LOCK_WAIT_SECS": str(scenario.lock_wait * TICK_NS // 1_000_000_000),
    }
    if lie:
        env["CHRONOS_LIE"] = lie
    line = [bench.build["binary"], "--color", "never", *bench.line(c)]
    # strace slows a process down, so it watches only the commands that a fault can strike.
    process.watched = bool(env["CHRONOS_FAULTS"])
    if process.watched:
        watch = ["strace", "-f", "-ttt", "-y", "-o", name + ".strace", "-e", "trace=openat,write,fsync,unlink,statx,renameat"]
        for path in (bench.log, bench.log + ".lock", bench.path(f"decision-{c.number}.json")):
            watch += ["-P", path]
        for key, value in env.items():
            watch += ["-E", f"{key}={value}"]
        line, env = watch + line, {}
    with open(name + ".out", "wb") as out:
        return subprocess.Popen(line, cwd=bench.dir, env={**bench.env, **env}, stdin=subprocess.DEVNULL, stdout=out,
                                stderr=subprocess.STDOUT, start_new_session=True)


def read_events(path):
    """The lines of steps.c as (kind, from, to, step, result, bytes); for `struck`, the step is the fault's number."""
    events = []
    if not os.path.exists(path):
        return events
    with open(path) as f:
        for line in f:
            word, *rest = line.rstrip("\n").split(" ")
            if word == "step":
                events.append(("step", int(rest[0]), int(rest[1]), rest[2], int(rest[3]), bytes.fromhex(rest[4])))
            else:
                events.append((word, int(rest[0]), int(rest[0]), int(rest[1]), 0, b""))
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
        for kind, *_, number, _, _ in process.events:
            if kind == "struck":
                next(f for f in faults if f.number == number).struck = c.number
        if [f for f in faults if f.kind == "clock" and process.started < base + f.at * TICK_NS <= process.ended]:
            troubles.append(f"a clock was to change while command {c.number} ran; only a new process gets a new clock")


# ------------------------------------------------------------------------------------------------------- did it happen?


def in_order(processes, final):
    """All events in one order that explains every result and the log's bytes, or None.

    Events of two processes can overlap. The one that ended first goes first unless its result was impossible then: a
    lock can be created only when there is none, and the log's bytes are written in the order they have in the file.
    """
    queues = [[(e, p) for e in p.events if e[0] != "loaded"] for p in processes]
    order, lock, log = [], False, None
    while any(queues):
        heads = sorted((q for q in queues if q), key=lambda q: q[0][0][2])
        limit = heads[0][0][0][2]
        for q in heads:
            (kind, begun, _, step, result, data), _ = q[0]
            if begun > limit:
                return None
            size = -2 if log is None else len(log)
            if kind == "step":
                if step == "create-lock" and (result < 0) != lock:
                    continue
                if step in ("take-over", "remove-lock") and (result == 0) != lock:
                    continue
                if step in ("write-entry", "write-newline") and not final.startswith((log or b"") + data):
                    continue
                if step in ("gate-read", "verify-read", "read-log") and result != size:
                    continue
            break
        else:
            return None
        if kind == "step":
            if step == "create-lock" and result >= 0:
                lock = True
            elif step in ("take-over", "remove-lock"):
                lock = False
            elif step in ("write-entry", "write-newline"):
                log = (log or b"") + data
        order.append(q.pop(0))
    return order if (log or b"") == final else None


STRACE = re.compile(r"^(\d+) +(\d+\.\d+) (?:(\w+)\((.*)|(\+\+\+ .*))$")


def seen_by_strace(process, bench):
    """The steps as strace saw them, (step, time, bytes written), and how and when the process ended.

    This reads strace's file alone, so a mistake in steps.c does not repeat here."""
    steps, end, ended, held, pending = [], "unknown", 0, False, {}
    lock, log = bench.log + ".lock", bench.log
    first = "verify-read" if process.command.verb == "verify" else "gate-read"
    with open(bench.path(f"command-{process.command.number}.strace")) as f:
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
        ok = " = -1 " not in rest
        # A call that a kill cut off has no result and did not happen.
        if not re.search(r"= -?\d+", rest):
            continue
        in_lock, in_log = f'"{lock}"' in rest or f"<{lock}>" in rest, f'"{log}"' in rest or f"<{log}>" in rest
        step, size = None, 0
        if call == "openat" and in_lock:
            if "O_EXCL" in rest:
                step, held = "create-lock", held or ok
            elif held:
                step = "reread-lock"
            else:
                step = "reread-holder" if steps and steps[-1][0] == "read-holder" else "read-holder"
        elif call == "openat" and in_log and "O_APPEND" not in rest:
            step = "read-log" if held else first
        elif call == "statx" and in_log and not ok and "NOFOLLOW" not in rest:
            step = "read-log" if held else first
        elif call == "write" and (in_lock or in_log):
            size = int(re.search(r"= (\d+)", rest)[1]) if ok else 0
            step = "write-lock" if in_lock else "write-newline" if size == 1 else "write-entry"
        elif call == "fsync" and in_log:
            step = "sync"
        elif call == "unlink" and in_lock:
            step = "remove-lock" if held else "take-over"
        elif call == "renameat":
            step = "write-decision"
        if step:
            steps.append((step, at, size))
    return steps, end, ended


def witnessed(process, faults, bench):
    """What strace saw differently from what the events say, as sentences. Only for a command it watched."""
    c, wrong = process.command, []
    steps, end, ended = seen_by_strace(process, bench)
    times = [process.wall[0] / 1e9] + [s[1] for s in steps] + [ended]
    said = [e for e in process.events if e[0] == "step" and e[3] != "exit"]
    if [s[0] for s in steps] != [e[3] for e in said]:
        wrong.append(f"command {c.number}: strace saw {' '.join(s[0] for s in steps) or 'no step'}, "
                     f"the events say {' '.join(e[3] for e in said) or 'no step'}")
        return wrong
    killed = False
    for i, (kind, *_, number, _, _) in enumerate(process.events):
        if kind != "struck":
            continue
        fault = next(f for f in faults if f.number == number)
        done = [e for e in process.events[:i] if e[0] == "step"]
        at = len(done)
        if fault.kind == "pause":
            later = process.events[i + 1] if i + 1 < len(process.events) else None
            struck_step = later[3] if later and later[0] == "step" else None
            if struck_step not in (fault.step, None):
                wrong.append(f"fault {number} was to pause before {fault.step} and paused before {struck_step}")
            if struck_step:
                gap = times[at + 1] - times[at]
                if gap * 1e9 < 0.99 * fault.ticks * TICK_NS:
                    wrong.append(f"fault {number}: strace saw {gap:.2f} s before {fault.step}, not {fault.ticks * TICK_NS / 1e9} s")
            continue
        killed = True
        last = done[-1][3] if done else None
        if fault.when != "before" and last != fault.step:
            wrong.append(f"fault {number} was to kill {fault.when} {fault.step} and the last step was {last}")
        if fault.when == "before" and not could_come_next(last, fault.step, c.verb):
            wrong.append(f"fault {number} was to kill before {fault.step}, which does not come after {last}")
        if fault.when == "during" and not half(done[-1][5], fault.step):
            wrong.append(f"fault {number}: {fault.step} was written whole")
    if killed != (end == "killed by SIGKILL"):
        wrong.append(f"command {c.number}: strace says {end}, the events say {'killed' if killed else 'not killed'}")
    return wrong


def half(data, step):
    """Whether these bytes are only the beginning of a lock's line or of an entry."""
    if step == "write-lock":
        return not data.endswith(b"\n")
    try:
        json.loads(data)
        return False
    except ValueError:
        return True


# What can follow each step of an append or a gate, from CodeProof's source at the pin.
NEXT = {
    None: ("gate-read", "create-lock", "verify-read"),
    "gate-read": ("write-decision", "exit"),
    "write-decision": ("create-lock",),
    "create-lock": ("write-lock", "read-holder"),
    "read-holder": ("reread-holder", "create-lock", "exit"),
    "reread-holder": ("take-over", "create-lock"),
    "take-over": ("create-lock",),
    "write-lock": ("read-log",),
    "read-log": ("write-entry", "reread-lock"),
    "write-entry": ("write-newline",),
    "write-newline": ("sync",),
    "sync": ("reread-lock",),
    "reread-lock": ("remove-lock", "exit"),
    "remove-lock": ("exit",),
    "verify-read": ("exit",),
    "exit": (),
}


def could_come_next(last, step, verb):
    if last is None:
        return step == {"gate": "gate-read", "append": "create-lock", "verify": "verify-read"}[verb]
    return step in NEXT[last]


def doubts(scenario, bench, processes, final, order):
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
        steps = [e for e in p.events if e[0] == "step"]
        for before, e in zip([None] + steps, steps):
            last = before[3] if before else None
            if not could_come_next(last, e[3], c.verb):
                out.append(f"command {c.number}: {e[3]} after {last} is not in the source")
        killed = any(e[0] == "struck" and scenario.faults[e[3] - 1].kind == "kill" for e in p.events)
        if killed != (p.code == -signal.SIGKILL):
            out.append(f"command {c.number} ended with {p.code}, the events say {'killed' if killed else 'not killed'}")
        if not killed and (not steps or steps[-1][3] != "exit"):
            out.append(f"command {c.number} has no last step")
        if p.watched:
            out += witnessed(p, scenario.faults, bench)
        paused = sum(f.ticks for f in scenario.faults if f.kind == "pause" and f.struck == c.number) * TICK_NS
        tries = [e for e in steps if e[3] == "create-lock"]
        waited = tries[-1][1] - tries[0][1] if len(tries) > 1 else 0
        if p.code != 0 and reason(p) == "locked":
            waited = steps[-1][1] - tries[0][1]
        # A pause while waiting is in both.
        active = (p.ended - p.started - max(paused, waited) if paused and waited else p.ended - p.started - paused - waited) / TICK_NS
        if active > ACTIVE_LIMIT_TICKS and not (paused and waited):
            out.append(f"command {c.number} was busy for {active:.0f} ticks, more than {ACTIVE_LIMIT_TICKS}")
        for e in steps:
            if e[3] == "write-entry" and not half(e[5], "write-entry"):
                stamp = json.loads(e[5])["appended_at"]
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
    """The checks l1 to l7b on one ordered run, as Chronos defines them. Whether a log verifies is asked of CodeProof."""

    def __init__(self, bench, scenario, processes, order):
        self.bench, self.processes = bench, {p.command.number: p for p in processes}
        self.seen, self.failed = dict.fromkeys(CHECKS, 0), {check: [] for check in CHECKS}
        self.lines, self.ended_line, self.bytes = [], True, None
        self.holding, self.lock = set(), None
        self.exited, self.killed, self.reported = set(), set(), set()
        self.read_as, self.left_as, self.seen_by_gate = {}, {}, {}
        self.succeeded = self.refused = self.takeovers = 0
        self.unknown = []
        for event, process in order:
            if event[0] == "step":
                self.step(process.command, event[3], event[4], event[5])
            elif scenario.faults[event[3] - 1].kind == "kill":
                self.killed.add(process.command.number)
                self.holding.discard(process.command.number)

    def saw(self, check):
        self.seen[check] += 1

    def fail(self, check, message):
        self.failed[check].append(message)

    def entries(self):
        """The commands whose entries are alone and whole on a line, in the log's order."""
        return [line[0][0] for line in self.lines if len(line) == 1 and line[0][1]]

    def highest(self, commands, c):
        same = [o for o in commands if o.kind == "decision" and o.layer and (o.layer, o.key) == (c.layer, c.key)]
        return max(same, key=lambda o: o.serial, default=None) if c.layer else None

    def still_logged(self):
        for number in sorted(self.reported):
            times = sum(o.number == number for o in self.entries())
            if times != 1:
                self.fail(CHECKS[0], f"command {number} reported success and is {times} entries of the log")
                self.reported.discard(number)

    def step(self, c, step, result, data):
        n = c.number
        if step == "gate-read":
            self.seen_by_gate[n] = self.highest(self.entries(), c)
        elif step == "create-lock" and result >= 0:
            self.saw(CHECKS[1])
            if self.holding:
                self.fail(CHECKS[1], f"command {n} takes the lock while command {min(self.holding)} holds it")
            self.holding.add(n)
            self.lock = n
        elif step in ("take-over", "remove-lock"):
            if result == 0 and self.lock is not None:
                owner, self.lock = self.lock, None
                if owner != n and owner not in self.exited | self.killed:
                    self.fail(CHECKS[1], f"command {n} removes the lock of command {owner}, which is still running")
                self.takeovers += owner in self.killed
            if step == "remove-lock":
                self.holding.discard(n)
        elif step == "reread-lock" and self.lock != n:
            self.holding.discard(n)
        elif step == "read-log":
            self.read_as[n] = self.bench.state(self.bytes)
        elif step == "write-entry":
            self.entry(c, data)
        elif step == "write-newline":
            if self.ended_line:
                self.lines.append([])
            self.ended_line, self.bytes = True, (self.bytes or b"") + data
            self.left_as[n] = self.bench.state(self.bytes)
            self.still_logged()
        elif step == "exit":
            self.exit(c)

    def entry(self, c, data):
        whole = not half(data, "write-entry")
        if whole:
            self.fixture(c, json.loads(data))
            earlier = self.entries()
            revoking = [o for o in earlier if o.kind == "revocation"]
            if c.key and revoking:
                self.saw(CHECKS[4])
            before = next((o for o in revoking if o.key == c.key and c.kind != "revocation"), None)
            if before:
                self.fail(CHECKS[4], f"command {c.number} relies on key {c.key}, which command {before.number} revoked before")
            for check, other in ((CHECKS[6], self.seen_by_gate.get(c.number)), (CHECKS[7], self.highest(earlier, c))):
                if c.verb == "gate" and other:
                    self.saw(check)
                    if other.serial > c.serial:
                        self.fail(check, f"command {c.number} logs serial {c.serial} after {other.serial} by command {other.number}")
        if self.ended_line:
            self.lines.append([])
        self.lines[-1].append((c, whole))
        self.ended_line, self.bytes = False, (self.bytes or b"") + data
        self.still_logged()

    def fixture(self, c, entry):
        """The record must rely on the key and the layer that the scenario gives it."""
        record = json.loads(entry["record"])
        layers = [(l["name"], l["key_id"], l["serial"]) for l in record.get("policy", {}).get("layers", [])]
        keys = {record.get("key_id"), record.get("signature", {}).get("key_id"), *record.get("revoked_key_ids", [])}
        keys = (keys | {l[1] for l in layers}) - {None}
        wanted = {self.bench.key_ids[c.key]} if c.key else set()
        if keys != wanted or layers != ([(c.layer, self.bench.key_ids[c.key], c.serial)] if c.layer else []):
            self.unknown.append(f"command {c.number} logged a record with keys {sorted(keys)} and layers {layers}")

    def exit(self, c):
        n, process = c.number, self.processes[c.number]
        self.exited.add(n)
        self.holding.discard(n)
        if c.verb == "verify":
            return
        code, why = process.code, reason(process)
        if c.verb == "gate":
            self.saw(CHECKS[5])
            if code in (0, 3) and not any(o.number == n for o in self.entries()):
                self.fail(CHECKS[5], f"command {n}, a gate, exits {code} and its decision is no entry of the log")
        if self.killed:
            self.saw(CHECKS[3])
        if code != 2:
            self.succeeded += 1
            self.saw(CHECKS[0])
            self.reported.add(n)
            self.still_logged()
            if self.read_as.get(n) in ("none", "valid"):
                self.saw(CHECKS[2])
                if self.left_as.get(n) != "valid":
                    self.fail(CHECKS[2], f"command {n} reports success on a log that verified and was then {self.left_as.get(n)}")
            return
        self.refused += 1
        if why is None:
            self.unknown.append(f"command {n} exits 2 for a reason this harness does not know")
        elif why == "revoked":
            self.saw(CHECKS[4])
        elif why == "rolled-back":
            self.saw(CHECKS[6])
        elif why == "locked" and self.lock in self.killed:
            self.fail(CHECKS[3], f"command {n} cannot take the lock that command {self.lock} left when it was killed")
        elif why == "unreadable":
            bad = [o.number for line in self.lines if len(line) != 1 or not line[0][1] for o, _ in line if o.number in self.killed]
            if bad:
                self.fail(CHECKS[3], f"command {n} cannot read the log after what command {bad[0]} left when it was killed")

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
    final = b""
    if os.path.exists(bench.log):
        with open(bench.log, "rb") as f:
            final = f.read()
    started = [p for p in processes.values() if p.ended]
    order = in_order(started, final)
    troubles += doubts(scenario, bench, started, final, order)
    checks = Checks(bench, scenario, started, order) if order is not None else None
    if checks:
        troubles += checks.unknown
    result = outcome(scenario, processes, bench, final)
    return scenario, processes, checks, troubles, result


def outcome(scenario, processes, bench, final):
    """`1:0 2:killed log:valid 0,1`: each command's exit status, what verify-log says at the end, the entries' numbers."""
    parts, numbers = [], []
    for c in scenario.commands:
        code = processes[c.number].code
        parts.append(f"{c.number}:{'-' if code is None else 'killed' if code == -signal.SIGKILL else code}")
    written = [(e[2], e[5]) for p in processes.values() for e in p.events if e[0] == "step" and e[3] == "write-entry"]
    for _, data in sorted(written, key=lambda w: final.find(w[1])):
        if not half(data, "write-entry"):
            numbers.append(str(json.loads(data)["seq"]))
    parts.append(f"log:{bench.state(final if os.path.exists(bench.log) else None)}")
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
                     "dead_locks_removed": checks.takeovers, "log_lines": len(checks.lines)}
    return {
        "schema": "chronos-observation/1",
        "evidence_class": "implementation test (CodeProof, local host)",
        "name": f"{scenario.name}-run-{number}",
        "system": {"name": "codeproof", "revision": build["revision"]},
        "harness": {"name": "codeproof tests/chronos-log", "revision": build["harness_revision"]},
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
    need(build["revision"] == PIN, f"the build is of {build['revision']}, not of {PIN}")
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
