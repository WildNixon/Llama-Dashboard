"""The rig the G1 to G8 lanes share: it builds and starts the real programs, talks to them, records what was seen,
and turns the record into a verdict word. Written by the independent grader from the contracts alone.

A lane drives behaviours and writes one line per check into <run folder>/checks.jsonl:

    {"kind": "check", "unit": "G2-START", "what": "...", "op": "eq", "expected": ..., "seen": ...}

Whether a check holds is not decided while driving: evaluate() works it out from `op`, `expected` and `seen`, so a
run folder can be graded again. Other kinds: "control" (a check that must NOT hold), "blocked" (this machine lacks
something outside the programs), "crash" (the lane's own code broke) and "note".

A unit holds when every one of its checks holds. The units are registered in gym/prereg/<lane>.json.

    VOID       the instrument broke: a control held, the self-check failed, the lane's code crashed, a unit nobody
               registered, or a counted run on the Python stand-in
    FAIL       a P0 unit was driven and did not hold
    STARVED    no P0 unit failed, but some could not be driven, and the rows say why (no build, no tool)
    MEASURING  some registered units were not driven (GYM_ONLY picked a part)
    MARGINAL   every P0 unit holds and a P1 unit does not
    PASS       every registered unit holds
SATURATED is never used: a behaviour check has no scale to be pinned on.
"""
from __future__ import annotations

import atexit
import contextlib
import hashlib
import http.client
import json
import os
import random
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.parse
import uuid

LANES_DIR = os.path.dirname(os.path.abspath(__file__))
GYM = os.path.dirname(LANES_DIR)
CHECKS = "checks.jsonl"
MARK = "GYM_RIG_MARK"      # which world a program belongs to
RUNNER = "GYM_RIG_RUNNER"  # which runner started it: its process number and when that process began
BUILDS = ("b9524", "b13681")
MIB = 1048576
SCENARIO_S = {"heavy": 3600}  # a scenario's longest time, by its function's name; 420 s for the rest


# ------------------------------------------------------------------------------------------ judging, pure code

def _num(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool)


def _same(a, b):
    """Equal, and a bool is never a number: True is not 1."""
    if isinstance(a, bool) != isinstance(b, bool):
        return False
    if isinstance(a, (list, tuple)) and isinstance(b, (list, tuple)):
        return len(a) == len(b) and all(_same(x, y) for x, y in zip(a, b))
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(_same(a[k], b[k]) for k in a)
    return a == b


OPS = {
    "eq": lambda e, s: _same(e, s),
    "ne": lambda e, s: not _same(e, s),
    "le": lambda e, s: _num(s) and s <= e,
    "ge": lambda e, s: _num(s) and s >= e,
    "in": lambda e, s: any(_same(x, s) for x in e),                 # what was seen is one of the expected
    "has": lambda e, s: s is not None and e in s,                   # what was seen contains the expected
    "hasi": lambda e, s: isinstance(s, str) and e.lower() in s.lower(),
    "near": lambda e, s: _num(s) and abs(s - e[0]) <= e[1],         # expected = [value, tolerance]
}


def wrong(op, expected):
    """An expected value that no honest answer meets, for the self-check on every row of a run."""
    if op == "ne":
        return None
    if op in ("le", "ge"):
        return float("-inf") if op == "le" else float("inf")
    if op == "near":
        return [expected[0] + 10 * abs(expected[1]) + 1e9, expected[1]]
    if op == "in":
        return ["\x00no such value"]
    return "\x00no such value"


def holds(row):
    try:
        return bool(OPS[row["op"]](row["expected"], row["seen"]))
    except (TypeError, KeyError, IndexError):
        return False


def selfcheck():
    """True answers must hold and wrong ones must not, for every operator."""
    plants = [("eq", 3, 3, 4), ("eq", True, True, 1), ("eq", [1, {"a": None}], [1, {"a": None}], [1, {"a": 0}]), ("ne", 3, 4, 3),
              ("le", 5, 5, 5.01), ("ge", 5, 5, 4.99), ("in", ["a", "b"], "b", "c"), ("has", "x", ["x"], ["y"]),
              ("has", "x", "axb", None), ("hasi", "In Use", "port in use", "free"), ("near", [10, 0.5], 10.5, 10.6),
              ("le", 5, 1, None)]
    return ["self-check: %s judges %r against %r wrongly" % (op, s, e) for op, e, good, bad in plants
            for s, want in ((good, True), (bad, False)) if holds({"op": op, "expected": e, "seen": s}) is not want]


def short(v, n=400):
    t = v if isinstance(v, str) else json.dumps(v, default=str)
    return t if len(t) <= n else t[:n] + "... (%d characters)" % len(t)


def tell(row):
    rel = {"eq": "", "ne": "anything but ", "le": "at most ", "ge": "at least ", "in": "one of ", "has": "something containing ",
           "hasi": "text containing ", "near": "[value, tolerance] "}[row["op"]]
    return "%s: expected %s%s, saw %s" % (row["what"], rel, short(row["expected"]), short(row["seen"]))


def read_json(path, default=None):
    try:
        with open(path, encoding="utf-8") as fh:
            return json.load(fh)
    except (OSError, ValueError):
        return default


def load_prereg(lane):
    return read_json(os.path.join(GYM, "prereg", lane + ".json"), {}) or {}


def load_run(run_dir):
    rows, found = [], False
    try:
        with open(os.path.join(run_dir, CHECKS), encoding="utf-8") as fh:
            found = True
            for line in fh:
                if line.strip():
                    try:
                        rows.append(json.loads(line))
                    except ValueError:
                        rows.append({"kind": "crash", "unit": None, "what": "an unreadable line in " + CHECKS})
    except OSError:
        pass
    return {"dir": run_dir, "manifest": read_json(os.path.join(run_dir, "manifest.json"), {}) or {}, "rows": rows, "found": found}


