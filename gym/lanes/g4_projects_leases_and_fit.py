"""G4: Projects, leases and fit. Prereg: gym/prereg/G4.json. Contract: gym/contracts/G4-artifacts.md.

Project files are written, changed and broken while the dashboard runs; leases are asked for one by one and thirty at
once; the user's buttons cut in; the fit estimate is checked against sums worked out here from the file sizes this lane
made. Who really has the card is read from llama-server, not only from the lease. Selftest: run with no argument.
"""
from __future__ import annotations

import os
import random
import re
import shutil
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import MIB, together, toml_project, wait  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G4", "Projects, leases and fit", "g4-v5"
OVER = ("released", "expired", "failed", "refused")
m = lambda i, ctx=1024, slots=1, **k: dict({"id": i, "ctx": ctx, "slots": slots}, **k)  # noqa: E731
FREE = {"allow_unattended": True}


def one(ctx, mid="alpha", **kw):
    """A project with one profile `main` on one model."""
    return toml_project({"main": ([m(mid, ctx, role="writer")], {})}, **dict(FREE, **kw))


def projects(run):
    w = run.world("projects", models=("alpha", "beta", "gamma"), profiles={"solo": {"description": "old one", "models": [{"id": "alpha", "role": "writer", "ctx": 1536, "slots": 1}]}, "both": {"models": [{"id": "beta", "ctx": 1024, "slots": 1}]}})
    listed = lambda: {p["id"]: p for p in w.fetch("/api/projects")["projects"]}  # noqa: E731
    with run.unit("G4-FILES"):
        run.check("profiles.json is project default", "eq", ["both", "solo"], sorted(p["name"] for p in listed()["default"]["profiles"]))
        w.project("novel", toml_project({"night": ([m("alpha", 2048, role="writer", min_tps=20), m("beta", 1024, 2, role="grader", flags={"cache-type-k": "q8_0"})], {"description": "two models", "load_timeout_s": 77, "flags": {"cache-ram": 128}})},
                                        name="Novel", auto_restart=True, blocked_by=["watched"], allow_unattended=True))
        p = wait(lambda: listed().get("novel"), 5, "a new file is a project without a restart")
        run.check("its own fields", "eq", ["Novel", True, True, ["watched"], None], [p[k] for k in ("name", "auto_restart", "allow_unattended", "blocked_by", "error")])
        f = p["profiles"][0]
        run.check("the profile", "eq", ["night", "two models", 77, "128"], [f["name"], f["description"], f["load_timeout_s"], f["flags"].get("cache-ram")])
        run.check("its models", "eq", [["alpha", "writer", 2048, 1, 20.0], ["beta", "grader", 1024, 2, None]], [[x["id"], x["role"], x["ctx"], x["slots"], x["min_tps"]] for x in f["models"]])
        run.check("a model's flags", "eq", "q8_0", f["models"][1]["flags"].get("cache-type-k"))
        w.project("novel", toml_project({"night": ([m("alpha", 3072)], {})}, name="Novel II", allow_unattended=True))
        wait(lambda: listed()["novel"]["name"] == "Novel II" and listed()["novel"]["profiles"][0]["models"][0]["ctx"] == 3072, 5, "a changed file is read again")
        os.remove(os.path.join(w.data, "projects", "novel.toml"))
        wait(lambda: "novel" not in listed(), 5, "a removed file is no project any more")
    with run.unit("G4-BROKEN"):
        w.project("good", one(2048))
        w.project("zbad", "name = \"Broken\nthis is = = not toml [[[")
        p = wait(lambda: (lambda d: d if "good" in d and "zbad" in d else None)(listed()), 5, "both files are listed")
        run.check("the broken one has an error, the others none", "eq", [True, None, None], [bool(p["zbad"]["error"]), p["good"]["error"], p["default"]["error"]])
        r = w.api("/api/lease", {"project": "zbad", "profile": "main"})
        run.check("a lease for the broken project", "eq", False, r["ok"] and r["lease"]["status"] not in ("refused", "failed"))
        x = w.hold("good", "main")
        run.check("the good project works beside it", "eq", [2048], w.slots("alpha"))
        w.ok("/api/lease/release", {"id": x["id"]})
        os.remove(os.path.join(w.data, "projects", "zbad.toml"))
    with run.unit("G4-UNKNOWN-KEYS"):
        text = toml_project({"main": ([m("alpha", 1700, slotz=2)], {"load_timeout": 9})}, name="Typo", auto_restrt=True, **FREE)
        w.project("typo", text)
        p = wait(lambda: listed().get("typo"), 5, "the project is listed")
        run.check("no error, and the rest of it counts", "eq", [None, "Typo", 1700], [p["error"], p["name"], p["profiles"][0]["models"][0]["ctx"]])
        for key in ("auto_restrt", "load_timeout", "slotz"):
            line = next(i for i, x in enumerate(text.splitlines(), 1) if key + " =" in x)
            run.check("a warning names %s and its line, %d" % (key, line), "eq", True, any(key in x and re.search(r"\b%d\b" % line, x) for x in p["warnings"]) or p["warnings"])
        run.check("a clean project has no warnings", "eq", [], listed()["good"]["warnings"])
        x = w.hold("typo", "main")
        run.check("it works all the same", "eq", [1700], w.slots("alpha"))
        w.ok("/api/lease/release", {"id": x["id"]})
        os.remove(os.path.join(w.data, "projects", "typo.toml"))
    with run.unit("G4-NAMES"):
        w.project("aaa", toml_project({"shared": ([m("alpha", 1111)], {}), "solo": ([m("alpha", 1222)], {})}, **FREE))
        w.project("bbb", toml_project({"shared": ([m("alpha", 1333)], {})}, **FREE))
        wait(lambda: {"aaa", "bbb"} <= set(listed()), 5, "both projects are listed")
        r = w.api("/api/profile/apply", {"name": "shared"})
        run.check("a bare name in two projects is refused, and lists both", "eq", [False, True, True], [r["ok"], "aaa/shared" in r["error"], "bbb/shared" in r["error"]])
        o = w.fetch("/api/profile/ready?name=shared")
        run.check("so does /api/profile/ready", "eq", [False, True, True], [o["ready"], any("aaa/shared" in p for p in o["problems"]), any("bbb/shared" in p for p in o["problems"])])
        r = w.api("/api/profile/apply", {"name": "bbb/shared"})
        run.check("project/profile picks one", "eq", [True, [1333]], [r["ok"], w.slots("alpha")])
        s = w.state()["profile"]
        run.check("the state says whose profile is set up", "eq", ["shared", "bbb"], [s["active"], s["active_project"]])
        run.check("readiness names its project, and is ready only for the one that is set up", "eq", [["bbb", True], ["aaa", False]], [[o["project"], o["ready"]] for o in (w.fetch("/api/profile/ready?name=%s/shared" % p) for p in ("bbb", "aaa"))])
        w.set_fake(load_ms=1500)
        _, seen = together(lambda: w.api("/api/profile/apply", {"name": "aaa/shared", "confirm": True}), lambda: wait(lambda: (lambda p: p if p["applying"] else None)(w.state()["profile"]), 6, "the state shows a set-up at work"))
        run.check("while it is set up: name and project", "eq", ["shared", "aaa"], [seen["applying"], seen["applying_project"]])
        w.set_fake(load_ms=200)
        r = w.api("/api/profile/apply", {"name": "solo", "confirm": True})
        run.check("a TOML profile hides the profiles.json one of the same bare name", "eq", [True, [1222]], [r["ok"], w.slots("alpha")])
        r = w.api("/api/profile/apply", {"name": "default/solo", "confirm": True})
        run.check("default/solo is the profiles.json one", "eq", [True, [1536]], [r["ok"], w.slots("alpha")])
        w.ok("/api/server/stop", {"confirm": True})
    with run.unit("G4-IMPORT"):
        before = w.read("profiles.json")
        w.ok("/api/projects/import")
        p = wait(lambda: listed().get("imported"), 5, "projects/imported.toml is a project")
        run.check("its profiles", "eq", [["both", ["beta", 1024, 1]], ["solo", ["alpha", 1536, 1]]], sorted([f["name"], [f["models"][0][k] for k in ("id", "ctx", "slots")]] for f in p["profiles"]))
        run.check("profiles.json is left alone", "eq", before, w.read("profiles.json"))
        w.write("projects/imported.toml", "# mine now\n" + w.read("projects/imported.toml"))
        mine = w.read("projects/imported.toml")
        w.post("/api/projects/import")
        R.run_command(w.bins.dash + ["import", "--dir", w.data], w.dir, os.path.join(w.dir, "import1.out"), 15, w.env)
        run.check("a file that is there is never overwritten, by the page or the command", "eq", mine, w.read("projects/imported.toml"))
        os.remove(os.path.join(w.data, "projects", "imported.toml"))
        rc, out = R.run_command(w.bins.dash + ["import", "--dir", w.data], w.dir, os.path.join(w.dir, "import2.out"), 15, w.env)
        run.check("llama-dash import writes it too", "eq", [0, True], [rc, os.path.isfile(os.path.join(w.data, "projects", "imported.toml"))])
    with run.unit("G4-EDIT"):
        w.api("/api/server/stop", {"confirm": True})  # whatever an earlier unit left on the card
        text = "# top comment\n" + toml_project({"main": ([m("alpha", 2048, role="writer")], {}), "side": ([m("alpha", 900)], {})}, **FREE).replace("models = [", "# keep me\nmodels = [", 1)
        w.project("edited", text)
        wait(lambda: "edited" in listed(), 5, "the project is listed")
        x = w.hold("edited", "main")
        r = w.ok("/api/models/settings", {"model": "alpha", "ctx": 2560, "slots": 2, "confirm": True})
        f = lambda n: next(f for f in listed()["edited"]["profiles"] if f["name"] == n)["models"][0]  # noqa: E731
        wait(lambda: [f("main")["ctx"], f("main")["slots"]] == [2560, 2], 5, "the active profile's file has the new context and slots")
        new = w.read("projects/edited.toml")
        run.check("its comments are kept", "eq", [True, True], ["# top comment" in new, "# keep me" in new])
        run.check("the other profile is untouched", "eq", 900, f("side")["ctx"])
        run.check("llama-server has it", "eq", [2560, 2560], w.slots("alpha"))
        run.check("reloaded", "eq", ["alpha"], r["reloaded"])
        w.post("/api/lease/release", {"id": x["id"]})


