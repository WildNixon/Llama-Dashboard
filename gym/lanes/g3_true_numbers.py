"""G3: True numbers. Prereg: gym/prereg/G3.json. Contract: gym/contracts/G3-artifacts.md.

100 calls of eight kinds go straight to the fake server on each build. The rows of /api/calls are matched with the
fake's ledger by model and task number, and with this lane's own count of the words it sent. Then: how fast a refusal
shows, what the activity says during a long prompt, what is caught up after the dashboard was away, and what is kept.
Run with no argument for the selftest.
"""
from __future__ import annotations

import os
import random
import signal
import sqlite3
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import Miss, sse, together, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G3", "True numbers: every call once, honest states, nothing lost", "g3-v4"
CTX = 1024  # alpha: one slot; beta: four slots of the same size
INI = {"alpha": ["c = %d" % CTX, "parallel = 1"], "beta": ["c = %d" % (4 * CTX), "parallel = 4"]}


def mixed(w, tag, total=100, base=None, models=("alpha", "beta"), headers=None):
    """Send `total` calls of every kind. Returns [{model, task, kind, n, ...}], one per call, from the client's side."""
    rng, lock, sent = random.Random(tag), threading.Lock(), []
    one, many = models[0], models[-1]

    def go(kind, model, prompt, n, **kw):
        path = kw.pop("path", "/completion")
        g = w.gen(model, prompt, n, path=path, **kw)
        want = {"refused": 400}.get(kind, 200)
        if g.status != want or g.task is None:
            raise Miss("a %s call straight to the fake server" % kind, "HTTP %d with X-Fake-Task" % want, "HTTP %s, task %s, %s %s" % (g.status, g.task, g.error, g.raw[:200]))
        with lock:
            sent.append({"model": model, "task": g.task, "kind": kind, "n": len(prompt.split()), "got": len(g.text.split()), "asked": n, "t1": g.t1})
        return g
    k = total / 100.0
    count = {"short": round(24 * k), "long": round(10 * k), "streamed": round(20 * k), "repeated": round(12 * k), "refused": round(6 * k), "cut": round(4 * k), "full": round(4 * k)}
    count["parallel"] = total - sum(count.values())

    def serial():
        for i in range(count["short"]):
            go("short", one, words("%s-s%d" % (tag, i), rng.randrange(1, 30)), rng.randrange(1, 25), path=rng.choice(["/completion", "/v1/completions", "/v1/chat/completions"]))
        base_p = words(tag + "-rep", 200)
        for i in range(count["repeated"]):
            go("repeated", one, base_p + ("" if i % 3 else " " + words("%s-tail%d" % (tag, i), 5 + i)), 9)
        for i in range(count["full"]):
            go("full", one, words("%s-f%d" % (tag, i), CTX - 20 - i), 200)

    def other():
        for i in range(count["long"]):
            go("long", many, words("%s-l%d" % (tag, i), rng.randrange(500, CTX - 60)), 20)
        for i in range(count["refused"]):
            go("refused", many, words("%s-r%d" % (tag, i), CTX + i * 7), 5)
        for i in range(count["streamed"]):
            go("streamed", many, words("%s-t%d" % (tag, i), rng.randrange(5, 60)), rng.randrange(5, 60), stream=True, path=rng.choice(["/completion", "/v1/chat/completions"]))
        for i in range(count["cut"]):
            go("cut", many, words("%s-c%d" % (tag, i), 30), 600, stream=True, cut=6)
    together(serial, other)
    left = count["parallel"]
    while left > 0:
        k = min(4, left)
        together(*[lambda i=i: go("parallel", many, words("%s-p%d" % (tag, i), 10 + i % 7), 12 + i % 5) for i in range(left - k, left)])
        left -= k
    return sent


STATUS = {"refused": ["rejected"], "cut": ["cancelled"], "full": ["truncated"]}