def evaluate(run, prereg, version):
    """The verdict on a run: a pure function of the run folder and the prereg."""
    m, rows = run["manifest"], run["rows"]
    facts = m.get("collect") if isinstance(m.get("collect"), dict) else {}
    units = {u["id"]: u for u in prereg.get("units") or []}
    void = selfcheck()
    if not units:
        void.append("the prereg registers no units")
    if not run["found"]:
        void.append("the run folder has no " + CHECKS)
    if m.get("mode") == "counted" and facts.get("stand_in"):
        void.append("the run drove the Python stand-in, not the programs under test")
    checks = [r for r in rows if r.get("kind") == "check"]
    for r in rows:
        if r.get("kind") == "crash":
            void.append("the lane's own code broke in %s: %s" % (r.get("unit"), short(r.get("what"), 300)))
    for uid in sorted({str(r.get("unit")) for r in checks} - set(units)):
        void.append("checks for %s, which the prereg does not register" % uid)
    for r in checks:
        if r["op"] != "ne" and holds(dict(r, expected=wrong(r["op"], r["expected"]))):
            void.append("self-check: '%s' would hold against a wrong expected value" % r["what"])
    controls = {}
    for r in rows:
        if r.get("kind") == "control":
            controls.setdefault(r["what"], []).append(holds(r))
    for name, held in controls.items():
        if any(held):
            void.append("control '%s' held, and it must not: this lane cannot tell right from wrong" % name)
    absent = [] if facts.get("partial") else [c for c in prereg.get("live_controls") or [] if c not in controls]

    blocked = {r["unit"]: r["what"] for r in rows if r.get("kind") == "blocked"}
    state, misses = {}, {}
    for uid in units:
        mine = [r for r in checks if r["unit"] == uid]
        bad = [tell(r) for r in mine if not holds(r)]
        if bad:
            state[uid], misses[uid] = "fails", bad
        elif uid in blocked:
            state[uid] = "blocked"
        else:
            state[uid] = "holds" if mine else "not driven"
    need = [u for u in units if not units[u].get("optional")]
    failed = [u for u in units if state[u] == "fails"]
    failed_p0 = [u for u in failed if units[u].get("p", "P0") == "P0"]
    cannot = [u for u in need if state[u] == "blocked"]
    undriven = [u for u in need if state[u] == "not driven"]
    driven = [u for u in units if state[u] in ("holds", "fails")]
    good = [u for u in units if state[u] == "holds"]
    brief = lambda us: "; ".join("%s: %s" % (u, short(misses[u][0], 500)) for u in us)  # noqa: E731
    if absent and not failed_p0 and not cannot:  # a program that fails too early for a control is a FAIL, not a broken instrument
        void.append("control%s did not run: %s" % ("" if len(absent) == 1 else "s", ", ".join(absent)))
    if void:
        word, why = "VOID", "; ".join(void[:6])
    elif failed_p0:
        word, why = "FAIL", "%d of %d driven behaviours do not hold. %s" % (len(failed), len(driven), brief(failed))
    elif cannot:
        word, why = "STARVED", "could not be driven here: " + "; ".join("%s (%s)" % (u, blocked[u]) for u in cannot)
    elif undriven:
        word, why = "MEASURING", "%d of %d registered behaviours were driven; not yet: %s" % (len(driven), len(need), ", ".join(undriven))
    elif failed:
        word, why = "MARGINAL", "every P0 behaviour holds; a P1 one does not. " + brief(failed)
    else:
        word, why = "PASS", "all %d registered behaviours hold (%d checks), and %d controls failed as they must" % (len(good), len(checks), len(controls))
    return {"lane": m.get("lane") or prereg.get("lane"), "grader": version, "run_id": m.get("run_id") or os.path.basename(run["dir"]),
            "verdict": word, "why": why, "n": 0 if word == "VOID" else len(driven),
            "headline": round(100.0 * len(good) / len(units), 1) if units else None, "bar": 100.0, "min_n": len(need),
            "units": state, "misses": misses, "blocked": blocked, "controls": {k: not any(v) for k, v in controls.items()}, "controls_absent": absent, "void": void,
            "skipped_optional": [u for u in units if units[u].get("optional") and state[u] in ("blocked", "not driven")],
            "notes": [r["what"] for r in rows if r.get("kind") == "note"], "stand_in": bool(facts.get("stand_in"))}


def honest_grade(result, run_dir, prereg):
    lane = result["lane"]
    out = ["# %s honest grade: %s" % (lane, result["run_id"]), "",
           "1. **Verdict: %s.** %s" % (result["verdict"], result["why"]),
           "2. **Headline:** %s%% of the registered behaviours hold (%d driven). The bar is every one; the number is only for the chart."
           % (result["headline"], result["n"]), "3. **What did not hold:**%s" % ("" if result["misses"] else " nothing.")]
    for u, bad in result["misses"].items():
        out += ["   - %s: %s" % (u, short(b, 600)) for b in bad[:6]] + (["   - %s: %d more" % (u, len(bad) - 6)] if len(bad) > 6 else [])
    out += ["4. **Ceiling:** these are yes-or-no behaviours on a stand-in for llama-server. A PASS says nothing about a real card, Windows or real models.",
            "5. **Exercised:** controls %s. Not driven: %s." % (", ".join("%s (%s)" % (k, "failed as it must" if v else "HELD") for k, v in result["controls"].items()) or "none",
                                                               ", ".join(u for u, s in result["units"].items() if s in ("blocked", "not driven")) or "none"),
            "   Controls that could not run because the program failed first: %s." % (", ".join(result["controls_absent"]) or "none"),
            "   Not covered by this lane: %s" % " ".join(prereg.get("not_covered") or ["nothing listed."]),
            "6. **Evidence:** run `%s` (%s); prereg `gym/prereg/%s.json`." % (run_dir, CHECKS, lane),
            "7. **Rollback:** this lane deploys nothing.", ""]
    return "\n".join(out)


# ------------------------------------------------------------------------------------------ recording

class Miss(Exception):
    """The program did not do what was expected. Becomes a failed check, never a crash of the lane."""

    def __init__(self, what, expected, seen):
        super().__init__("%s: expected %s, saw %s" % (what, short(expected), short(seen)))
        self.what, self.expected, self.seen = what, expected, seen


class J(dict):
    """A JSON object from a program: a missing field is the program's miss, not a crash."""

    def __missing__(self, key):
        raise Miss("field '%s' in an answer" % key, "present", "absent; the fields are %s" % sorted(self))


def parse(data):
    try:
        return json.loads(data, object_pairs_hook=J)
    except (ValueError, TypeError):
        return None


