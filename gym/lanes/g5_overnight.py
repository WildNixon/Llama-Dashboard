"""G5: Overnight. Prereg: gym/prereg/G5.json. Contract: gym/contracts/G5-artifacts.md.

The server is killed for real, four times in one run, and once each where nothing may restart it. The awake file is
sampled the whole time. A watched server and a memory spill are put into a run. Then a run's report is compared with
the fake server's ledger. Selftest: run with no argument.
"""
from __future__ import annotations

import os
import random
import re
import signal
import statistics
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import Miss, toml_project, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G5", "Overnight: recovery, awake, warnings, a true report", "g5-v6"
MODELS = [{"id": "alpha", "role": "writer", "ctx": 1024, "slots": 1}, {"id": "beta", "role": "grader", "ctx": 2048, "slots": 1}]
pro = lambda models=MODELS, **k: toml_project({"main": (models, {})}, **dict({"allow_unattended": True}, **k))  # noqa: E731


def kill_server(w):
    pid = w.state()["server"]["pid"]
    if not pid:
        raise Miss("a server pid to kill", "a pid", pid)
    before = set(w.pids())
    os.kill(pid, signal.SIGKILL)
    return pid, time.time(), before


def nothing_restarts(run, w, seconds, what, before=()):
    """No new llama-server for some seconds; the dead server's own model processes may take a moment to go."""
    end, new = time.time() + seconds, {}
    while time.time() < end and not new:
        new = {p: c for p, c in w.pids().items() if p not in before}
        time.sleep(0.2)
    run.check("new " + what, "eq", {}, new)
    run.check("old processes left after %g s" % seconds, "eq", [], [p for p in before if R.alive(p)])


def recover(run):
    w = run.world("recover", projects={"night": pro(auto_restart=True)})
    with run.unit("G5-RESTART"):
        x = w.hold("night", "main", ttl_s=600)
        w.gen("alpha", words("before", 9), 5)
        for i, pause in enumerate((2, 10, 30), 1):
            old, t0, _ = kill_server(w)
            back = wait(lambda: (lambda s: s if s["server"]["phase"] == "running" and s["server"]["pid"] not in (None, old) and all(m["status"] == "loaded" for m in s["models"]) else None)(w.state()),
                        pause + 15, "crash %d: the server is back with both models" % i)
            took = time.time() - t0
            run.check("crash %d: seconds until it is back, after a wait of %d" % (i, pause), "near", [pause + 3.5, 4.5], took)
            run.check("crash %d: the same contexts" % i, "eq", [[1024], [2048]], [w.slots("alpha"), w.slots("beta")])
            run.check("crash %d: the lease goes on, the count is up" % i, "eq", ["active", i], [w.lease(x["id"])["status"], back["server"]["restarts"]])
            g = w.gen("alpha", words("after%d" % i, 9), 5)
            run.check("crash %d: it generates" % i, "eq", 200, g.status)
            time.sleep(1.5)
        before = kill_server(w)[2]
        y = w.wait_lease(x["id"], "failed", timeout=15)
        run.check("the 4th crash ends the lease with a reason", "eq", True, bool(y["message"]))
        nothing_restarts(run, w, 5, "llama-servers after the 4th crash", before)
        run.check("the server stays down", "in", ["stopped", "crashed"], w.state()["server"]["phase"])
        r = w.fetch("/api/runs/%d" % x["run_id"])["run"]
        run.check("the run: failed, 3 restarts", "eq", ["failed", 3], [r["status"], r["summary"]["restarts"]])
        run.check("each restart is a run event", "ge", 3, len(r["summary"]["warnings"]))