def truth(w, sent):
    """{(model, task): the row a correct dashboard shows}, from the ledger and the words sent. Settled first."""
    keys = {(s["model"], s["task"]) for s in sent}
    led = wait(lambda: (lambda x: x if keys <= {(r["model"], r["task"]) for r in x} else None)(w.ledger()), 10, "the ledger holds every call that was sent")
    by = {(r["model"], r["task"]): r for r in led}
    if len(by) != len(led):
        raise Miss("the ledger names each call once", len(led), len(by))
    out = {}
    for s in sent:
        r = by[(s["model"], s["task"])]
        refused = s["kind"] == "refused"
        out[(s["model"], s["task"])] = {"new": 0 if refused else s["n"] - r["reused"], "reused": r["reused"], "out": r["out"], "status": STATUS.get(s["kind"], ["ok"]), "ended": r["ended"], "kind": s["kind"]}
    return out, led


def compare(rows, want):
    """What is wrong with the rows, in words. Empty when they are exactly the wanted ones."""
    bad, seen = [], {}
    for r in rows:
        seen.setdefault((r["model"], r["task"]), []).append(r)
    for k, t in want.items():
        rs = seen.pop(k, [])
        if len(rs) != 1:
            bad.append("%s task %s (%s): expected 1 row, saw %d" % (k[0], k[1], t["kind"], len(rs)))
            continue
        r = rs[0]
        got = (r["prompt_tokens"], r["reused_tokens"], r["out_tokens"])  # a refused prompt did no work: 0, 0, 0
        known = r.get("tokens_known") is not False
        if not known and t["kind"] != "cut":  # amendment 1: only a call that was cut short may be "not known"
            bad.append("%s task %s (%s): expected tokens_known true for a call that was not cut short, saw false" % (k[0], k[1], t["kind"]))
        elif not known and got != (0, 0, 0):
            bad.append("%s task %s (%s): expected 0, 0, 0 beside tokens_known false, saw %s" % (k[0], k[1], t["kind"], got))
        elif known and got != (t["new"], t["reused"], t["out"]):
            bad.append("%s task %s (%s): expected new, reused, out = %s, saw %s" % (k[0], k[1], t["kind"], (t["new"], t["reused"], t["out"]), got))
        if r["status"] not in t["status"]:
            bad.append("%s task %s (%s): expected status %s, saw %s (%s)" % (k[0], k[1], t["kind"], t["status"][0], r["status"], r["reason"]))
    bad += ["%s task %s: a row for no call" % k for k in seen]
    return bad


def rotate(want):
    """The same truth, each call's counts given to the next call: a control that must not match."""
    ks = list(want)
    return {k: want[ks[(i + 1) % len(ks)]] for i, k in enumerate(ks)}


def rows_settle(w, n, timeout=8):
    """All rows, once there are n of them; then a moment more, so that a late double shows."""
    wait(lambda: len(w.calls()) >= n, timeout, "%d rows in /api/calls" % n)
    time.sleep(1.5)
    return w.calls()


def check_counts(run, w, sent, engine=None):
    want, led = truth(w, sent)
    run.check("calls in the ledger", "eq", len(sent), len(led))
    rows = rows_settle(w, len(sent))
    run.check("rows in /api/calls", "eq", len(sent), len(rows))
    bad = compare(rows, want)
    run.check("rows that differ from the ledger (%d rows)" % len(want), "eq", [], bad[:8] + (["%d more" % (len(bad) - 8)] if len(bad) > 8 else []))
    fake_rows = [{"model": k[0], "task": k[1], "prompt_tokens": t["new"], "reused_tokens": t["reused"], "out_tokens": t["out"], "status": t["status"][0], "reason": ""} for k, t in want.items()]
    run.control("rotated-ledger", "eq", [], compare(rows if not bad else fake_rows, rotate(want)))
    lazy = [dict(r, tokens_known=False, prompt_tokens=0, reused_tokens=0, out_tokens=0) for r in (rows if not bad else fake_rows)]
    run.control("not-known-as-an-excuse", "eq", [], compare(lazy, want))
    run.control("one-call-lost", "eq", [], compare((rows if not bad else fake_rows)[1:], want))
    run.check("reuse was exercised: calls with reused tokens", "ge", 5, sum(t["reused"] > 0 for t in want.values()))
    return rows