class Run:
    def __init__(self, run_dir, bins, only=None):
        self.dir, self.bins, self.only = run_dir, bins, only
        self.lock, self.local, self.worlds, self.driven = threading.Lock(), threading.local(), [], set()
        open(os.path.join(run_dir, CHECKS), "a").close()

    def row(self, kind, what, **kw):
        r = dict({"kind": kind, "unit": kw.pop("unit", None) or getattr(self.local, "unit", None), "what": what, "t": round(time.time(), 3)}, **kw)
        with self.lock, open(os.path.join(self.dir, CHECKS), "a", encoding="utf-8") as fh:
            fh.write(json.dumps(r, default=str) + "\n")
        return r

    def check(self, what, op, expected, seen, unit=None):
        return holds(self.row("check", what, op=op, expected=expected, seen=seen, unit=unit))

    def need(self, what, op, expected, seen):
        """A check the rest of the unit depends on."""
        if not self.check(what, op, expected, seen):
            raise Stop()

    def control(self, name, op, expected, seen, truth=None):
        """A comparison that must NOT hold. With `truth`, what the program gave is used only where it is right: a
        program that is itself wrong must read FAIL, not VOID."""
        self.row("control", name, op=op, expected=expected, seen=seen if truth is None or _same(seen, truth) else truth)

    def note(self, text):
        self.row("note", text)

    def blocked(self, unit, why):
        self.row("blocked", why, unit=unit)

    def wants(self, unit):
        return not self.only or any(unit.startswith(o) for o in self.only)

    @contextlib.contextmanager
    def unit(self, uid):
        """Drive one behaviour. A Miss inside is a failed check; the scenario goes on with the next unit."""
        before, self.local.unit = getattr(self.local, "unit", None), uid
        self.driven.add(uid)
        t0 = time.time()
        try:
            yield
        except Stop:
            pass
        except Miss as e:
            self.row("check", e.what, op="eq", expected=e.expected, seen=e.seen if not _same(e.seen, e.expected) else "not that")
        except Exception as e:  # noqa: BLE001
            at = " <- ".join("%s:%d %s" % (os.path.basename(f.filename), f.lineno, (f.line or "")[:120]) for f in reversed(traceback.extract_tb(e.__traceback__)))
            if isinstance(e, (StopIteration, IndexError)) or (isinstance(e, TypeError) and "NoneType" in str(e)):
                # A null, an empty list or no matching item where the contract promises a value: the program's miss.
                self.row("check", "a value the program should have given", op="eq", expected="there", seen="missing (%s %s) at %s" % (type(e).__name__, e, at))
            else:  # the lane's own bug: VOID, never a FAIL
                self.row("crash", "%s: %s | %s" % (type(e).__name__, e, at))
        finally:
            self.row("time", "%.1f s" % (time.time() - t0))
            self.local.unit = before

    def world(self, name, **kw):
        w = World(self, name, **kw)
        with self.lock:
            self.worlds.append(w)
        return w

    def scenarios(self, fns):
        """Run independent scenarios at the same time. A Miss outside a unit fails the units the scenario names."""
        def go(fn, units):
            try:
                fn(self)
            except (Miss, Stop) as e:
                for u in [u for u in units if u not in self.driven]:
                    self.row("check", "the set-up of this behaviour", unit=u, op="eq", expected="works", seen=str(e))
            except Exception as e:  # noqa: BLE001
                self.row("crash", "%s: %s\n%s" % (type(e).__name__, e, traceback.format_exc()[-900:]), unit=fn.__name__)
        todo = [(fn, [u for u in units if self.wants(u)]) for fn, units in fns]
        ts = [threading.Thread(target=go, args=x, daemon=True, name=x[0].__name__) for x in todo if x[1]]
        t0 = time.time()
        try:
            [t.start() for t in ts]
            for t in ts:
                t.join(max(0, t0 + SCENARIO_S.get(t.name, 420) - time.time()))
                if t.is_alive():
                    self.row("crash", "scenario %s did not end in its time" % t.name)
        finally:
            for w in list(self.worlds):
                w.close()


class Stop(Exception):
    """A check that the rest of the unit needs did not hold. It is already on record."""


def wait(fn, timeout, what, every=0.1):
    """fn() until it is truthy. A Miss inside fn counts as 'not yet'."""
    end, last = time.time() + timeout, None
    while True:
        try:
            got = fn()
            if got:
                return got
            last = got if last is None or got is not None else last
        except Miss as e:
            last = str(e)
        if time.time() >= end:
            raise Miss(what, "within %g s" % timeout, "not within %g s; the last reading was %s" % (timeout, short(last)))
        time.sleep(every)


def together(*fns):
    """Run functions at the same time and return their results in order. The first error is raised."""
    out, errs = [None] * len(fns), []

    def go(i, fn):
        try:
            out[i] = fn()
        except BaseException as e:  # noqa: BLE001
            errs.append(e)
    ts = [threading.Thread(target=go, args=x, daemon=True) for x in enumerate(fns)]
    [t.start() for t in ts]
    [t.join(300) for t in ts]
    if errs:
        raise errs[0]
    return out


# ------------------------------------------------------------------------------------------ http

class Resp:
    def __init__(self, status, headers, body, t0, t1, error=""):
        self.status, self.headers, self.body, self.t0, self.t1, self.error = status, headers, body, t0, t1, error
        self.json = parse(body)

    @property
    def text(self):
        return self.body.decode("utf-8", "replace")

    def obj(self, what="the answer"):
        if not isinstance(self.json, dict):
            raise Miss(what, "a JSON object", "HTTP %s %s %s" % (self.status, self.error, short(self.text)))
        return self.json


def call(method, url, body=None, headers=None, timeout=60):
    """One request. status 0 means no connection, a time-out or a cut answer."""
    u = urllib.parse.urlsplit(url)
    data = body if isinstance(body, (bytes, type(None))) else json.dumps(body).encode()
    h = {"Content-Type": "application/json"} if data is not None else {}
    h.update(headers or {})
    t0 = time.time()
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=timeout)
    try:
        c.request(method, u.path + ("?" + u.query if u.query else ""), data, h)
        r = c.getresponse()
        b = r.read()
        return Resp(r.status, {k.lower(): v for k, v in r.getheaders()}, b, t0, time.time())
    except (OSError, http.client.HTTPException) as e:
        return Resp(0, {}, b"", t0, time.time(), "%s: %s" % (type(e).__name__, e))
    finally:
        c.close()