def leases(run):
    fleet = R.free_port()
    pr = {"one": one(1024), "two": one(2048), "three": one(3072, "beta"), "blocked": one(1024, blocked_by=["shiro"])}
    w = run.world("leases", projects=pr, groups={"shiro": {"ports": [fleet], "names": {str(fleet): "phi"}}})
    with run.unit("G4-LEASE"):
        t0 = time.time()
        a = w.ask("one", "main", ttl_s=300, name="night run")
        run.check("the answer comes at once: seconds", "le", 2.0, time.time() - t0)
        run.check("status in the answer", "in", ["queued", "preparing", "active"], a["status"])
        a = w.wait_lease(a["id"], "active")
        run.check("active: project, profile, ttl, not implicit", "eq", ["one", "main", 300, False], [a[k] for k in ("project", "profile", "ttl_s", "implicit")])
        w.wait_status("alpha", "loaded", 5)
        run.check("the server really has the profile", "eq", [1024], w.slots("alpha"))
        run.check("state names the holder", "eq", a["id"], (w.state()["lease"]["holder"] or {}).get("id"))
        run.check("the run it opened", "eq", ["one", "active", "night run"], (lambda r: [r["project"], r["status"], r["name"]])(w.fetch("/api/runs/%d" % a["run_id"])["run"]))
        run.check("asking again for what it holds gives the same lease", "eq", a["id"], w.ask("one", "main")["id"])
        run.check("an unknown lease id", "eq", 404, w.get("/api/lease?id=nope").status)
        run.check("an unknown project, an unknown profile", "eq", [False, False], [w.api("/api/lease", {"project": x, "profile": y})["ok"] for x, y in (("nobody", "main"), ("one", "nothing"))])
    with run.unit("G4-QUEUE"):
        b, c = w.ask("two", "main"), w.ask("three", "main")
        run.check("two more projects wait in order", "eq", [["queued", 1], ["queued", 2]], [[w.lease(x["id"])[k] for k in ("status", "place")] for x in (b, c)])
        run.check("state shows the queue", "eq", ["two", "three"], [x["project"] for x in w.state()["lease"]["queue"]])
        d = w.ask("blocked", "main", wait=False)
        run.check("wait: false with the card taken is refused, naming the holder", "eq", ["refused", True], [d["status"], "one" in d["message"].lower()])
        pid = w.state()["server"]["pid"]
        w.ok("/api/lease/release", {"id": a["id"]})
        run.check("released", "eq", "released", w.lease(a["id"])["status"])
        w.wait_lease(b["id"], "active")
        run.check("first come, first served; the card has two's profile", "eq", ["queued", 1, [2048]], [w.lease(c["id"])["status"], w.lease(c["id"])["place"], w.slots("alpha")])
        w.ok("/api/lease/release", {"id": b["id"]})
        w.wait_lease(c["id"], "active")
        run.check("then three", "eq", [3072], w.slots("beta"))
        run.check("renewing a lease that is over", "eq", False, w.api("/api/lease/renew", {"id": a["id"]})["ok"])
        w.ok("/api/lease/release", {"id": c["id"]})
        time.sleep(0.5)
        run.check("models stay loaded after a release", "eq", "loaded", w.model("beta")["status"])
        run.check("the first server was replaced for another profile", "ne", pid, w.state()["server"]["pid"])
    with run.unit("G4-BLOCKED"):
        sim = w.single("beta", fleet)
        d = w.ask("blocked", "main")
        d = w.wait_lease(d["id"], "refused", timeout=5)
        run.check("refused, naming the port", "has", str(fleet), d["message"])
        x = w.hold("one", "main")
        run.check("a project without blocked_by is not held up", "eq", "active", x["status"])
        w.ok("/api/lease/release", {"id": x["id"]})
        sim.kill()
        sim.wait()
    with run.unit("G4-EXPIRY"):
        x = w.hold("one", "main", ttl_s=4)
        t0 = time.time()
        for _ in range(3):
            time.sleep(2)
            w.ok("/api/lease/renew", {"id": x["id"]})
        run.check("alive after 6 s of renewals with ttl 4", "eq", "active", w.lease(x["id"])["status"])
        w.set_fake(gen_tps=40)
        g = w.gen("alpha", "tell me more", 280, stream=True)  # 7 s without a renew
        run.check("a call in progress for 7 s keeps it alive", "eq", [280, "active"], [g.pieces, w.lease(x["id"])["status"]])
        t0 = time.time()
        w.set_fake(gen_tps=400)
        time.sleep(1.5)
        run.check("a finished call counts as a sign of life", "eq", "active", w.lease(x["id"])["status"])
        w.wait_lease(x["id"], "expired", timeout=8)
        run.check("seconds from the last sign of life to expiry, ttl 4", "near", [4.5, 2.0], time.time() - t0)
        run.check("the run is closed", "ne", "active", w.fetch("/api/runs/%d" % x["run_id"])["run"]["status"])
        run.check("and the card is free for the next", "eq", "active", w.hold("two", "main")["status"])


