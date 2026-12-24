"""G2: Same as today, in Rust. Prereg: gym/prereg/G2.json. Contract: gym/contracts/G2-artifacts.md.

The old paths, as test_dashboard.py and launcher.py have them, against the fake server; Stop during a stuck setup; and
a dashboard that ends while its server lives on. Effects are read from the process table, the ports, the files and
llama-server's own answers, not from the dashboard's word. Run with no argument for the selftest.
"""
from __future__ import annotations

import json
import os
import signal
import socket
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import call, together, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G2", "Same as today, in Rust: old paths, quick Stop, models outlive the dashboard", "g2-v3"

OLD = {  # every field launcher.py gives, by place
    "": "ok ready time server models gpu watched log profile calls defaults events",
    "server": "phase pid port responsive uptime message models_max exe url children",
    "model": "id path size status exit_code missing ctx slots_conf vision stats memory",
    "stats": "slots slots_ok tps_live busy tps_avg prompt_tps_avg tokens_out tokens_in deferred waits ctx_peak busy_per_decode drafted draft_accepted",
    "slot": "id busy task n_ctx ctx_used decoded remaining tps phase cached params",
    "watched": "port name up llama model pid stats note", "profile": "names active applying check",
    "call": "time ts model profile prompt_tokens prompt_s out_tokens gen_s total_s gen_tps cached_tokens"}
OLD = {k: v.split() for k, v in OLD.items()}


def lacks(place, obj):
    return ["%s.%s" % (place, f) for f in OLD[place] if f not in (obj or {})]


def leftovers(w, pids):
    return [p for p in pids if R.alive(p)]