def implicit(run):
    w = run.world("implicit", projects={"night": pro([MODELS[0]], auto_restart=True), "calm": pro([dict(MODELS[0], ctx=2048)])})
    with run.unit("G5-IMPLICIT"):
        for name, back in (("night/main", True), ("calm/main", False)):
            w.ok("/api/profile/apply", {"name": name, "confirm": True})
            h = w.state()["lease"]["holder"] or {}
            run.check("%s: the holder's lease is implicit" % name, "eq", True, h.get("implicit"))
            old, _, before = kill_server(w)
            if back:
                wait(lambda: (lambda s: s["server"]["phase"] == "running" and s["server"]["pid"] not in (None, old) and w.model("alpha", s)["status"] == "loaded")(w.state()), 12, "auto_restart on: a profile set up by profile/apply comes back")
                run.check("with its context", "eq", [1024], w.slots("alpha"))
                run.check("the same lease goes on", "eq", [h.get("id"), True], (lambda x: [x.get("id"), x.get("implicit")])(w.state()["lease"]["holder"] or {}))
            else:
                nothing_restarts(run, w, 6, "llama-servers after a crash of a profile whose project does not mention auto_restart", before)


def no_recover(run):
    def off(name, unit, project, act):
        def go():
            w = run.world(name, projects={"night": project})
            with run.unit(unit):
                x = w.hold("night", "main")
                act(w, x)
        return go

    def plain(w, x):
        run.control("a-server-that-runs", "eq", {}, w.pids() or {1: "none"})
        before = kill_server(w)[2]
        nothing_restarts(run, w, 6, "llama-servers after a crash with auto_restart off", before)
        run.check("phase", "eq", "crashed", w.state()["server"]["phase"])

    def stopped(w, x):
        w.ok("/api/server/stop", {"confirm": True})
        nothing_restarts(run, w, 6, "llama-servers after Stop with auto_restart on")
        run.check("phase and lease", "eq", ["stopped", "failed"], [w.state()["server"]["phase"], w.lease(x["id"])["status"]])

    def released(w, x):
        w.ok("/api/lease/release", {"id": x["id"]})
        before = kill_server(w)[2]
        nothing_restarts(run, w, 6, "llama-servers after a crash without an active lease", before)

    def stopped_while_waiting(w, x):
        before = kill_server(w)[2]
        wait(lambda: w.state()["server"]["phase"] != "running", 5, "the crash is noticed")
        w.api("/api/server/stop", {"confirm": True})
        nothing_restarts(run, w, 6, "llama-servers after Stop during the wait before a restart", before)
    R.together(off("off", "G5-NO-RESTART", pro(), plain), off("stopped", "G5-STOP-IS-STOP", pro(auto_restart=True), stopped), off("released", "G5-NO-LEASE", pro(auto_restart=True), released),
               off("waiting", "G5-STOP-IN-WAIT", pro(auto_restart=True), stopped_while_waiting))


def awake(run):
    w = run.world("awake", projects={"a": pro([MODELS[0]]), "b": pro([dict(MODELS[0], ctx=2048)])}, fake={"load_ms": 1500})

    def now():
        try:
            with open(w.awake_path) as fh:
                return fh.read().strip()
        except OSError:
            return "off"  # never asked to stay awake
    with run.unit("G5-AWAKE"):
        log, ids, stop = [], [], threading.Event()

        def look():
            while not stop.is_set():
                time.sleep(0.1)
                try:
                    h = w.lease(ids[-1]) if ids else None
                except Miss:
                    continue
                a = now()
                log.append(((h or {}).get("status"), a, (h or {}).get("id")))
        run.check("before any lease", "eq", "off", now())
        w.up("beta")
        time.sleep(1)
        run.check("a server and a model alone do not keep it awake", "eq", "off", now())
        th = threading.Thread(target=look, daemon=True)
        th.start()
        x = w.ask("a", "main")
        ids.append(x["id"])
        w.wait_lease(x["id"], "preparing", timeout=5)
        wait(lambda: now() == "on", 1.5, "awake is on while the lease prepares")
        w.wait_lease(x["id"], "active")
        run.check("on while active", "eq", "on", now())
        time.sleep(1)
        w.ok("/api/lease/release", {"id": x["id"]})
        wait(lambda: now() == "off", 3, "awake is off after the release")
        y = w.ask("b", "main", ttl_s=3)
        ids.append(y["id"])
        w.wait_lease(y["id"], "active")
        run.check("on for the next lease", "eq", "on", now())
        w.wait_lease(y["id"], "expired", timeout=12)
        wait(lambda: now() == "off", 3, "awake is off after an expiry")
        stop.set()
        th.join(5)
        # The file is read after the lease, so 'off' counts only when the same lease is still active in the next sample.
        run.check("samples where an active lease had the PC free to sleep", "eq", 0, sum(p[0] == "active" and p[1] != "on" and q[0] == "active" and q[2] == p[2] for p, q in zip(log, log[1:])))
        run.check("samples taken with an active lease", "ge", 8, sum(p[0] == "active" for p in log))