def overlaps(spans):
    """Pairs of leases that were active at the same moment, from [(id, from, to)]."""
    s = sorted(spans, key=lambda x: x[1])
    return [(a[0], b[0]) for i, a in enumerate(s) for b in s[i + 1:] if b[1] < a[2]]


def race(run):
    pr = {"p%d" % i: one(512 * (i + 1)) for i in range(5)}
    w = run.world("race", projects=pr, fake={"load_ms": 60})
    with run.unit("G4-RACE"):
        stop, first, last, wrong, lock = threading.Event(), {}, {}, [], threading.Lock()

        def watch():
            while not stop.is_set():
                time.sleep(0.03)
                try:
                    s = w.state()["lease"]
                except R.Miss:  # the end of the run, or a slow answer: the clients' own look at the leases goes on
                    continue
                ids = [x["id"] for x in [s["holder"]] + s["queue"] if x and x["status"] in ("preparing", "active")]
                if len(ids) > 1:
                    wrong.append(ids)

        def client(k):
            rng = random.Random(k)
            p = "p%d" % (k % 5)
            for _ in range(2):
                x = w.ask(p, "main", ttl_s=60)
                x = w.wait_lease(x["id"], "active", *OVER, timeout=100)
                if x["status"] != "active":
                    continue  # another client of the same project shared this lease and has released it
                t0 = time.time()
                ctx = w.slots("alpha")
                y = w.lease(x["id"])
                t1 = time.time()
                if y["status"] == "active":  # active from t0 to t1 at least: who else was?
                    with lock:
                        first[x["id"]], last[x["id"]] = min(first.get(x["id"], t0), t0), max(last.get(x["id"], t1), t1)
                        if ctx != [512 * (k % 5 + 1)]:
                            wrong.append("%s holds the lease, and llama-server has %s" % (p, ctx))
                time.sleep(rng.random() * 0.1)
                w.post("/api/lease/release", {"id": x["id"]})
        th = threading.Thread(target=watch, daemon=True)
        th.start()
        try:
            together(*[lambda k=k: client(k) for k in range(15)])
        finally:
            stop.set()
            th.join(5)
        spans = [(i, first[i], last[i]) for i in first]
        run.check("moments with two leases at work, or a lease without its card, among 30 requests of 5 projects", "eq", [], wrong[:5])
        run.check("leases seen active at the same time", "eq", [], overlaps(spans))
        run.check("different leases that got the card", "ge", 5, len(spans))
        run.check("the queue is empty in the end", "eq", [None, []], [w.state()["lease"]["holder"], w.state()["lease"]["queue"]])
        run.control("two-at-once", "eq", [], overlaps([("a", 1.0, 3.0), ("b", 2.0, 4.0), ("c", 5.0, 6.0)]))