def counts(build):
    def go(run):
        w = run.world("counts-" + build, build=build, ini=INI, fake={"prompt_tps": 20000, "gen_tps": 800})
        w.up("alpha", "beta")
        with run.unit("G3-COUNTS-" + build):
            sent = mixed(w, "m" + build)
            rows = check_counts(run, w, sent)
            run.check("calls_exact, and every row from the log", "eq", [True, ["log"]], [w.state()["calls_exact"], sorted({r["source"] for r in rows})])
            run.check("ids are unique, times do not go back", "eq", [True, True], [len({r["id"] for r in rows}) == len(rows), all(a["ts"] <= b["ts"] + 0.05 for a, b in zip(rows, rows[1:]))])
            want, _ = truth(w, sent)
            run.check("largest gap between a row's end and the ledger's, in seconds", "le", 2.0, max(abs(r["ts"] - want[(r["model"], r["task"])]["ended"]) for r in rows if (r["model"], r["task"]) in want))
            page = w.calls("n=30&before=%d" % rows[-1]["id"])
            run.check("before= pages back: the 30 rows before the newest", "eq", [r["id"] for r in rows[-31:-1]], [r["id"] for r in page])
            run.check("status=rejected filters", "eq", 6, len(w.calls("n=5000&status=rejected")))
            run.check("model=alpha filters", "eq", sum(s["model"] == "alpha" for s in sent), len(w.calls("n=5000&model=alpha")))
        with run.unit("G3-REFUSED-" + build):
            for i in range(3):
                n = CTX + 100 + i
                g = w.gen("alpha", words("no%d%s" % (i, build), n), 5)
                run.need("the fake refuses it", "eq", 400, g.status)
                r = wait(lambda: next((r for r in w.calls("n=20") if r["model"] == "alpha" and r["task"] == g.task), None), 6, "the refused call has a row")
                run.check("seconds from the refusal to its row", "le", 2.0, time.time() - g.t1)
                run.check("status, new, output and reused tokens", "eq", ["rejected", 0, 0, 0], [r["status"], r["prompt_tokens"], r["out_tokens"], r["reused_tokens"]])
                run.check("the reason has the server's own text", "hasi", "exceeds the available context size", r["reason"])
                time.sleep(0.35)
            w.set_fake(no_output=["beta"])
            g = w.gen("beta", words("broken" + build, 12), 5)
            r = wait(lambda: next((r for r in w.calls("n=20") if r["model"] == "beta" and r["task"] == g.task), None), 6, "a call answered with HTTP 500 has a row")
            run.check("status of a call that failed", "eq", ["error", True], [r["status"], bool(r["reason"])])
    return go


def activity(build):
    def go(run):
        w = run.world("activity-" + build, build=build, star="c = 8192\nparallel = 1", models=("alpha",), fake={"prompt_tps": 500, "gen_tps": 50})
        w.up("alpha")
        with run.unit("G3-STATES-" + build):
            w.gen("alpha", "warm up", 3)
            time.sleep(2.5)
            run.check("activity with nothing to do", "eq", "idle", w.model("alpha")["activity"])
            log, stop = [], threading.Event()

            def look():
                while not stop.is_set():
                    s = w.state()
                    m = w.model("alpha", s)
                    log.append((s["time"], time.time(), m["activity"], m["stats"]))
                    time.sleep(0.15)
            th = threading.Thread(target=look, daemon=True)
            th.start()
            g = w.gen("alpha", words("long" + build, 3500), 250, stream=True)  # 7 s of prompt, then 5 s of output
            time.sleep(6.5)
            stop.set()
            th.join(10)
            run.need("the long call", "eq", [200, 250], [g.status, len(g.text.split())])
            # A reading may take 2 s. One that ended at least 2.5 s into a phase can only have seen that phase.
            pick = lambda a, b: [x[2] for x in log if a + 2.5 <= x[0] and x[1] <= b]  # noqa: E731
            reading, gen, after = pick(g.t0, g.first), pick(g.first, g.t1), [x[2] for x in log if x[0] >= g.t1 + 2.5]
            run.need("readings during the prompt, the output and after", "eq", [True] * 3, [len(x) >= 3 for x in (reading, gen, after)])
            run.check("'idle' during a 7 s prompt", "eq", 0, reading.count("idle"))
            if build == "b13681":
                run.check("states during the prompt, where /slots answers", "eq", ["reading"], sorted(set(reading)))
                prog = [s["prompt_progress"] for x in log if x[3] and g.t0 + 2.5 <= x[0] and x[1] <= g.first for s in x[3]["slots"] if s["busy"]]
                run.check("prompt_progress stays within 0 to 1 when it is given", "eq", True, all(p is None or 0 <= p <= 1 for p in prog))
            else:
                run.check("states during the prompt, where /slots is silent", "eq", [], sorted(set(reading) - {"reading", "not_answering"}))
            run.check("states during the output", "eq", ["generating"], sorted(set(gen)))
            run.check("states after the end", "eq", ["idle"], sorted(set(after)))
            run.control("idle-in-the-prompt-" + build, "eq", 0, (reading + ["idle"]).count("idle"))
            ages = [x[1] - x[0] for x in log]
            run.check("age of the newest reading, at worst, during all this, in seconds", "le", 5.0, max(ages))
        with run.unit("G3-SILENT-" + build):
            before = w.model("alpha")["stats"]["tokens_out"]
            pid = w.child_pid("alpha")
            os.kill(pid, signal.SIGSTOP)
            try:
                m = wait(lambda: (lambda m: m if m["activity"] == "not_answering" else None)(w.model("alpha")), 8, "a frozen model shows not_answering")
                run.check("the last values are kept, not zeroed", "eq", before, (m["stats"] or {}).get("tokens_out"))
            finally:
                os.kill(pid, signal.SIGCONT)
            wait(lambda: w.model("alpha")["activity"] == "idle", 8, "idle again once it answers")
    return go