def leave(url, body, headers=None, after=0.05):
    """Send a POST and hang up without reading the answer."""
    u = urllib.parse.urlsplit(url)
    data = json.dumps(body).encode()
    head = {"Host": u.netloc, "Content-Type": "application/json", "Content-Length": str(len(data)), **(headers or {})}
    with socket.create_connection((u.hostname, u.port), timeout=5) as s:
        s.sendall(("POST %s HTTP/1.1\r\n%s\r\n\r\n" % (u.path, "\r\n".join("%s: %s" % x for x in head.items()))).encode() + data)
        time.sleep(after)


class Gen(dict):
    __getattr__ = dict.__getitem__


def generate(url, body, headers=None, timeout=120, cut=None):
    """A generation, streamed when body['stream']. cut=k closes the connection after k pieces of output.
    Gives status, task (the fake's X-Fake-Task), text, pieces, first (time of the first piece), t0, t1, raw, gaps."""
    u = urllib.parse.urlsplit(url)
    g = Gen(status=0, task=None, text="", pieces=0, first=None, t0=time.time(), t1=None, raw=b"", cut=False, headers={}, json=None, error="")
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=timeout)
    try:
        c.request("POST", u.path, json.dumps(body).encode(), dict({"Content-Type": "application/json"}, **(headers or {})))
        r = c.getresponse()
        g.update(status=r.status, headers={k.lower(): v for k, v in r.getheaders()})
        t = g.headers.get("x-fake-task")
        g["task"] = int(t) if t and t.lstrip("-").isdigit() else None
        if not body.get("stream") or r.status != 200:
            g["raw"] = r.read()
            g["json"] = parse(g.raw)
            if isinstance(g.json, dict) and r.status == 200:
                g["text"] = text_of(g.json)
        else:
            while True:
                line = r.readline()
                if not line:
                    break
                g["raw"] += line
                if line.startswith(b"data:"):
                    d = parse(line[5:])
                    piece = text_of(d) if isinstance(d, dict) else ""
                    if piece:
                        g["first"] = g.first or time.time()
                        g["pieces"] += 1
                        g["text"] += piece
                        if cut and g.pieces >= cut:
                            g["cut"] = True
                            break
    except (OSError, http.client.HTTPException, AttributeError) as e:
        g["error"] = "%s: %s" % (type(e).__name__, e)
    finally:
        with contextlib.suppress(Exception):
            c.sock and c.sock.shutdown(socket.SHUT_RDWR)
        c.close()
    g["t1"] = time.time()
    return g


def text_of(d):
    if d.get("content") is not None:
        return d.get("content") or ""
    ch = (d.get("choices") or [{}])[0]
    return (ch.get("text") if ch.get("text") is not None else ((ch.get("message") or ch.get("delta") or {}).get("content"))) or ""


def sse(url, seconds, want=None):
    """[(event, data, time)] of a server-sent event stream, read for some seconds."""
    u = urllib.parse.urlsplit(url)
    out, end = [], time.time() + seconds
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=seconds)
    try:
        c.request("GET", u.path)
        r = c.getresponse()
        name = "message"
        while time.time() < end:
            line = r.readline().decode("utf-8", "replace")
            if not line:
                break
            line = line.rstrip("\r\n")
            if line.startswith("event:"):
                name = line[6:].strip()
            elif line.startswith("data:"):
                out.append((name, parse(line[5:]), time.time()))
            elif not line:
                name = "message"
    except (OSError, http.client.HTTPException):
        pass
    finally:
        c.close()
    return out


# ------------------------------------------------------------------------------------------ processes and ports

_ports, _ports_lock = set(), threading.Lock()


def free_port():
    """A port below the range the system hands out by itself, so a model's own port cannot take it."""
    with _ports_lock:
        while True:
            p = random.SystemRandom().randrange(18200, 31000)
            if p in _ports:
                continue
            with socket.socket() as s:
                try:
                    s.bind(("127.0.0.1", p))
                except OSError:
                    continue
            _ports.add(p)
            return p


def port_open(port):
    with socket.socket() as s:
        s.settimeout(0.5)
        return s.connect_ex(("127.0.0.1", port)) == 0


def marked(mark):
    """{pid: command line} of every live process that carries this mark in its environment."""
    out, want = {}, ("%s=%s" % (MARK, mark)).encode()
    for d in os.listdir("/proc"):
        if d.isdigit() and int(d) != os.getpid():
            try:
                with open("/proc/%s/environ" % d, "rb") as fh:
                    if want not in fh.read().split(b"\0"):
                        continue
                with open("/proc/%s/cmdline" % d, "rb") as fh:
                    out[int(d)] = fh.read().replace(b"\0", b" ").decode("utf-8", "replace").strip()
            except OSError:
                pass
    return out


def alive(pid):
    try:
        with open("/proc/%d/stat" % pid) as fh:
            return fh.read().rsplit(")", 1)[1].split()[0] not in ("Z", "X")
    except (OSError, IndexError, TypeError):
        return False


def began(pid):
    """When a process began, in ticks since the machine's start: with the number, one process and no later one."""
    try:
        with open("/proc/%d/stat" % pid) as fh:
            return fh.read().rsplit(")", 1)[1].split()[19]
    except (OSError, IndexError):
        return None


def runner_tag():
    return "%d:%s" % (os.getpid(), began(os.getpid()))


def started_by_rig():
    """{pid: runner tag} of every live program that some runner of this rig started. Others are never looked at twice."""
    out, key = {}, (RUNNER + "=").encode()
    for d in os.listdir("/proc"):
        if d.isdigit() and int(d) != os.getpid():
            try:
                with open("/proc/%s/environ" % d, "rb") as fh:
                    tag = next((x[len(key):] for x in fh.read().split(b"\0") if x.startswith(key)), None)
            except OSError:
                continue
            if tag:
                out[int(d)] = tag.decode("ascii", "replace")
    return out


def orphaned(tag):
    pid, _, at = tag.partition(":")
    return not pid.isdigit() or not alive(int(pid)) or began(int(pid)) != at


def end_programs(which, rounds=40):
    """End the rig's programs whose runner tag passes `which`. Returns how many there were."""
    n = set()
    for _ in range(rounds):
        left = [p for p, tag in started_by_rig().items() if which(tag) and alive(p)]
        if not left:
            break
        n.update(left)
        for p in left:
            for sig in (signal.SIGKILL, signal.SIGCONT):
                with contextlib.suppress(OSError):
                    os.kill(p, sig)
        time.sleep(0.05)
    return len(n)