def allow(run):
    pr = {"asks": toml_project({"main": ([m("alpha", 1024)], {})}), "free": one(2048), "asks2": toml_project({"main": ([m("beta", 1024)], {})})}
    w = run.world("allow", projects=pr)
    with run.unit("G4-ALLOW"):
        a = w.ask("asks", "main")
        w.wait_lease(a["id"], "needs_allow", timeout=5)
        time.sleep(1.5)
        run.check("nothing starts before Allow", "eq", ["needs_allow", {}], [w.lease(a["id"])["status"], w.pids()])
        b = w.hold("free", "main")
        run.check("a waiting Allow does not block those behind it", "eq", ["active", "needs_allow"], [b["status"], w.lease(a["id"])["status"]])
        w.ok("/api/lease/release", {"id": b["id"]})
        w.ok("/api/lease/allow", {"id": a["id"]})
        w.wait_lease(a["id"], "active")
        run.check("after Allow the profile is up", "eq", [1024], w.slots("alpha"))
        w.ok("/api/lease/release", {"id": a["id"]})
        a = w.ask("asks", "main")
        w.wait_lease(a["id"], "needs_allow", timeout=5)
        run.check("Allow was for that one lease: the next asks again", "eq", "needs_allow", w.lease(a["id"])["status"])
    with run.unit("G4-DENY"):
        x = w.ask("asks2", "main")
        w.wait_lease(x["id"], "needs_allow", timeout=5)
        w.ok("/api/lease/deny", {"id": x["id"]})
        run.check("Deny gives refused", "eq", "refused", w.lease(x["id"])["status"])
        time.sleep(1)
        run.check("and beta was not loaded", "ne", "loaded", w.model("beta")["status"])
        h = w.hold("free", "main")
        q = w.ask("asks2", "main")
        run.check("behind a holder it is queued", "eq", "queued", w.lease(q["id"])["status"])
        w.ok("/api/lease/deny", {"id": q["id"]})
        run.check("Deny works on a queued lease too, and leaves the holder", "eq", ["refused", "active", False], [w.lease(q["id"])["status"], w.lease(h["id"])["status"], q["id"] in [x["id"] for x in w.state()["lease"]["queue"]]])