def away(build):
    def go(run):
        w = run.world("away-" + build, build=build, ini=INI, fake={"prompt_tps": 20000, "gen_tps": 300})
        w.up("alpha", "beta")
        sent = []

        def some(tag, n, model="alpha"):
            for i in range(n):
                g = w.gen(model, words("%s%d" % (tag, i), 8 + i), 6 + i)
                sent.append({"model": model, "task": g.task, "kind": "ok", "n": 8 + i, "t1": g.t1})
        with run.unit("G3-CAUGHT-UP-" + build):
            some("seen", 3)
            wait(lambda: len(w.calls()) == 3, 5, "three rows")
            w.end_dash(signal.SIGTERM)
            some("dark", 6)
            g = w.gen("beta", words("darkno", CTX + 5), 4)
            sent.append({"model": "beta", "task": g.task, "kind": "refused", "n": CTX + 5, "t1": g.t1})
            time.sleep(3.5)  # so that "now" cannot pass for the time a call ended
            w.start_dash()
            want, _ = truth(w, sent)
            rows = rows_settle(w, 10)
            run.check("rows that differ from the ledger after the return", "eq", [], compare(rows, want))
            run.check("alpha's rows are oldest first over the return: its task numbers in order", "eq", sorted(r["task"] for r in rows if r["model"] == "alpha"), [r["task"] for r in rows if r["model"] == "alpha"])
            dark = {(s["model"], s["task"]) for s in sent[3:]}
            run.check("caught_up on exactly the calls that ended while it was away", "eq", sorted(dark), sorted((r["model"], r["task"]) for r in rows if r["caught_up"]))
            gap = max([abs(r["ts"] - want[(r["model"], r["task"])]["ended"]) for r in rows if (r["model"], r["task"]) in want] or [None])
            run.check("largest gap between a row's end and the ledger's, in seconds", "le", 2.0, gap)
        with run.unit("G3-KILLED-" + build):
            stop = threading.Event()

            def stream():
                i = 0
                while not stop.is_set():
                    some("kill%s%d-" % (build, i), 1, "beta")
                    i += 1
                    time.sleep(0.05)
            th = threading.Thread(target=stream, daemon=True)
            th.start()
            time.sleep(1.5)
            w.end_dash(signal.SIGKILL)
            time.sleep(1.5)
            w.start_dash()
            time.sleep(1.5)
            stop.set()
            th.join(10)
            want, _ = truth(w, sent)
            run.need("calls around the kill", "ge", 20, len(sent) - 10)
            rows = rows_settle(w, len(sent))
            bad = compare(rows, want)
            run.check("rows that differ from the ledger after a SIGKILL among %d calls" % len(sent), "eq", [], bad[:6])
            w.end_dash()
            w.start_dash()
            time.sleep(2)
            run.check("another restart repeats no row", "eq", len(sent), len(w.calls()))
    return go