_guarded = []


def guard():
    """Called before anything is started: clear away what a runner that is gone left behind, and see to it that this
    runner ends its own programs however it ends. Only SIGKILL gets past that, and then the next start clears up."""
    if _guarded or threading.current_thread() is not threading.main_thread():
        return
    _guarded.append(True)
    n = end_programs(orphaned)
    if n:
        print("cleared away %d programs of a runner that is gone" % n, flush=True)
    mine = runner_tag()
    atexit.register(end_programs, lambda tag: tag == mine)

    def stop(sig, frame):
        for x in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
            signal.signal(x, signal.SIG_IGN)
        end_programs(lambda tag: tag == mine)
        signal.signal(sig, signal.SIG_DFL)
        if sig == signal.SIGINT:
            raise KeyboardInterrupt()  # gym/run.py answers it with exit code 130
        os.kill(os.getpid(), sig)
    for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(sig, stop)


def end_all(mark):
    for _ in range(50):
        left = marked(mark)
        if not left:
            return
        for p in left:
            for s in (signal.SIGKILL, signal.SIGCONT):
                with contextlib.suppress(OSError):
                    os.kill(p, s)
        time.sleep(0.05)


def run_command(cmd, cwd, log_path, timeout, env=None):
    """(exit code or None, output). Its whole process group ends with it."""
    env = dict(os.environ if env is None else env, **{RUNNER: runner_tag()})
    with open(log_path, "wb") as fh:
        try:
            p = subprocess.Popen(cmd, cwd=cwd, stdout=fh, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=env, start_new_session=True)
        except OSError as e:
            return None, str(e)
        try:
            rc = p.wait(timeout)
        except subprocess.TimeoutExpired:
            rc = None
        finally:
            with contextlib.suppress(OSError):
                os.killpg(p.pid, signal.SIGKILL)
            p.wait()
    with open(log_path, encoding="utf-8", errors="replace") as fh:
        return rc, fh.read() + ("" if rc is not None else "\n(stopped after %d s)" % timeout)


# ------------------------------------------------------------------------------------------ the programs

class Bins:
    """Where the programs are. `stand_in` is true for the Python ones the selftest uses."""

    def __init__(self, root, dash, fake, stand_in=False, bug="", lab=None, samples=None):
        self.root, self.dash, self.fake, self.stand_in, self.bug, self.lab, self.samples = root, dash, fake, stand_in, bug, lab, samples


def newest_source(root):
    newest = 0.0
    for top in ("crates", "Cargo.toml", "Cargo.lock", "index.html", ".cargo"):
        p = os.path.join(root, top)
        if os.path.isfile(p):
            newest = max(newest, os.path.getmtime(p))
        for d, dirs, files in os.walk(p):
            dirs[:] = [x for x in dirs if x not in ("target", "dist", "node_modules")]
            newest = max([newest] + [os.path.getmtime(os.path.join(d, f)) for f in files if os.path.exists(os.path.join(d, f))])
    return newest


PAGE_BUILD = "crates/dash-ui/build.sh"


def full_build(tree, log_dir, name="build", tool=None):
    """The page first, since the program embeds it, then the workspace. Returns (exit code, output).
    tool: a wasm-bindgen that is already there; build.sh takes it only if it is the right version."""
    if os.path.isfile(os.path.join(tree, PAGE_BUILD)):
        rc, out = run_command(["bash", PAGE_BUILD], tree, os.path.join(log_dir, name + "-page.log"), 1800, dict(os.environ, WASM_BINDGEN=tool) if tool and os.path.isfile(tool) else None)
        if rc != 0:
            return rc, "bash %s: %s" % (PAGE_BUILD, out)
    return run_command(["cargo", "build", "--release", "--workspace"], tree, os.path.join(log_dir, name + ".log"), 1800)


def build(root, run_dir):
    """The contract's commands, unless both programs are newer than every source. Returns (Bins or None, facts)."""
    rel = os.path.join(root, "target", "release")
    dash, fake = os.path.join(rel, "llama-dash"), os.path.join(rel, "fake-llama-server")
    facts = {"stand_in": False, "command": "bash %s; cargo build --release --workspace" % PAGE_BUILD}
    if all(os.path.isfile(p) for p in (dash, fake)) and min(os.path.getmtime(dash), os.path.getmtime(fake)) > newest_source(root):
        facts["build"] = "used the programs that were there: they are newer than every source"
    else:
        rc, out = full_build(root, run_dir)
        facts["build"] = "exit %s" % rc
        missing = [p for p in (dash, fake) if not os.path.isfile(p)]
        if rc != 0 or missing:
            facts["build_error"] = "the contract's build gave exit %s%s: %s" % (rc, ", and no " + " or ".join(missing) if missing else "", out[-600:])
            return None, facts
    for name, p in (("dash_sha256", dash), ("fake_sha256", fake)):
        with open(p, "rb") as fh:
            facts[name] = hashlib.sha256(fh.read()).hexdigest()
    return Bins(root, [dash], fake), facts


def stand_in(tmp, root, bug=""):
    """The Python stand-in as programs: two small scripts that start gym/lanes/standin.py."""
    bindir = os.path.join(tmp, "bin")
    os.makedirs(bindir, exist_ok=True)
    for name, kind in (("fake-llama-server", "fake"), ("llama-dash", "dash"), ("dash-lab", "lab")):
        p = os.path.join(bindir, name)
        with open(p, "w") as fh:
            fh.write("#!%s\nimport sys\nsys.dont_write_bytecode = True\nsys.path.insert(0, %r)\nimport standin\nstandin.main(%r, sys.argv)\n"
                     % (sys.executable, LANES_DIR, kind))
        os.chmod(p, 0o755)
    return Bins(root, [os.path.join(bindir, "llama-dash")], os.path.join(bindir, "fake-llama-server"), True, bug,
                [os.path.join(bindir, "dash-lab")], os.path.join(tmp, "samples"))