def warnings(run):
    port = R.free_port()
    gpu = {"gpus": [{"name": "Fake", "used_mib": 3000.0, "total_mib": 10240.0, "util": 10.0, "temp": 50.0, "bandwidth_gbs": 900.0}], "memory": {}}
    w = run.world("warnings", projects={"night": pro([MODELS[0]])}, watch=(port,), gpu=gpu)
    with run.unit("G5-WATCHED"):
        x = w.hold("night", "main")
        info = lambda: (w.fetch("/api/runs/%d" % x["run_id"])["run"]["summary"]["warnings"], w.state()["notices"])  # noqa: E731
        time.sleep(2.5)
        run.check("no event before anything happens", "eq", [], [e["text"] for e in info()[0]])
        sim = w.single("beta", port)
        ev = wait(lambda: [e for e in info()[0] if str(port) in e["text"]], 6, "a run event names the watched port")
        run.check("the event has a kind and a time in this run", "eq", [True, True], [bool(ev[0]["kind"]), abs(ev[0]["ts"] - time.time()) < 10])
        wait(lambda: any(str(port) in n for n in info()[1]), 3, "a notice names the watched port")
        time.sleep(2.5)
        run.check("one start is one event", "eq", 1, len([e for e in info()[0] if str(port) in e["text"]]))
        sim.kill()
        sim.wait()
    with run.unit("G5-SPILL"):
        p = str(w.model("alpha")["port"])
        n = len(info()[0])
        gpu["memory"] = {p: [2500.0, 250.0]}
        w.set_gpu(gpu)
        wait(lambda: w.model("alpha")["vram_shared_mib"] == 250.0, 8, "the model's shared memory is read from the card file")
        time.sleep(2.5)
        run.check("250 MiB of shared memory is no warning", "eq", n, len(info()[0]))
        much = random.SystemRandom().randrange(1100, 2900, 10)  # drawn anew each run
        gpu["memory"] = {p: [2500.0, float(much)]}
        w.set_gpu(gpu)
        ev = wait(lambda: [e for e in info()[0][n:] if "spill" in (e["kind"] + e["text"]).lower() or "shared" in e["text"].lower()], 8, "a run event for %d MiB of spill" % much)
        run.check("severity", "in", ["warning", "problem"], ev[0]["severity"])
        wait(lambda: any(re.search(r"%s[,. ]?%s|%s" % (str(much)[0], str(much)[1:], re.escape("%.1f" % (much / 1024))), s) or "spill" in s.lower() for s in info()[1]), 3, "a notice for the %d MiB of spill" % much)


def expected(rows):
    """A run's sums from the ledger rows of that run; `new` tokens were worked out from the prompts sent."""
    return {"calls": len(rows), "rejected": sum(r["kind"] == "refused" for r in rows), "out_tokens": sum(r["out"] for r in rows), "prompt_tokens": sum(r["new"] for r in rows), "reused_tokens": sum(r["reused"] for r in rows)}