def stop_and_queue(run):
    pr = {"one": one(1024), "two": one(2048), "three": one(3072, "beta"), "late": one(1536)}
    w = run.world("stopqueue", projects=pr)
    with run.unit("G4-STOP-QUEUE"):
        a = w.hold("one", "main")
        b, c = w.ask("two", "main"), w.ask("three", "main")
        run.check("two projects that may run unattended wait", "eq", ["queued", "queued"], [w.lease(x["id"])["status"] for x in (b, c)])
        w.ok("/api/server/stop", {"confirm": True})
        for x in (b, c):
            w.wait_lease(x["id"], "needs_allow", timeout=2)
        end, seen = time.time() + 5, {}
        while time.time() < end and not seen:
            seen = w.pids()
            time.sleep(0.1)
        run.check("llama-servers in the 5 s after Stop", "eq", {}, seen)
        run.check("the holder's lease failed, the others wait for an Allow", "eq", ["failed", "needs_allow", "needs_allow"], [w.lease(x["id"])["status"] for x in (a, b, c)])
        d = w.hold("late", "main")
        run.check("a lease asked for after the Stop follows the usual rules", "eq", ["active", [1536]], [d["status"], w.slots("alpha")])
        run.check("and those from before still wait", "eq", ["needs_allow", "needs_allow"], [w.lease(x["id"])["status"] for x in (b, c)])
        w.ok("/api/lease/release", {"id": d["id"]})
        w.ok("/api/lease/allow", {"id": b["id"]})
        w.wait_lease(b["id"], "active")
        run.check("an Allow lets that one through, and the other keeps waiting for its own", "eq", [[2048], "needs_allow"], [w.slots("alpha"), w.lease(c["id"])["status"]])
        w.ok("/api/lease/release", {"id": b["id"]})
        time.sleep(3)
        run.check("also when the allowed one has ended and the card is free", "eq", [None, "needs_allow", "unloaded"], [w.state()["lease"]["holder"], w.lease(c["id"])["status"], w.model("beta")["status"]])
        w.ok("/api/lease/deny", {"id": c["id"]})
        b = w.hold("two", "main")
        q = w.ask("three", "main")
        run.check("waiting again behind two", "eq", "queued", w.lease(q["id"])["status"])
        w.ok("/api/server/stop", {"confirm": True})
        w.wait_lease(q["id"], "needs_allow", timeout=2)
        w.ok("/api/server/start")
        w.wait_lease(q["id"], "active")
        run.check("Start ends the hold: the waiting project gets the card", "eq", [3072], w.slots("beta"))
        w.ok("/api/lease/release", {"id": q["id"]})
        r = w.api("/api/lease", {"project": "one", "profile": "main", "ttl_s": 86401})
        run.check("ttl_s above 86400 is an error", "eq", [False, True], [r["ok"], bool(r.get("error"))])
        x = w.ask("one", "main", ttl_s=86400)
        run.check("ttl_s of 86400 is not", "eq", 86400, x["ttl_s"])