class World:
    """One data folder with its own ports, configuration and programs."""

    def __init__(self, run, name, models=("alpha", "beta"), build="b9524", ini="", star="n-gpu-layers = 99\nc = 4096\ncache-ram = 64", profiles=None,
                 projects=None, watch=(), groups=None, cfg=None, fake=None, gpu=None, engines=None, exe=None, sizes=None, start=True, env=None, bins=None):
        self.run, self.name, self.bins = run, name, bins or run.bins
        self.dir = os.path.join(run.dir, name)
        self.data, self.mdir = os.path.join(self.dir, "data"), os.path.join(self.dir, "models")
        for d in (self.data, self.mdir, os.path.join(self.data, "projects"), os.path.join(self.data, "logs")):
            os.makedirs(d)
        self.mark = uuid.uuid4().hex
        self.port, self.rport = free_port(), free_port()
        self.url, self.router = "http://127.0.0.1:%d" % self.port, "http://127.0.0.1:%d" % self.rport
        self.fake_cfg, self.ledger_path = os.path.join(self.dir, "fake.json"), os.path.join(self.dir, "ledger.jsonl")
        self.awake_path, self.gpu_path = os.path.join(self.dir, "awake"), os.path.join(self.dir, "gpu.json")
        self.fake = dict({"build": build, "load_ms": 200, "prompt_tps": 20000, "gen_tps": 400}, **(fake or {}))
        if self.fake["build"] is None:
            del self.fake["build"]
        self.set_fake()
        self.procs = []
        for m in models:
            with open(self.model_path(m), "wb") as fh:
                fh.truncate((sizes or {}).get(m, 4096))
        text = "version = 1\n\n[*]\n%s\n\n" % star
        for m in models:
            text += "[%s]\nmodel = %s\n%s\n" % (m, self.model_path(m), "".join(x + "\n" for x in (ini.get(m, []) if isinstance(ini, dict) else [])))
        self.write("models.ini", text + (ini if isinstance(ini, str) else ""))
        self.cfg = {"server_exe": exe or self.bins.fake, "models_dir": self.mdir, "host": "127.0.0.1", "router_port": self.rport, "dashboard_port": self.port,
                    "models_max": 2, "default_ctx": 4096, "default_gpu_layers": 99, "extra_args": [], "watch_ports": list(watch), "watch_names": {str(p): "w%d" % i for i, p in enumerate(watch)}}
        if groups:
            self.cfg["watch_groups"] = groups
        if engines:
            self.cfg["engines"] = engines
        self.cfg.update(cfg or {})
        self.save_cfg()
        self.write("profiles.json", json.dumps(profiles or {}, indent=2))
        for pid, body in (projects or {}).items():
            self.project(pid, body)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("LLAMA_", "FAKE_LLAMA", "STANDIN_"))}
        self.env.update({MARK: self.mark, RUNNER: runner_tag(), "FAKE_LLAMA_CONFIG": self.fake_cfg, "FAKE_LLAMA_LEDGER": self.ledger_path,
                         "LLAMA_DASH_AWAKE_FILE": self.awake_path, "NO_PROXY": "*", "no_proxy": "*", "PYTHONDONTWRITEBYTECODE": "1"})
        if self.bins.bug:
            self.env["STANDIN_BUG"] = self.bins.bug
        if gpu is not None:
            self.set_gpu(gpu)
            self.env["LLAMA_DASH_FAKE_GPU"] = self.gpu_path
        self.env.update(env or {})
        self.dash = None
        if start:
            self.start_dash()

    # files
    def model_path(self, m):
        return os.path.join(self.mdir, m + ".gguf")

    def write(self, name, text):
        p = os.path.join(self.data, name)
        with open(p + ".tmp", "w", encoding="utf-8") as fh:
            fh.write(text)
        os.replace(p + ".tmp", p)

    def read(self, name):
        with open(os.path.join(self.data, name), encoding="utf-8") as fh:
            return fh.read()

    def save_cfg(self):
        self.write("config.json", json.dumps(self.cfg, indent=2))

    def project(self, pid, text):
        self.write("projects/%s.toml" % pid, text)

    def set_fake(self, **kw):
        self.fake.update(kw)
        with open(self.fake_cfg + ".tmp", "w") as fh:
            json.dump(self.fake, fh)
        os.replace(self.fake_cfg + ".tmp", self.fake_cfg)

    def set_gpu(self, doc):
        with open(self.gpu_path + ".tmp", "w") as fh:
            json.dump(doc, fh)
        os.replace(self.gpu_path + ".tmp", self.gpu_path)

    def log_text(self, name="llama-server.log"):
        try:
            with open(os.path.join(self.data, "logs", name), encoding="utf-8", errors="replace") as fh:
                return fh.read()
        except OSError:
            return ""

    # programs
    def spawn(self, cmd, log="extra.out", env=None):
        with open(os.path.join(self.dir, log), "ab") as fh:
            p = subprocess.Popen([str(c) for c in cmd], stdout=fh, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=dict(self.env, **(env or {})), cwd=self.dir)
        self.procs.append(p)
        return p

    def start_dash(self, ready=True):
        self.dash = self.spawn(self.bins.dash + ["--dir", self.data], "dash.out")
        wait(lambda: self.get("/api/ping", timeout=2).status == 200 or (self.dash.poll() is not None and self._gone()), 20, "llama-dash answers /api/ping after its start")
        if ready:
            wait(lambda: self.state()["ready"] is True, 10, "/api/state says ready after the start")

    def _gone(self):
        with open(os.path.join(self.dir, "dash.out"), encoding="utf-8", errors="replace") as fh:
            raise Miss("llama-dash keeps running after its start", "running", "exit %s: %s" % (self.dash.returncode, fh.read()[-500:]))

    def end_dash(self, sig=signal.SIGKILL):
        if self.dash and self.dash.poll() is None:
            self.dash.send_signal(sig)
            try:
                self.dash.wait(10)
            except subprocess.TimeoutExpired:
                self.dash.kill()
                self.dash.wait(5)
                raise Miss("llama-dash ends on signal %d" % sig, "within 10 s", "still running")

    def single(self, model, port, *args, exe=None):
        """A llama-server outside the dashboard's care, for a watched port."""
        p = self.spawn([exe or self.bins.fake, "-m", self.model_path(model), "--host", "127.0.0.1", "--port", port, "-c", 2048] + list(args), "single.out")
        wait(lambda: call("GET", "http://127.0.0.1:%d/health" % port, timeout=2).status == 200, 15, "a single-model fake server answers /health")
        return p

    def pids(self):
        """This world's llama-servers: {pid: command line}, without the dashboard and what it calls."""
        mine = {p.pid for p in self.procs}
        return {p: c for p, c in marked(self.mark).items() if p not in mine and (" --port " in c + " ")}

    def close(self):
        end_all(self.mark)
        for p in self.procs:
            with contextlib.suppress(Exception):
                p.wait(5)

    # the dashboard's API
    def get(self, path, timeout=30, headers=None):
        return call("GET", self.url + path, None, headers, timeout)

    def post(self, path, body=None, timeout=90, headers=None):
        return call("POST", self.url + path, body if body is not None else {}, dict({"X-Llama-Dash": "1"}, **(headers or {})), timeout)

    def api(self, path, body=None, timeout=90):
        """POST; the answer's JSON object."""
        return self.post(path, body, timeout).obj("POST " + path)

    def ok(self, path, body=None, timeout=90):
        r = self.post(path, body, timeout)
        o = r.obj("POST " + path)
        if r.status != 200 or o.get("ok") is not True:
            raise Miss("POST %s %s" % (path, short(body or {}, 200)), "ok: true", "HTTP %s %s" % (r.status, short(o)))
        return o

    def fetch(self, path, timeout=30):
        r = self.get(path, timeout)
        if r.status != 200:
            raise Miss("GET " + path, 200, "HTTP %s %s" % (r.status, short(r.text or r.error)))
        return r.obj("GET " + path)

    def state(self):
        return self.fetch("/api/state", 10)

    def model(self, mid, st=None):
        for m in (st or self.state())["models"]:
            if m["id"] == mid:
                return m
        raise Miss("model %s in /api/state" % mid, "listed", "not listed")

    def wait_status(self, mid, status, timeout=30):
        def look():
            m = self.model(mid)
            return m if m["status"] == status else _raise("status of " + mid, status, m["status"])
        return wait(look, timeout, "%s becomes %s" % (mid, status))

    def load(self, *mids):
        for m in mids:
            self.ok("/api/models/load", {"model": m})
            self.wait_status(m, "loaded")
        if mids:
            wait(lambda: all((self.model(m).get("stats") or {}).get("slots_ok") for m in mids), 10, "the first slot readings of %s" % ", ".join(mids))

    def up(self, *mids):
        self.ok("/api/server/start")
        self.load(*mids)

    def slots(self, mid):
        r = call("GET", self.router + "/slots?model=%s&autoload=false" % urllib.parse.quote(mid), timeout=5)
        if r.status != 200 or not isinstance(r.json, list):
            raise Miss("llama-server's own /slots for " + mid, "a list", "HTTP %s %s" % (r.status, short(r.text)))
        return [s["n_ctx"] for s in r.json]

    def child_pid(self, mid):
        port = self.model(mid)["port"]
        for p, c in self.pids().items():
            if re.search(r"--port[ =]%s(\s|$)" % port, c):
                return p
        raise Miss("the process of model %s" % mid, "one llama-server with --port %s" % port, self.pids())

    # calls
    def gen(self, model, prompt, n=16, stream=False, path="/completion", base=None, headers=None, cut=None, timeout=120, **kw):
        body = dict({"model": model, "stream": stream}, **kw)
        if path.endswith("chat/completions"):
            body.update(messages=[{"role": "user", "content": prompt}], max_tokens=n)
        else:
            body.update({"prompt": prompt, "max_tokens" if path.startswith("/v1") else "n_predict": n})
        return generate((base or self.router) + path, body, headers, timeout, cut)

    def calls(self, query="n=5000"):
        return self.fetch("/api/calls?" + query)["calls"]

    def ledger(self):
        r = call("GET", self.router + "/fake/ledger", timeout=5)
        if r.status == 200 and isinstance(r.json, list):
            return r.json
        try:
            with open(self.ledger_path, encoding="utf-8") as fh:
                return [json.loads(x, object_pairs_hook=J) for x in fh if x.strip()]
        except (OSError, ValueError) as e:
            raise Miss("the fake server's ledger", "a list at /fake/ledger or in FAKE_LLAMA_LEDGER", "HTTP %s, %s" % (r.status, e))

    # leases
    def ask(self, project, profile, **kw):
        return self.ok("/api/lease", dict({"project": project, "profile": profile}, **kw))["lease"]

    def lease(self, lid):
        return self.fetch("/api/lease?id=" + urllib.parse.quote(str(lid)))["lease"]

    def wait_lease(self, lid, *want, timeout=30):
        def look():
            x = self.lease(lid)
            return x if x["status"] in want else _raise("lease", "/".join(want), "%s (%s)" % (x["status"], x["message"]))
        return wait(look, timeout, "the lease becomes " + " or ".join(want))

    def hold(self, project, profile, timeout=30, **kw):
        x = self.ask(project, profile, **kw)
        x = self.wait_lease(x["id"], "active", timeout=timeout)
        wait(lambda: (lambda s: s["server"]["phase"] == "running" and s["profile"]["active"] and any(m["status"] == "loaded" for m in s["models"]))(self.state()), 5, "/api/state shows the active lease's server and model")
        return x