def basics(run):
    w = run.world("basics", models=("alpha", "beta", "vision"), ini={"vision": ["mmproj = /nowhere/mmproj.gguf"]}, start=False, cfg={"models_max": 2})
    w.write("models.ini", w.read("models.ini") + "\n[missing]\nmodel = %s\n" % w.model_path("not-there"))
    w.start_dash()
    with run.unit("G2-STOPPED"):
        s = w.state()
        run.check("phase before any start: it never starts llama-server by itself", "eq", ["stopped", {}], [s["server"]["phase"], w.pids()])
        run.check("models listed while stopped, sorted", "eq", ["alpha", "beta", "missing", "vision"], [m["id"] for m in s["models"]])
        run.check("missing file flagged, vision flagged", "eq", [True, True, False], [w.model("missing", s)["missing"], w.model("vision", s)["vision"], w.model("alpha", s)["vision"]])
        run.check("context from [*]", "eq", 4096, w.model("alpha", s)["ctx"])
        r = w.api("/api/models/load", {"model": "alpha"})
        run.check("load while stopped", "eq", False, r["ok"])
        run.check("load while stopped says", "hasi", "not running", r["error"])
        r = w.api("/api/server/stop")
        run.check("stop while stopped", "eq", [True, True], [r["ok"], r.get("already")])
    with run.unit("G2-GUARD"):
        hdr = {"X-Llama-Dash": "1"}
        start = lambda **h: call("POST", w.url + "/api/server/start", {}, h.pop("h", hdr)).status  # noqa: E731
        run.check("POST without the header", "eq", 403, start(h={}))
        run.check("POST with a foreign Origin", "eq", 403, start(h=dict(hdr, Origin="http://evil.example")))
        run.check("POST with a foreign Host", "eq", 403, start(h=dict(hdr, Host="evil.example")))
        run.check("GET with a foreign Host", "eq", 403, w.get("/api/state", headers={"Host": "evil.example"}).status)
        run.check("GET with localhost as Host", "eq", 200, w.get("/api/state", headers={"Host": "localhost:%d" % w.port}).status)
        run.check("POST with its own Origin is let in", "eq", 200, call("POST", w.url + "/api/server/stop", {}, dict(hdr, Origin="http://localhost:%d" % w.port)).status)
        run.check("nothing was started by a refused request", "eq", {}, w.pids())
        run.check("a body that is not JSON", "eq", 400, call("POST", w.url + "/api/server/stop", b"{nope", hdr).status)
        run.check("a body that is no object", "eq", 400, call("POST", w.url + "/api/server/stop", [1], hdr).status)
        for p, b in (("/api/models/load", {}), ("/api/models/settings", {"ctx": 4096}), ("/api/profile/apply", {}), ("/api/watched/stop", {})):
            run.check("%s without its field" % p, "eq", 400, w.post(p, b).status)
        for m in ("GET", "POST"):
            r = call(m, w.url + "/api/nothing", {} if m == "POST" else None, hdr)
            run.check("%s of an unknown path" % m, "eq", [404, False], [r.status, r.obj()["ok"]])
        with socket.socket() as s:
            s.settimeout(2)
            addr = next((a for a in _addresses() if a != "127.0.0.1"), None)
            if addr:
                run.check("the port on %s, not this machine's own address" % addr, "ne", 0, s.connect_ex((addr, w.port)))
    with run.unit("G2-PAGES"):
        p = w.fetch("/api/ping")
        run.check("/api/ping", "eq", [True, "llama-dashboard", True], [p["ok"], p["app"], bool(p["version"])])
        r = w.get("/")
        run.check("GET / is a page", "eq", [200, True], [r.status, "text/html" in r.headers.get("content-type", "")])
        with open(os.path.join(run.bins.root, "index.html"), "rb") as fh:
            old = fh.read()
        run.check("GET /classic is index.html, byte for byte", "eq", True, w.get("/classic").body.replace(b"\r\n", b"\n") == old.replace(b"\r\n", b"\n"))
        rc, out = R.run_command(w.bins.dash + ["--dir", w.data], w.dir, os.path.join(w.dir, "second.out"), 15, w.env)
        run.check("a second dashboard on the same port exits 0 and says so", "eq", [0, True], [rc, "already running" in out.lower()])
        rc, out = R.run_command(w.bins.dash + ["--version"], w.dir, os.path.join(w.dir, "version.out"), 15, w.env)
        run.check("--version prints the version /api/ping gives", "eq", [0, True], [rc, p["version"] in out])
    with run.unit("G2-START"):
        r = w.ok("/api/server/start")
        run.check("already on the first start", "ne", True, r.get("already"))
        s = w.state()["server"]
        run.check("phase, pid", "eq", ["running", r["pid"]], [s["phase"], s["pid"]])
        run.check("the pid is the one llama-server running", "eq", [r["pid"]], list(w.pids()))
        run.check("llama-server answers", "eq", 200, call("GET", w.router + "/health", timeout=5).status)
        again = together(*[lambda: w.api("/api/server/start") for _ in range(3)])
        run.check("three starts at once change nothing", "eq", [[True, True, r["pid"]]] * 3, [[a["ok"], a.get("already"), a.get("pid")] for a in again])
        run.check("still one llama-server", "eq", [r["pid"]], list(w.pids()))
    with run.unit("G2-LOAD"):
        w.load("alpha")
        s = w.state()
        run.check("children", "eq", [1, 2], [s["server"]["children"], len(w.pids())])
        m = w.model("alpha", s)
        run.check("slots seen", "ge", 1, len(m["stats"]["slots"]))
        r = w.api("/api/models/load", {"model": "alpha"})
        run.check("load twice", "eq", [True, True], [r["ok"], r.get("already")])
        time.sleep(1.5)
        run.check("watching loads nothing by itself", "eq", ["unloaded", "unloaded"], [w.model(x)["status"] for x in ("beta", "vision")])
    with run.unit("G2-ACTIVITY"):
        w.set_fake(gen_tps=150)
        seen = []

        def watch():
            end = time.time() + 5.5
            while time.time() < end:
                x = w.model("alpha")["stats"]
                if x and x["busy"]:
                    seen.append((x["tps_live"], max(y["ctx_used"] for y in x["slots"])))
                time.sleep(0.15)
        g, _ = together(lambda: w.gen("alpha", words("act", 40), 600), watch)
        run.need("the generation itself", "eq", [200, 600], [g.status, len(g.text.split())])
        run.need("busy readings during a 4 s generation", "ge", 3, len(seen))
        run.check("busy readings that show 0 tok/s", "eq", 0, sum(x[0] == 0 for x in seen))
        run.check("live tok/s, middle reading, for 150 tok/s", "near", [150, 75], sorted(x[0] for x in seen)[len(seen) // 2])
        run.check("context use seen", "ge", 100, max(x[1] for x in seen))
        x = wait(lambda: (lambda x: x if x["busy"] == 0 and x["tokens_out"] >= 600 else None)(w.model("alpha")["stats"]), 10, "idle again, with the 600 tokens in the total")
        run.check("tps_avg after a call at 150 tok/s", "near", [150, 40], x["tps_avg"])
        w.set_fake(gen_tps=600)
        g = w.gen("alpha", words("fast", 40), 300)
        # The speed of the LAST call. An average of both calls would be about 194.
        wait(lambda: w.model("alpha")["stats"]["tps_avg"] > 400, 6, "stats.tps_avg is the last finished call's speed, about 600")
    with run.unit("G2-FIELDS"):
        s = w.state()
        bad = lacks("", s) + lacks("server", s["server"]) + lacks("profile", s["profile"]) + lacks("model", w.model("alpha", s)) + lacks("stats", w.model("alpha", s)["stats"])
        bad += lacks("slot", w.model("alpha", s)["stats"]["slots"][0]) + (lacks("call", s["calls"][-1]) if s["calls"] else ["no call"])
        run.check("old fields that are missing from /api/state", "eq", [], bad)
        run.check("port, url, exe, models_max", "eq", [w.rport, w.router, w.bins.fake, 2], [s["server"][k] for k in ("port", "url", "exe", "models_max")])
        run.check("the log's tail is there, 120 lines at most", "eq", True, 1 <= len(s["log"]) <= 120)
        h = w.fetch("/api/history")
        run.check("/api/history without a metric, as /classic asks", "eq", [900, ["alpha"]], [h["seconds"], sorted(h["models"])])
        cs = w.fetch("/api/calls")["calls"]
        run.check("/api/calls holds the two calls, oldest first", "eq", [600, 300], [c["out_tokens"] for c in cs])
        run.check("/api/calls?n=1", "eq", [300], [c["out_tokens"] for c in w.calls("n=1")])
        run.check("/api/calls?n=rubbish is not an error", "eq", 200, w.get("/api/calls?n=x").status)
    with run.unit("G2-EVICT"):
        w.load("beta")
        run.check("alpha stays with room for two", "eq", "loaded", w.model("alpha")["status"])
        w.load("vision")
        s = wait(lambda: (lambda s: s if [m["status"] for m in s["models"]].count("loaded") == 2 and s["server"]["children"] == 2 else None)(w.state()), 15, "exactly two models stay loaded after the third load")
        run.check("the model just loaded is one of them", "eq", "loaded", w.model("vision", s)["status"])
    with run.unit("G2-UNLOAD"):
        w.ok("/api/models/unload", {"model": "vision"})
        run.check("right after", "in", ["unloading", "unloaded"], w.model("vision")["status"])
        w.wait_status("vision", "unloaded")
        r = w.api("/api/models/unload", {"model": "vision"})
        run.check("unload twice", "eq", [True, True], [r["ok"], r.get("already")])
        w.ok("/api/models/unload-all")
        wait(lambda: len(w.pids()) == 1 and w.state()["server"]["children"] == 0, 10, "unload-all leaves the router alone")
        run.check("all shown unloaded, server running", "eq", ["running", True], [w.state()["server"]["phase"], all(m["status"] in ("unloaded",) for m in w.state()["models"])])
    with run.unit("G2-BAD-MODEL"):
        pid = w.state()["server"]["pid"]
        w.api("/api/models/load", {"model": "missing"})
        w.wait_status("missing", "failed", 15)
        r = w.api("/api/models/load", {"model": "nobody"})
        run.check("an id not in models.ini", "eq", False, r["ok"])
        run.check("and the reason", "hasi", "models.ini", r["error"])
        w.set_fake(die_load=["beta"])
        w.api("/api/models/load", {"model": "beta"})
        w.wait_status("beta", "failed", 15)  # llama-server itself would say 'loading' for ever
        w.set_fake(die_load=[])
        w.load("alpha")
        run.check("the server lived through it", "eq", ["running", pid], [w.state()["server"][k] for k in ("phase", "pid")])
    with run.unit("G2-STOP"):
        w.load("beta")
        pids = list(w.pids())
        run.check("llama-servers before", "eq", 3, len(pids))
        run.control("something-left-running", "eq", [], leftovers(w, pids), pids)
        r = w.ok("/api/server/stop")
        run.check("already", "ne", True, r.get("already"))
        run.check("processes left", "eq", [], leftovers(w, pids))
        run.check("the port is free", "eq", False, R.port_open(w.rport))
        s = w.state()
        run.check("phase and models after", "eq", ["stopped", True], [s["server"]["phase"], all(m["status"] == "unloaded" for m in s["models"])])
        for _ in range(3):
            w.ok("/api/server/start")
            w.ok("/api/server/stop")
        run.check("after three quick cycles", "eq", ["stopped", {}], [w.state()["server"]["phase"], w.pids()])


def _addresses():
    try:
        return socket.gethostbyname_ex(socket.gethostname())[2]
    except OSError:
        return []


def crash_and_adopt(run):
    w1, w2 = R.free_port(), R.free_port()
    w = run.world("adopt", watch=(w1, w2))
    with run.unit("G2-CRASH"):
        w.up("alpha")
        pid = w.state()["server"]["pid"]
        kids = [p for p in w.pids() if p != pid]
        os.kill(pid, signal.SIGKILL)
        s = wait(lambda: (lambda s: s if s["server"]["phase"] == "crashed" else None)(w.state()), 10, "phase becomes crashed")
        run.check("a message", "eq", True, bool(s["server"]["message"]))
        wait(lambda: not leftovers(w, kids), 10, "the model processes are gone too")
        wait(lambda: all(m["status"] == "unloaded" for m in w.state()["models"]), 5, "models show unloaded")
        r = w.ok("/api/server/start")
        run.check("start after a crash gives a new process", "eq", [False, "running"], [r["pid"] == pid, w.state()["server"]["phase"]])
    for name, sig in (("SIGKILL", signal.SIGKILL), ("SIGTERM", signal.SIGTERM)):
        with run.unit("G2-ADOPT-" + name):
            if w.dash.poll() is not None:
                w.start_dash()
            w.load("alpha")
            pid, port, pids = w.state()["server"]["pid"], w.model("alpha")["port"], set(w.pids())
            w.end_dash(sig)
            time.sleep(1.5)
            run.check("server and model still run without the dashboard", "eq", sorted(pids), sorted(w.pids()))
            run.check("and still answer", "eq", [200, 5], (lambda g: [g.status, len(g.text.split())])(w.gen("alpha", "still here " + name, 5)))
            w.start_dash()
            s = w.state()
            run.check("adopted: phase and pid", "eq", ["running", pid], [s["server"]["phase"], s["server"]["pid"]])
            run.check("the model is still loaded, on its port", "eq", ["loaded", port], [w.model("alpha", s)[k] for k in ("status", "port")])
            run.check("no llama-server was added or replaced", "eq", sorted(pids), sorted(w.pids()))
    with run.unit("G2-WATCHED"):
        sim = w.single("beta", w1)
        look = lambda p: next(x for x in w.state()["watched"] if x["port"] == p)  # noqa: E731
        e = wait(lambda: (lambda e: e if e["up"] and e["model"] and (e["stats"] or {}).get("slots_ok") else None)(look(w1)), 15, "the watched server is seen")
        run.check("watched entry", "eq", [True, "beta.gguf", sim.pid, "w0"], [e[k] for k in ("llama", "model", "pid", "name")])
        run.check("old fields missing from a watched entry", "eq", [], lacks("watched", e))
        w.set_fake(gen_tps=150)
        seen = []

        def watch():
            for _ in range(16):
                x = look(w1)["stats"]
                seen.append(bool(x and x["busy"] and x["tps_live"] > 1))
                time.sleep(0.2)
        together(lambda: R.generate("http://127.0.0.1:%d/completion" % w1, {"prompt": "a b c", "n_predict": 450}), watch)
        run.check("its generation is seen", "eq", True, any(seen))
        with socket.socket() as other:
            other.bind(("127.0.0.1", w2))
            other.listen(5)
            e = wait(lambda: (lambda e: e if e["up"] else None)(look(w2)), 10, "a foreign listener is seen")
            run.check("a foreign listener is not llama", "eq", False, e["llama"])
            r = w.api("/api/watched/stop", {"port": w2})
            run.check("stopping a foreign program is refused", "eq", [False, True], [r["ok"], "not llama-server" in r["error"]])
            run.check("and it still listens", "eq", True, R.port_open(w2))
        run.check("a port that is not watched is refused", "eq", False, w.api("/api/watched/stop", {"port": w.rport})["ok"])
        r = w.ok("/api/watched/stop", {"port": w1})
        run.check("the watched server is stopped", "eq", [False, False], [R.port_open(w1), r.get("already") is True])
        wait(lambda: not look(w1)["up"], 10, "it shows as off")
        r = w.api("/api/watched/stop", {"port": w1})
        run.check("stop it twice", "eq", [True, True], [r["ok"], r.get("already")])
        run.check("our own server is untouched", "eq", "running", w.state()["server"]["phase"])
    with run.unit("G2-RESCAN"):
        with open(w.model_path("brand-new"), "wb") as fh:
            fh.truncate(4096)
        run.check("first rescan", "eq", ["brand-new"], w.ok("/api/models/rescan")["added"])
        run.check("second rescan", "eq", [], w.ok("/api/models/rescan")["added"])
        run.check("sections in models.ini", "eq", 1, w.read("models.ini").count("[brand-new]"))
        wait(lambda: w.model("brand-new"), 5, "the new model is in /api/state")
    with run.unit("G2-PORTS"):
        w.ok("/api/server/stop")
        with socket.socket() as s:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            s.bind(("127.0.0.1", w.rport))
            s.listen(5)
            t0 = time.time()
            r = w.api("/api/server/start")
            run.check("start on a taken port", "eq", [False, True, True], [r["ok"], "in use" in r["error"], time.time() - t0 < 8])
            run.check("phase after it", "eq", "stopped", w.state()["server"]["phase"])
        w.end_dash()
        w.cfg["server_exe"] = w.bins.fake + ".nope"
        w.save_cfg()
        w.start_dash()
        r = w.api("/api/server/start")
        run.check("a server_exe that is not there", "eq", [False, True], [r["ok"], "not found" in r["error"]])
        w.end_dash()
        with socket.socket() as s:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            s.bind(("127.0.0.1", w.port))
            s.listen(5)
            rc, _ = R.run_command(w.bins.dash + ["--dir", w.data], w.dir, os.path.join(w.dir, "taken.out"), 15, w.env)
            run.check("exit code when another program holds the dashboard's port", "eq", 2, rc)


def foreign(run):
    """Servers of the same name that the dashboard did not start and that nobody asked it to watch."""
    w = run.world("foreign")
    with run.unit("G2-NOT-OURS"):
        away, here = w.single("beta", R.free_port()), w.single("beta", w.rport)
        r = w.api("/api/server/start")
        run.check("start on a port that another llama-server holds", "eq", [False, True], [r["ok"], "in use" in r["error"]])
        w.post("/api/server/stop", {"confirm": True})
        time.sleep(2)
        run.check("Stop leaves both alone", "eq", [True, True], [R.alive(p.pid) for p in (away, here)])
        w.end_dash()
        w.start_dash()
        time.sleep(1.5)
        w.post("/api/server/stop", {"confirm": True})
        run.check("so does a dashboard that starts beside them", "eq", [True, True], [R.alive(p.pid) for p in (away, here)])
        here.kill()
        here.wait()
        w.up("alpha")
        pid = w.state()["server"]["pid"]
        os.kill(pid, signal.SIGKILL)
        wait(lambda: w.state()["server"]["phase"] == "crashed", 10, "the crash of our own server is noticed")
        w.up("alpha")
        w.ok("/api/models/unload-all")
        w.ok("/api/server/stop")
        time.sleep(1)
        run.check("the other one lives through our crash, start, unload and stop", "eq", [True, 200], [R.alive(away.pid), call("GET", "http://127.0.0.1:%s/health" % away.args[away.args.index("--port") + 1], timeout=3).status])
        run.check("and ours is gone", "eq", [], [p for p in w.pids() if p != away.pid])


def profiles(run):
    fleet = R.free_port()
    prof = {"small": {"description": "two small models", "refuse_if_shiro_running": True, "models": [{"id": "alpha", "role": "writer", "ctx": 2048, "slots": 1}, {"id": "beta", "role": "grader", "ctx": 3072, "slots": 2}]},
            "other": {"description": "other settings", "models": [{"id": "alpha", "ctx": 8192, "slots": 1}, {"id": "gamma", "ctx": 1024, "slots": 1}]},
            "bad": {"models": [{"id": "no-such-model"}]}, "broken": {"models": [{"id": "alpha"}, {"id": "missing"}]}}
    w = run.world("profiles", models=("alpha", "beta", "gamma"), profiles=prof, watch=(fleet,), start=False)
    w.write("models.ini", w.read("models.ini") + "\n[missing]\nmodel = %s\n" % w.model_path("not-there"))
    w.start_dash()
    apply = lambda n: w.api("/api/profile/apply", {"name": n})  # noqa: E731
    row = lambda rec, m: next((x for x in rec["models"] if x["id"] == m), {})  # noqa: E731
    with run.unit("G2-PROFILE-APPLY"):
        p = w.fetch("/api/profiles")
        run.check("/api/profiles", "eq", [sorted(prof), None], [sorted(p["profiles"]), p["active"]])
        for n, why in (("nope", None), ("bad", "models.ini"), ("broken", "missing")):
            r = apply(n)
            run.check("profile %s is refused" % n, "eq", False, r["ok"])
            if why:
                run.check("%s: the reason" % n, "hasi", why, r["error"])
        run.check("a refused profile starts nothing", "eq", {}, w.pids())
        r = apply("small")
        run.need("apply small: %s" % r.get("error"), "eq", [True, True], [r["ok"], r.get("restarted")])
        rec, s = r["record"], w.state()
        pid = s["server"]["pid"]
        run.check("record: ready, pid, pid is the listener", "eq", [True, pid, True], [rec["ready"], rec["server"]["pid"], rec["server"]["pid_is_listener"]])
        run.check("record: role, context and slots as asked", "eq", [["writer", 2048, 1], ["grader", 3072, 2]], [[row(rec, m).get(k) for k in ("role", "ctx", "slots")] for m in ("alpha", "beta")])
        run.check("record: build and command", "eq", [True, True], [bool(rec["server"]["build"]), bool(rec["server"]["command"])])
        run.check("record files", "eq", [True, True], [os.path.isfile(rec["file"]), os.path.isfile(os.path.join(w.data, "logs", "last_profile_apply.json"))])
        run.check("llama-server's own slots", "eq", [[2048], [3072, 3072]], [w.slots("alpha"), w.slots("beta")])
        run.check("state: active profile", "eq", "small", s["profile"]["active"])
        run.check("state: last check", "eq", True, (s["profile"]["check"] or {}).get("ready"))
        g = w.gen("alpha", words("inprofile", 20), 33)
        c = wait(lambda: next((c for c in w.calls() if c["task"] == g.task and c["model"] == "alpha"), None), 5, "a call under the profile is recorded")
        run.check("its profile and output", "eq", ["small", 33], [c["profile"], c["out_tokens"]])
    with run.unit("G2-PROFILE-AGAIN"):
        pid = w.state()["server"]["pid"]
        r = apply("small")
        run.check("apply again: ready, not restarted, same pid", "eq", [True, False, pid], [r["ok"], r.get("restarted"), w.state()["server"]["pid"]])
        w.ok("/api/models/load", {"model": "gamma"})
        w.wait_status("gamma", "loaded")
        r = apply("small")
        run.check("apply after a model was loaded by hand", "eq", [True, False], [r["ok"], r.get("restarted")])
        wait(lambda: [w.model(m)["status"] for m in ("alpha", "beta", "gamma")] == ["loaded", "loaded", "unloaded"], 5, "exactly the profile's models are loaded")
        r = apply("other")
        run.need("apply other: %s" % r.get("error"), "eq", [True, True], [r["ok"], r.get("restarted")])
        run.check("the old server is gone, a new one runs", "eq", [False, True], [R.alive(pid), w.state()["server"]["pid"] in w.pids()])
        run.check("slots of the new profile", "eq", [[8192], [1024]], [w.slots("alpha"), w.slots("gamma")])
        run.check("/api/profile/ready", "eq", True, w.fetch("/api/profile/ready")["ready"])
        o = w.fetch("/api/profile/ready?name=small")
        run.check("ready for a profile that is not set up", "eq", [False, True], [o["ready"], bool(o["problems"])])
    with run.unit("G2-PROFILE-BLOCK"):
        pid = w.state()["server"]["pid"]
        sim = w.single("beta", fleet)
        r = apply("small")
        run.check("apply with a watched server up", "eq", [False, True], [r["ok"], str(fleet) in r.get("error", "")])
        run.check("the refused apply changed nothing", "eq", [pid, "other"], [w.state()["server"]["pid"], w.state()["profile"]["active"]])
        run.check("a warning that the card is shared", "eq", True, any(str(fleet) in x or "sharing" in x for x in w.fetch("/api/profile/ready")["warnings"]))
        sim.kill()
        sim.wait()
        w.end_dash()
        w.start_dash()
        s = w.state()
        run.check("the profile outlives the dashboard", "eq", [pid, "other"], [s["server"]["pid"], s["profile"]["active"]])
        run.check("and is still ready", "eq", True, w.fetch("/api/profile/ready")["ready"])
        w.ok("/api/server/stop")
        run.check("no active profile after Stop", "eq", None, w.state()["profile"]["active"])
        w.ok("/api/server/start")
        run.check("nor after a plain start", "eq", [None, False], [w.state()["profile"]["active"], w.fetch("/api/profile/ready")["ready"]])


def settings(run):
    prof = {"small": {"models": [{"id": "alpha", "role": "writer", "ctx": 2048, "slots": 1}, {"id": "beta", "role": "grader", "ctx": 3072, "slots": 1}]}}
    w = run.world("settings", models=("alpha", "beta", "gamma"), profiles=prof)
    save = lambda m, c, s: w.api("/api/models/settings", {"model": m, "ctx": c, "slots": s})  # noqa: E731
    conf = lambda m: [w.model(m)[k] for k in ("ctx", "slots_conf")]  # noqa: E731

    def block(m):
        return sorted(x.strip().replace(" ", "") for x in w.read("models.ini").split("[%s]" % m, 1)[1].split("\n[", 1)[0].splitlines() if x.strip())
    with run.unit("G2-SETTINGS"):
        r = save("alpha", 2048, 2)
        run.check("save while stopped", "eq", [True, False], [r["ok"], r["applied"]])
        run.check("state shows context per request, and slots", "eq", [2048, 2], conf("alpha"))
        run.check("models.ini holds the total, once", "eq", sorted(["model=" + w.model_path("alpha"), "c=4096", "parallel=2"]), block("alpha"))
        for bad in (("alpha", 100, 1), ("alpha", 4096, 99), ("alpha", 4096, "x"), ("nobody", 4096, 1), ("alpha", "many", 1)):
            run.check("settings %r are refused" % (bad,), "eq", False, save(*bad)["ok"])
        w.ok("/api/models/settings", {"model": "*", "ctx": 1536, "slots": "auto"})
        d = w.state()["defaults"]
        run.check("defaults", "eq", [1536, None], [d["ctx"], d["slots"]])
        run.check("beta follows the defaults, alpha keeps its own", "eq", [[1536, None], [2048, 2]], [conf("beta"), conf("alpha")])
        w.up("alpha", "beta")
        run.check("llama-server got them: slots of alpha, and every context of beta", "eq", [[2048, 2048], [1536]], [w.slots("alpha"), sorted(set(w.slots("beta")))])
        bport = w.model("beta")["port"]
        r = save("alpha", 3072, 1)
        run.check("edit of a loaded model reloads it alone", "eq", [True, True, ["alpha"]], [r["ok"], r["applied"], r["reloaded"]])
        run.check("its slots now", "eq", [3072], w.slots("alpha"))
        run.check("beta was not disturbed", "eq", ["loaded", bport], [w.model("beta")[k] for k in ("status", "port")])
        r = save("gamma", 1024, 1)
        run.check("edit of an unloaded model does not load it", "eq", [True, [], "unloaded"], [r["ok"], r["reloaded"], w.model("gamma")["status"]])
    with run.unit("G2-SETTINGS-PROFILE"):
        r = w.api("/api/profile/apply", {"name": "small"})
        run.need("apply small: %s" % r.get("error"), "eq", True, r["ok"])
        pid = w.state()["server"]["pid"]
        r = save("beta", 5120, 1)
        run.check("edit inside a profile", "eq", [True, ["beta"], True], [r["ok"], r["reloaded"], "small" in r["note"]])
        entry = lambda: next(x for x in json.loads(w.read("profiles.json"))["small"]["models"] if x["id"] == "beta")  # noqa: E731
        run.check("profiles.json has it too", "eq", [5120, 1], [entry().get("ctx"), entry().get("slots")])
        run.check("beta's slots", "eq", [5120], w.slots("beta"))
        r = w.api("/api/profile/apply", {"name": "small"})
        run.check("apply again does not restart", "eq", [True, False, pid], [r["ok"], r.get("restarted"), w.state()["server"]["pid"]])
        r = save("beta", 4096, "auto")
        run.check("auto slots inside a profile", "eq", [True, 4096, False], [r["ok"], entry().get("ctx"), "slots" in entry()])
        run.check("the profile is ready after the edits", "eq", True, w.fetch("/api/profile/ready")["ready"])


def stuck(run):
    prof = {"hang": {"load_timeout_s": 120, "models": [{"id": "alpha", "ctx": 2048, "slots": 1}, {"id": "beta", "ctx": 2048, "slots": 1}]}}

    def one(unit, name, prepare, begin):
        w = run.world(name, profiles=prof)
        with run.unit(unit):
            prepare(w)
            box = []

            def act():
                r = begin(w)
                box.append((r, time.time()))
            th = threading.Thread(target=act, daemon=True)
            th.start()
            wait(lambda: any(w.model_path("beta") in c for c in w.pids().values()) and w.model("beta")["status"] == "loading", 15, "beta hangs on loading")
            time.sleep(0.7)
            pids = list(w.pids())
            t0 = time.time()
            r = w.post("/api/server/stop", {"confirm": True}, 20)
            run.check("seconds until Stop has answered", "le", 5.0, time.time() - t0)
            run.check("Stop's answer", "eq", [200, True], [r.status, r.obj()["ok"]])
            run.check("llama-servers left", "eq", {}, w.pids())
            run.check("of the ones before", "eq", [], leftovers(w, pids))
            th.join(5)
            run.need("the stopped request was answered within 5 s more", "eq", 1, len(box))
            o = box[0][0].obj()
            run.check("the stopped request says ok: false and that it was stopped", "eq", [False, True], [o["ok"], "stop" in str(o.get("error")).lower()])
            time.sleep(1.5)
            run.check("nothing comes back", "eq", ["stopped", {}], [w.state()["server"]["phase"], w.pids()])
            w.set_fake(hang_load=[])
            w.ok("/api/server/start")
            run.check("and it can start again", "eq", "running", w.state()["server"]["phase"])
            w.ok("/api/server/stop")

    def reload(w):
        w.up("alpha", "beta")
        w.set_fake(hang_load=["beta"])
    together(lambda: one("G2-STOP-STUCK-APPLY", "stuck-apply", lambda w: w.set_fake(hang_load=["beta"]), lambda w: w.post("/api/profile/apply", {"name": "hang"}, 200)),
             lambda: one("G2-STOP-STUCK-RELOAD", "stuck-reload", reload, lambda w: w.post("/api/models/settings", {"model": "beta", "ctx": 1024, "slots": 1}, 200)))


def drive(run):
    return [(basics, ["G2-" + x for x in "STOPPED GUARD PAGES START LOAD ACTIVITY FIELDS EVICT UNLOAD BAD-MODEL STOP".split()]),
            (crash_and_adopt, ["G2-" + x for x in "CRASH ADOPT-SIGKILL ADOPT-SIGTERM WATCHED RESCAN PORTS".split()]),
            (foreign, ["G2-NOT-OURS"]), (profiles, ["G2-PROFILE-APPLY", "G2-PROFILE-AGAIN", "G2-PROFILE-BLOCK"]), (settings, ["G2-SETTINGS", "G2-SETTINGS-PROFILE"]),
            (stuck, ["G2-STOP-STUCK-APPLY", "G2-STOP-STUCK-RELOAD"])]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("stop_waits", "G2-STOP-STUCK-APPLY"), ("kills_on_exit", "G2-ADOPT-SIGTERM"), ("origin_ok", "G2-GUARD"), ("rename", "G2-FIELDS"), ("adopts_any", "G2-NOT-OURS")])


if __name__ == "__main__":
    sys.exit(selftest())