def report(run):
    w = run.world("report", projects={"night": pro(), "day": pro([dict(MODELS[0], ctx=1500)])}, fake={"gen_tps": 300})
    with run.unit("G5-REPORT"):
        x = w.hold("night", "main", name="chapter seven")
        tests = len(w.ledger())  # the test generations of the set-up, one per model
        sent, base = [], words("base", 120)
        for i in range(14):
            mid = "beta" if i % 3 == 0 else "alpha"
            p = base if i % 4 == 1 else words("n%d" % i, 20 + i)
            g = w.gen(mid, p, 10 + i)
            sent.append((mid, g.task, len(p.split()), "ok"))
        for i in range(2):
            g = w.gen("alpha", words("over%d" % i, 1100), 3)
            sent.append(("alpha", g.task, 0, "refused"))
        g = w.gen("beta", words("leave", 10), 500, stream=True, cut=4)
        sent.append(("beta", g.task, 10, "cut"))
        led = wait(lambda: (lambda d: d if all((s[0], s[1]) in d for s in sent) else None)({(r["model"], r["task"]): r for r in w.ledger()}), 5, "the ledger holds every call")
        rows = [dict(led[(a, t)], new=0 if k == "refused" else n - led[(a, t)]["reused"], kind=k) for a, t, n, k in sent]
        cut = next(c for c in wait(lambda: w.calls() if len(w.calls()) >= len(led) else None, 5, "every call has a row") if (c["model"], c["task"]) == ("beta", g.task))
        unknown = cut.get("tokens_known") is False  # G3's amendment 1: then the sums leave this call's tokens out
        if unknown:
            rows[-1].update(new=0, reused=0, out=0)
        want, setup = expected(rows), [r for k, r in led.items() if k not in {(s[0], s[1]) for s in sent}]
        run.check("the set-up's own calls are its test generations", "eq", [tests, True], [len(setup), tests >= 2])
        wait(lambda: len(w.calls()) >= len(led), 5, "every call has a row")
        w.ok("/api/lease/release", {"id": x["id"]})
        r = wait(lambda: (lambda r: r if r["status"] != "active" else None)(w.fetch("/api/runs/%d" % x["run_id"])["run"]), 5, "the run is closed")
        s = r["summary"]
        got = {k: s[k] for k in want}
        # The set-up's test generations reached a model while the run was open, so they are calls of the run too.
        mine = {"calls": len(setup), "rejected": 0, "out_tokens": sum(q["out"] for q in setup), "reused_tokens": sum(q["reused"] for q in setup)}
        tested = [c for c in w.calls() if (c["model"], c["task"]) in {(q["model"], q["task"]) for q in setup}]
        mine["prompt_tokens"] = sum(c["prompt_tokens"] for c in tested)
        run.check("summary equals the ledger (%d calls and %d of the set-up)" % (len(sent), len(setup)), "eq", {k: want[k] + mine[k] for k in want}, got)
        run.control("one-more-call", "eq", dict(want, calls=want["calls"] + mine["calls"] + 1), {k: want[k] + mine[k] for k in want})
        run.check("unknown_tokens: calls whose counts the sums leave out", "eq", int(unknown), s["unknown_tokens"])
        run.check("ok, cancelled, errors", "eq", [14 + len(setup), 1, 0], [s["ok"], s["cancelled"], s["errors"]])
        for mid in ("alpha", "beta"):
            b = next((b for b in s["by_model"] if b["model"] == mid), {})
            run.check("%s: calls and output" % mid, "eq", [sum(q["model"] == mid for q in rows + setup), sum(q["out"] for q in rows + setup if q["model"] == mid)], [b.get("calls"), b.get("out_tokens")])
        mid_tps = statistics.median(c["gen_tps"] for c in w.calls() if c["run_id"] == x["run_id"] and c["gen_tps"])
        run.check("middle speed of the run's rows", "near", [mid_tps, max(1.0, 0.15 * mid_tps)], s["tps_p50"])
        run.check("status, project, name", "eq", ["finished", "night", "chapter seven"], [r["status"], r["project"], r["name"]])
        page = w.get("/api/runs/%d/report" % x["run_id"])
        run.check("the report is a page", "eq", [200, True], [page.status, "html" in page.headers.get("content-type", "")])
        flat = re.sub(r"<(script|style)\b.*?</\1>", " ", page.text, flags=re.S)
        nums = set(re.sub(r"(?<=\d)[,\u202f\u00a0\u2009' ](?=\d{3}\b)", "", re.sub(r"<[^>]+>", " | ", flat)).replace("|", " ").split())
        for k in ("calls", "out_tokens", "prompt_tokens", "reused_tokens"):
            run.check("the page shows %s" % k, "eq", True, str(want[k] + mine[k]) in nums or "no %d among %s" % (want[k] + mine[k], sorted(n for n in nums if n.isdigit())[:60]))
        if unknown:
            run.check("the page says that the sums leave a call out", "eq", True, bool(re.search(r"not known|unknown|left out|leaves? out|without", re.sub(r"<[^>]+>", " ", flat), re.I)))
        run.check("nothing is fetched from elsewhere", "eq", [], re.findall(r"""(?:src|href)\s*=\s*["']?((?:https?:)?//[^"'\s>]+)""", page.text))
        d = os.path.join(w.data, "logs", "runs")
        wait(lambda: any(f.endswith((".html", ".htm")) for f in os.listdir(d)) if os.path.isdir(d) else False, 5, "the page is also written to logs/runs/")
    with run.unit("G5-RUN-LIVES-ON"):
        x = w.hold("day", "main")
        n0 = len(w.ledger())
        for i in range(3):
            w.gen("alpha", words("d%d" % i, 12), 7)
        w.end_dash()
        for i in range(2):
            w.gen("alpha", words("e%d" % i, 12), 7)
        time.sleep(1)
        w.start_dash()
        run.check("a SIGKILL of the dashboard ends neither lease nor run", "eq", ["active", "active"], [w.lease(x["id"])["status"], w.fetch("/api/runs/%d" % x["run_id"])["run"]["status"]])
        w.gen("alpha", words("f", 12), 7)
        out = lambda: [c["out_tokens"] for c in w.calls("n=5000&run=%d" % x["run_id"])]  # noqa: E731
        wait(lambda: sum(o == 7 for o in out()) >= 6, 6, "the run holds all six calls, also the two made while the dashboard was away")
        run.check("the six calls once each, beside the set-up's one test generation", "eq", [1, [7] * 6], (lambda o: [len(o) - o.count(7), [x for x in o if x == 7]])(out()))
        run.check("calls that reached the server since the lease began", "eq", 6, len(w.ledger()) - n0)
        run.check("runs of the project", "eq", [x["run_id"]], [r["id"] for r in w.fetch("/api/runs?project=day&n=10")["runs"]])
        run.check("all runs, newest first", "eq", ["day", "night"], [r["project"] for r in w.fetch("/api/runs?n=10")["runs"]])


def drive(run):
    return [(recover, ["G5-RESTART"]), (implicit, ["G5-IMPLICIT"]), (no_recover, ["G5-NO-RESTART", "G5-STOP-IS-STOP", "G5-NO-LEASE", "G5-STOP-IN-WAIT"]), (awake, ["G5-AWAKE"]), (warnings, ["G5-WATCHED", "G5-SPILL"]), (report, ["G5-REPORT", "G5-RUN-LIVES-ON"])]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("restart_forever", "G5-RESTART"), ("restart_after_stop", "G5-STOP-IS-STOP"), ("no_implicit", "G5-IMPLICIT"), ("awake_always", "G5-AWAKE"), ("report_off_by_one", "G5-REPORT"), ("no_watch_event", "G5-WATCHED")])


if __name__ == "__main__":
    sys.exit(selftest())