def leaver(run):
    pr = {"bad": one(1024, "beta"), "good": one(2048), "slow": one(3072)}
    w = run.world("leaver", projects=pr, fake={"load_ms": 1200, "fail_load": ["beta"]})
    hdr = {"X-Llama-Dash": "1"}
    with run.unit("G4-LEAVER"):
        for after in (0.05, 0.8):  # leaves at once, and in the middle of the set-up
            R.leave(w.url + "/api/profile/apply", {"name": "bad/main", "confirm": True}, hdr, after)
            x = w.ask("good", "main")
            y = w.wait_lease(x["id"], "active", timeout=20)
            run.check("client gone after %g s, set-up fails: the next project gets the card" % after, "eq", ["good", [2048]], [w.state()["lease"]["holder"]["project"], w.slots("alpha")])
            w.ok("/api/lease/release", {"id": y["id"]})
            w.ok("/api/server/stop", {"confirm": True})
        R.leave(w.url + "/api/profile/apply", {"name": "slow/main", "confirm": True}, hdr)
        wait(lambda: w.state()["profile"]["active"] == "main" and w.slots("alpha") == [3072], 15, "client gone, set-up good: the profile comes up all the same")
        h = wait(lambda: (lambda h: h if h and h["status"] == "active" else None)(w.state()["lease"]["holder"]), 8, "and its lease is active")
        run.check("holder", "eq", ["slow", True], [h["project"], h["implicit"]])
        R.leave(w.url + "/api/server/stop", {"confirm": True}, hdr)
        wait(lambda: not w.pids(), 6, "a Stop whose client left stops the server")