def _raise(what, expected, seen):
    raise Miss(what, expected, seen)


def words(tag, n):
    """n tokens (one per word) that share no first word with any other tag."""
    return " ".join("%s-%d" % (tag, i) for i in range(n))


def toml_project(profiles, name="P", **kw):
    """Project file text. profiles: {name: ([model dicts], {extra profile keys})}"""
    def v(x):
        if isinstance(x, bool):
            return "true" if x else "false"
        if isinstance(x, dict):
            return "{ %s }" % ", ".join("%s = %s" % (k, v(y)) for k, y in x.items())
        if isinstance(x, (list, tuple)):
            return "[%s]" % ", ".join(v(y) for y in x)
        return json.dumps(x)
    out = ["name = %s" % v(name)] + ["%s = %s" % (k, v(x)) for k, x in kw.items()]
    for p, (models, extra) in profiles.items():
        out += ["", "[profile.%s]" % p] + ["%s = %s" % (k, v(x)) for k, x in extra.items()] + ["models = ["] + ["  %s," % v(m) for m in models] + ["]"]
    return "\n".join(out) + "\n"


# ------------------------------------------------------------------------------------------ a lane, put together

def collect(run_dir, root, drive, bins=None, only=None):
    """Build, drive every scenario, end every process. `drive(run)` returns the list of (function, units)."""
    guard()
    only = only or [x for x in os.environ.get("GYM_ONLY", "").split(",") if x]
    facts, t0 = {}, time.time()
    if bins is None:
        bins, facts = build(root, run_dir)
        if bins is None:
            run = Run(run_dir, None, only)
            for fn, units in drive(run):
                for u in units:
                    run.blocked(u, "there is nothing to drive: " + facts["build_error"])
            return dict(facts, partial=True)
    facts.update(stand_in=bins.stand_in, partial=bool(only))
    os.environ["NO_PROXY"] = "*"
    run = Run(run_dir, bins, only)
    run.scenarios(drive(run))
    facts["seconds"] = round(time.time() - t0, 1)
    return facts