def kept(run):
    w = run.world("kept", ini=INI, cfg={"log_max_mb": 1})
    w.up("alpha")
    with run.unit("G3-FRESH"):
        t = []
        for _ in range(25):
            t.append((w.state()["time"], time.time()))
            time.sleep(0.2)
        run.check("different values of State.time in 5 s", "ge", 4, len({x[0] for x in t}))
        run.check("State.time never goes back", "eq", True, all(a[0] <= b[0] for a, b in zip(t, t[1:])))
        run.check("age of a reading at worst, in seconds", "le", 3.0, max(b - a for a, b in t))
        ev = sse(w.url + "/api/events", 4.5)
        run.need("events named state in 4.5 s", "ge", 3, sum(e[0] == "state" for e in ev))
        s = ev[0][1]
        run.check("the first one is a whole State", "eq", [True, "running"], [s["ok"], s["server"]["phase"]])
        run.check("the events move on", "ge", 3, len({e[1]["time"] for e in ev if e[0] == "state"}))
        with_action = together(lambda: sse(w.url + "/api/events", 3), lambda: (time.sleep(1.2), w.ok("/api/models/load", {"model": "beta"}), time.time())[2])
        late = [e[2] - with_action[1] for e in with_action[0] if e[0] == "state" and w.model("beta", e[1])["status"] in ("loading", "loaded")]
        run.check("an event shows an action soon after it: seconds", "le", 0.8, min(late) if late else None)
    with run.unit("G3-STORED"):
        for i in range(7):
            w.gen("alpha", words("db%d" % i, 9), 5)
        rows_settle(w, 7)
        p = os.path.join(w.data, "dash.db")
        run.need("dash.db is there", "eq", True, os.path.isfile(p))
        db = sqlite3.connect("file:%s?mode=ro" % p, uri=True)
        try:
            tables = [t for (t,) in db.execute("select name from sqlite_master where type = 'table'")]
            n = {t: db.execute('select count(*) from "%s"' % t).fetchone()[0] for t in tables if any("model" in c[1] for c in db.execute('pragma table_info("%s")' % t))}
        finally:
            db.close()
        run.check("a table with a model column and exactly the 7 calls", "in", list(n.values()) or ["no such table in %s" % tables], 7)
    with run.unit("G3-ROTATED"):
        logp = os.path.join(w.data, "logs", "llama-server.log")
        for rnd in (1, 2):
            w.ok("/api/server/stop")
            with open(logp, "a") as fh:
                fh.write(("filler line %d of an older day\n" % rnd) * 45000)
            run.need("the log is over its 1 MB limit before the start", "ge", 1048577, os.path.getsize(logp))
            w.ok("/api/server/start")
            run.check("size of the log after start %d, limit 1 MB" % rnd, "le", 1048576, os.path.getsize(logp))
            olds = [f for f in os.listdir(os.path.dirname(logp)) if f.startswith("llama-server") and f != "llama-server.log"]
            run.check("old log files kept after start %d: %s" % (rnd, olds), "eq", 1, len(olds))
        w.load("alpha")
        g = w.gen("alpha", words("afterrot", 11), 4)
        wait(lambda: any(r["prompt_tokens"] == 11 and r["out_tokens"] == 4 for r in w.calls("n=3")), 5, "calls are read from the new log")
        run.check("rows after two rotations: 7 old, 1 new", "eq", [8, 200], [len(w.calls()), g.status])


def drive(run):
    out = []
    for b in R.BUILDS:
        out += [(counts(b), ["G3-COUNTS-" + b, "G3-REFUSED-" + b]), (activity(b), ["G3-STATES-" + b, "G3-SILENT-" + b]), (away(b), ["G3-CAUGHT-UP-" + b, "G3-KILLED-" + b])]
    return out + [(kept, ["G3-FRESH", "G3-STORED", "G3-ROTATED"])]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("merge_calls", "G3-COUNTS-b9524"), ("zero_known", "G3-COUNTS-b13681"), ("idle_when_slow", "G3-STATES-b9524"), ("late_ts", "G3-CAUGHT-UP-b13681"), ("repeat_rows", "G3-KILLED-b9524"), ("no_rotate", "G3-ROTATED")])


if __name__ == "__main__":
    sys.exit(selftest())