def confirm(run):
    actions = [("/api/server/stop", {}), ("/api/models/load", {"model": "beta"}), ("/api/models/unload", {"model": "alpha"}), ("/api/models/unload-all", {}), ("/api/models/settings", {"model": "alpha", "ctx": 1536, "slots": 1}),
               ("/api/profile/apply", {"name": "other/main"}), ("/api/bench/start", {"project": "other", "profile": "main", "model": "alpha"})]
    pr = {"holder": one(1024), "other": one(2048)}
    w = run.world("confirm", projects=pr, profiles={"old": {"models": [{"id": "alpha", "ctx": 3072, "slots": 1}]}})
    with run.unit("G4-CONFIRM"):
        x = w.hold("holder", "main")
        pid = w.state()["server"]["pid"]
        for p, b in actions:
            r = w.post(p, b)
            o = r.obj()
            run.check("%s without confirm" % p, "eq", [409, False, True, True], [r.status, o["ok"], o.get("needs_confirm"), "holder" in str(o.get("error")).lower()])
        run.check("none of them did a thing", "eq", ["active", pid, [1024], "unloaded"], [w.lease(x["id"])["status"], w.state()["server"]["pid"], w.slots("alpha"), w.model("beta")["status"]])
        run.check("rescan disturbs nobody and does not ask", "eq", 200, w.post("/api/models/rescan").status)
        w.ok("/api/server/stop", {"confirm": True})
        y = w.lease(x["id"])
        run.check("a confirmed Stop ends the lease as failed, with a reason", "eq", ["failed", True], [y["status"], bool(y["message"])])
        run.check("and stops the server", "eq", {}, w.pids())
        x = w.hold("holder", "main")
        w.ok("/api/profile/apply", {"name": "other/main", "confirm": True})
        run.check("a confirmed apply for another project takes the card", "eq", ["failed", [2048]], [w.lease(x["id"])["status"], w.slots("alpha")])
    with run.unit("G4-HOLDER"):
        w.ok("/api/server/stop", {"confirm": True})
        x = w.hold("holder", "main")
        y = w.ask("other", "main")
        r = w.post("/api/server/stop")
        run.check("a 409 carries the id of the lease it names", "eq", [409, x["id"]], [r.status, r.obj().get("holder")])
        w.ok("/api/lease/release", {"id": x["id"]})
        w.wait_lease(y["id"], "active")
        pid = w.state()["server"]["pid"]
        for what, c in (("the id of a lease that is over", x["id"]), ("a word", "yes"), ("a number", 1)):
            r = w.post("/api/server/stop", {"confirm": c})
            run.check("confirm with %s: a new 409 that names the new holder" % what, "eq", [409, y["id"], True], [r.status, r.obj().get("holder"), "other" in str(r.obj().get("error")).lower()])
        run.check("and nothing was done", "eq", ["active", pid], [w.lease(y["id"])["status"], w.state()["server"]["pid"]])
        w.ok("/api/server/stop", {"confirm": y["id"]})
        run.check("confirm with its own id ends that lease and stops the server", "eq", ["failed", {}], [w.lease(y["id"])["status"], w.pids()])
    with run.unit("G4-IMPLICIT"):
        w.ok("/api/profile/apply", {"name": "old", "confirm": True})
        h = w.state()["lease"]["holder"]
        run.need("profile/apply makes a lease", "eq", True, bool(h))
        run.check("implicit, for project default, ttl 600", "eq", [True, "default", "old", 600], [h[k] for k in ("implicit", "project", "profile", "ttl_s")])
        for p, b in (("/api/profile/apply", {"name": "other/main"}), ("/api/bench/start", {"project": "other", "profile": "main", "model": "alpha"})):
            run.check("%s by another project asks" % p, "eq", 409, w.post(p, b).status)
        run.check("the old buttons do not ask: load", "eq", 200, w.post("/api/models/load", {"model": "beta"}).status)
        w.wait_status("beta", "loaded")
        run.check("a second apply by the same project does not ask", "eq", True, w.ok("/api/profile/apply", {"name": "old"})["ok"])
        run.check("and there is one holder, still implicit", "eq", [True, "old"], (lambda h: [h["implicit"], h["profile"]])(w.state()["lease"]["holder"]))
        run.check("the old Stop does not ask either", "eq", [200, {}], [w.post("/api/server/stop").status, w.pids()])


def fit(run):
    sizes = {"alpha": 300 * MIB, "beta": 1200 * MIB, "huge": 9000 * MIB}
    gpu = {"gpus": [{"name": "Fake 3080", "used_mib": 1000.0, "total_mib": 10240.0, "util": 3.0, "temp": 40.0, "bandwidth_gbs": 900.0}], "memory": {}}
    pr = {"small": toml_project({"main": ([m("alpha", 4096, 2, role="a"), m("beta", 8192, 1, role="b")], {})}, **FREE), "big": toml_project({"main": ([m("huge", 8192)], {})}, **FREE)}
    w = run.world("fit", models=tuple(sizes), sizes=sizes, gpu=gpu, projects=pr, start=False)

    w.cfg["fit_exe"] = os.path.join(w.dir, "llama-fit-params")
    shutil.copy2(w.bins.fake, w.cfg["fit_exe"])
    w.save_cfg()
    w.start_dash()
    with run.unit("G4-FIT"):
        def want(size, ctx):  # docs/FAKE_LLAMA.md: file size, c / 32, 100
            return [size, ctx / 32, 100.0, size + ctx / 32 + 100]

        def ask(body, used, total, verdict, rows):
            gpu["gpus"][0]["used_mib"] = float(used)
            w.set_gpu(gpu)
            time.sleep(2.2)  # the card is read again every couple of seconds
            f = w.ok("/api/fit", body)
            run.check("fit %s with %d MiB in use: total and verdict" % (body, used), "eq", [float(total), verdict], [float(f["total_mib"]), f["verdict"]])
            for x, y in zip(f["models"], rows):
                for k, a in zip(("model_mib", "context_mib", "compute_mib", "total_mib"), y):
                    run.check("%s %s" % (x["id"], k), "near", [a, 1.0], x[k])
            run.check("models, margin, card", "eq", [len(rows), 600.0, 10240.0], [len(f["models"]), float(f["margin_mib"]), float(f["card_mib"] or 0)])
            run.check("card memory of other programs", "near", [used, 1.0], f["other_used_mib"])
        # alpha 300 + 8192/32 + 100 = 656; with 1000 in use 8584 MiB are left
        ask({"model": "alpha", "ctx": 4096, "slots": 2}, 1000, 656, "fits", [want(300, 8192)])
        # small/main: 656 + (1200 + 256 + 100) = 2212; the edge of the margin is 10240 - 2212 - 600 = 7428 in use
        ask({"profile": "small/main"}, 7428, 2212, "fits", [want(300, 8192), want(1200, 8192)])
        ask({"profile": "small/main"}, 7429, 2212, "tight", [want(300, 8192), want(1200, 8192)])
        ask({"profile": "small/main"}, 8029, 2212, "spills", [want(300, 8192), want(1200, 8192)])
        run.check("an estimate loads nothing", "eq", [{}, ["unloaded"] * 3], [w.pids(), [x["status"] for x in w.state()["models"]]])
        run.check("an unknown model", "eq", False, w.api("/api/fit", {"model": "nobody"})["ok"])
    with run.unit("G4-SPILL-LEASE"):
        gpu["gpus"][0]["used_mib"] = 1000.0  # huge: 9000 + 256 + 100 = 9356 of the 9240 left
        w.set_gpu(gpu)
        time.sleep(2.2)
        x = w.hold("big", "main")
        run.check("a lease that will spill goes on", "eq", "active", x["status"])
        run.check("and says so in its message", "eq", True, bool(x["message"]))
        w.ok("/api/lease/release", {"id": x["id"]})
        y = w.hold("small", "main")
        run.check("one that fits has no such warning", "ne", x["message"], y["message"])