def live(lane, drive, bug="", only=None, root=None):
    """For a lane's selftest: drive the Python stand-in, with a planted bug if named, and grade it."""
    tmp = os.path.realpath(tempfile.mkdtemp(prefix="gymlane-"))
    try:
        rd = os.path.join(tmp, "run")
        os.makedirs(rd)
        facts = collect(rd, root or os.path.dirname(GYM), drive, stand_in(tmp, root or os.path.dirname(GYM), bug), only)
        with open(os.path.join(rd, "manifest.json"), "w") as fh:
            json.dump({"run_id": "selftest", "lane": lane, "mode": "dev", "collect": facts}, fh)
        return evaluate(load_run(rd), load_prereg(lane), "selftest"), facts
    finally:
        if os.environ.get("GYM_KEEP"):
            print("  kept", tmp)
        else:
            shutil.rmtree(tmp, ignore_errors=True)


def selftest(lane, drive, bugs, contract_only=(), p1_bugs=()):
    """Every word a lane can say, on planted records; then the whole lane on the honest stand-in (must PASS) and on
    stand-ins with one planted bug each (the named unit must fail). bugs: [(bug, unit that must fail)]; p1_bugs: the same for P1 units."""
    guard()
    pre, bad = load_prereg(lane), [0]
    units = [u for u in pre.get("units") or [] if not u.get("optional")]
    p1 = [u["id"] for u in units if u.get("p") == "P1"]

    def say(ok, what):
        bad[0] += not ok
        print("  %s %s selftest: %s" % ("ok  " if ok else "FAIL", lane, what))

    def planted(want, what, change=None, mode="dev", facts=None, drop=None, no_controls=False):
        rows = [{"kind": "check", "unit": u["id"], "what": "planted", "op": "eq", "expected": 1, "seen": 1} for u in units]
        rows += [{"kind": "control", "unit": None, "what": c, "op": "eq", "expected": 1, "seen": 2} for c in pre.get("live_controls") or []]
        rows = [r for r in rows if drop is None or r["unit"] != drop]
        if no_controls:
            rows = [r for r in rows if r["kind"] != "control"]
        if change:
            rows.append(change)
        got = evaluate({"dir": "x", "found": True, "rows": rows, "manifest": {"mode": mode, "collect": facts or {}}}, pre, "selftest")
        say(got["verdict"] == want and (want != "VOID" or got["n"] == 0), "want %-9s got %-9s %s" % (want, got["verdict"], what))
    first = next(u["id"] for u in units if u.get("p", "P0") == "P0")
    check = {"kind": "check", "unit": first, "what": "planted", "op": "eq", "expected": 1, "seen": 2}
    planted("PASS", "every unit holds")
    planted("FAIL", "one P0 unit of %d does not hold" % len(units), check)
    planted("STARVED", "a unit this machine cannot drive", {"kind": "blocked", "unit": first, "what": "no tool"}, drop=first)
    planted("MEASURING", "a unit nobody drove", drop=first)
    if p1:
        planted("MARGINAL", "only a P1 unit does not hold", dict(check, unit=p1[0]))
    planted("VOID", "a control that holds", {"kind": "control", "unit": None, "what": "planted control", "op": "eq", "expected": 1, "seen": 1})
    if pre.get("live_controls"):
        planted("VOID", "a control that did not run", no_controls=True)
        planted("FAIL", "a program that failed before a control could run", check, no_controls=True)
    planted("VOID", "the lane's own code broke", {"kind": "crash", "unit": first, "what": "KeyError"})
    planted("VOID", "a unit nobody registered", dict(check, unit="G0-NONE", seen=1))
    planted("VOID", "a counted run on the stand-in", mode="counted", facts={"stand_in": True})
    empty = evaluate({"dir": "x", "found": False, "rows": [], "manifest": {}}, pre, "selftest")
    say(empty["verdict"] == "VOID", "want VOID      got %-9s no record at all" % empty["verdict"])
    for p in selfcheck():
        say(False, p)
    con = pre.get("contract") or {}
    try:
        with open(os.path.join(os.path.dirname(GYM), con.get("path", "")), "rb") as fh:
            say(hashlib.sha256(fh.read()).hexdigest() == con.get("sha256"), "the contract has the pinned sha256")
    except OSError as e:
        say(False, "the pinned contract: %s" % e)

    res = together(lambda: live(lane, drive), *[lambda b=b, u=u: live(lane, drive, b, [u]) for b, u in list(bugs) + list(p1_bugs)])
    got, facts = res[0]
    odd = [u for u, s in got["units"].items() if s in ("not driven", "fails") and not next(x for x in pre["units"] if x["id"] == u).get("optional")]
    fine = got["verdict"] == "PASS" or (got["verdict"] == "STARVED" and set(u for u, s in got["units"].items() if s == "blocked") <= set(contract_only))
    say(fine and not odd, "the honest stand-in: %s in %s s, %d units. %s" % (got["verdict"], facts.get("seconds"), got["n"], "" if fine else short(got["why"], 1500)))
    for (b, u), (g, _) in zip(list(bugs) + list(p1_bugs), res[1:]):
        say(g["verdict"] == ("FAIL" if (b, u) not in p1_bugs else "MEASURING") and g["units"].get(u) == "fails", "planted bug %-18s want it to fail at %-16s got %s %s" % (b, u, g["verdict"], short((g["misses"].get(u) or [g["why"]])[0], 160)))
    return 1 if bad[0] else 0