def ready(run):
    pr = {"p": toml_project({"main": ([m("alpha", 1024), m("beta", 1024)], {}), "picky": ([m("alpha", 1024, min_tps=5000)], {}), "easy": ([m("alpha", 1024, min_tps=5)], {})}, **FREE)}
    w = run.world("ready", projects=pr, fake={"no_output": ["beta"], "gen_tps": 200})
    with run.unit("G4-READY"):
        r = w.api("/api/profile/apply", {"name": "p/main"})
        run.check("a model that loads but cannot generate: not ready", "eq", [False, True], [r["ok"], "beta" in str(r.get("error"))])
        run.check("though it is loaded", "eq", "loaded", w.model("beta")["status"])
        n = len(w.ledger())
        run.check("the test generation reached each model", "eq", ["alpha", "beta"], sorted({x["model"] for x in w.ledger()}))
        o = w.fetch("/api/profile/ready?name=p/main")
        t = {x["id"]: x["test"] for x in o["models"]}
        run.check("readiness reports the tests", "eq", [False, True, False], [o["ready"], (t["alpha"] or {}).get("ok"), (t["beta"] or {}).get("ok")])
        run.check("alpha's test has tokens and a speed", "eq", [True, True], [t["alpha"]["tokens"] > 0, t["alpha"]["tps"] > 0])
        run.check("readiness itself never generates", "eq", n, len(w.ledger()))
        w.set_fake(no_output=[])
        r = w.api("/api/profile/apply", {"name": "p/main"})
        run.check("the same profile once beta can generate", "eq", True, r["ok"])
        r = w.api("/api/profile/apply", {"name": "p/picky"})
        run.check("slower than min_tps = 5000: not ready", "eq", False, r["ok"])
        r = w.api("/api/profile/apply", {"name": "p/easy"})
        run.check("min_tps = 5 is met: ready", "eq", True, r["ok"])
        run.check("min_tps in the test", "eq", 5.0, w.fetch("/api/profile/ready")["models"][0]["test"]["min_tps"])


def drive(run):
    u = lambda s: ["G4-" + x for x in s.split()]  # noqa: E731
    return [(projects, u("FILES BROKEN UNKNOWN-KEYS NAMES IMPORT EDIT")), (leases, u("LEASE QUEUE BLOCKED EXPIRY")), (race, u("RACE")), (allow, u("ALLOW DENY")), (stop_and_queue, u("STOP-QUEUE")), (leaver, u("LEAVER")), (confirm, u("CONFIRM HOLDER IMPLICIT")), (fit, u("FIT SPILL-LEASE")), (ready, u("READY"))]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("two_active", "G4-RACE"), ("no_expiry", "G4-EXPIRY"), ("no_confirm", "G4-CONFIRM"), ("ready_without_test", "G4-READY"), ("fit_ignores_margin", "G4-FIT"), ("allow_blocks", "G4-ALLOW"), ("stop_forgets", "G4-STOP-QUEUE"), ("leaver_stuck", "G4-LEAVER"), ("any_confirm", "G4-HOLDER"), ("silent_keys", "G4-UNKNOWN-KEYS")])


if __name__ == "__main__":
    sys.exit(selftest())
