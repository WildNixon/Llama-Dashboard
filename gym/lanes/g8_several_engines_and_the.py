"""G8: Several engines, and the lab. Prereg: gym/prereg/G8.json. Contract: gym/contracts/G8-artifacts.md.

Two engines are two folders with their own copy of the fake server, one speaking b9524 and one b13681. Which one runs
is read from the process table. The counts of G3 are taken on each, chosen by project, and on real llama-server builds
where the machine has them. The lab gets a small random model written here, and its numbers are compared with a forward
pass worked out here from the same weights. Selftest: run with no argument.
"""
from __future__ import annotations

import json
import os
import shutil
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
import g3_true_numbers as G3  # noqa: E402
import tiny_gguf as T  # noqa: E402
from dash_rig import Miss, toml_project, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G8", "Several engines side by side, and the lab", "g8-v2"
PAIR = [{"id": "alpha", "role": "one", "ctx": G3.CTX, "slots": 1}, {"id": "beta", "role": "many", "ctx": G3.CTX, "slots": 4}]


def engine(d, name, build, fake):
    """A folder with its own copy of the server, started through a script that sets the build it speaks."""
    home = os.path.join(d, "engines", name)
    os.makedirs(os.path.join(home, "bin"))
    real = os.path.join(home, "bin", "fake-llama-server")
    shutil.copy2(fake, real)
    p = os.path.join(home, "fake-llama-server")
    with open(p, "w") as fh:
        fh.write('#!/bin/sh\nFAKE_LLAMA_BUILD=%s exec "%s" "$@"\n' % (build, real))
    os.chmod(p, 0o755)
    return p


def two_engines(run, name, projects, **kw):
    d = os.path.join(run.dir, name + "-engines")
    old, new = engine(d, "old", "b9524", run.bins.fake), engine(d, "new", "b13681", run.bins.fake)
    return run.world(name, exe=old, engines={"new": new}, projects=projects, build=None, **kw)


def running(w):
    """Which engine folders the llama-servers of this world run from."""
    return sorted({n for c in w.pids().values() for n in ("old", "new") if "/engines/%s/" % n in c})


def switch(run):
    pr = {"a": toml_project({"main": (PAIR, {})}, allow_unattended=True), "b": toml_project({"main": (PAIR, {})}, allow_unattended=True, engine="new"), "c": toml_project({"main": (PAIR, {})}, allow_unattended=True, engine="nowhere")}
    w = two_engines(run, "switch", pr)
    with run.unit("G8-ENGINES"):
        want = []
        for i, (p, folder, eng) in enumerate((("a", "old", "default"), ("b", "new", "new"), ("a", "old", "default"))):
            before = set(w.pids())
            x = w.hold(p, "main")
            run.check("%d. project %s: the program that runs" % (i, p), "eq", [folder], running(w))
            run.check("%d. the one before is gone" % i, "eq", [], [q for q in before if R.alive(q)])
            run.check("%d. Server.engine" % i, "eq", eng, w.state()["server"]["engine"])
            n = 31 + i
            w.gen("alpha", words("sw%d" % i, n), 5)
            c = wait(lambda n=n: next((c for c in w.calls("n=20") if c["prompt_tokens"] == n), None), 5, "the call has a row")
            run.check("%d. Call.engine and project" % i, "eq", [eng, p], [c["engine"], c["project"]])
            want.append(eng)
            w.ok("/api/lease/release", {"id": x["id"]})
        run.check("older rows keep their engine", "eq", want, [c["engine"] for c in w.calls() if c["prompt_tokens"] in (31, 32, 33)])
        wait(lambda: len(w.calls()) >= len(w.ledger()), 5, "every call has a row")
        time.sleep(1.5)
        run.check("one row per call over three servers, whose task numbers start again", "eq", len(w.ledger()), len(w.calls()))
        run.control("the-other-engine", "eq", ["new"], running(w), ["old"])
        r = w.api("/api/lease", {"project": "c", "profile": "main"})  # an engine nobody configured
        why = r["error"] if not r["ok"] else w.wait_lease(r["lease"]["id"], "failed", "refused", timeout=15)["message"]
        run.check("an unknown engine: refused or failed, with a reason", "eq", True, bool(why))


def counts(build):
    folder = "old" if build == "b9524" else "new"

    def go(run):
        w = two_engines(run, "counts-" + build, {"p": toml_project({"main": (PAIR, {})}, allow_unattended=True, engine="default" if folder == "old" else "new")}, fake={"prompt_tps": 20000, "gen_tps": 800})
        with run.unit("G8-COUNTS-" + build):
            w.hold("p", "main")
            run.need("the engine that runs", "eq", [folder], running(w))
            early = {(r["model"], r["task"]) for r in w.ledger()}  # the set-up's test generations
            sent = G3.mixed(w, "e" + build, 100)
            want, led = G3.truth(w, sent)
            run.check("calls in the ledger", "eq", len(sent) + len(early), len(led))
            rows = [r for r in G3.rows_settle(w, len(led)) if (r["model"], r["task"]) not in early]
            bad = G3.compare(rows, want)
            run.check("rows that differ from the ledger (100 calls)", "eq", [], bad[:8])
            run.check("Call.engine of every row", "eq", ["default" if folder == "old" else "new"], sorted({r["engine"] for r in rows}))
            planted = [{"model": k[0], "task": k[1], "prompt_tokens": t["new"], "reused_tokens": t["reused"], "out_tokens": t["out"], "status": t["status"][0], "reason": ""} for k, t in want.items()]
            run.control("rotated-ledger", "eq", [], G3.compare(planted if bad else rows, G3.rotate(want)))
    return go


def real(build):
    unit = "G8-REAL-" + build

    def go(run):
        exe, model = os.environ.get("LLAMA_REAL_" + build.upper()), os.environ.get("LLAMA_REAL_MODEL")
        if not (exe and model and os.path.isfile(exe) and os.path.isfile(model)):
            run.blocked(unit, "LLAMA_REAL_%s and LLAMA_REAL_MODEL name no files here" % build.upper())
            return
        with run.unit(unit):
            w = run.world("real-" + build, exe=os.path.abspath(exe), models=("tiny",), star="n-gpu-layers = 0\nc = 512\nparallel = 1", start=False)
            os.remove(w.model_path("tiny"))
            os.symlink(os.path.abspath(model), w.model_path("tiny"))
            w.start_dash()
            w.ok("/api/server/start", timeout=120)
            w.ok("/api/models/load", {"model": "tiny"})
            w.wait_status("tiny", "loaded", 90)
            want = []
            for i, (n, out) in enumerate(((20, 8), (60, 12), (60, 5), (90, 1), (3, 30), (90, 20))):
                p = words("real" if i in (1, 2, 3, 5) else "x%d" % i, n)
                g = w.gen("tiny", p, out, ignore_eos=True, temperature=0)
                run.need("a call to the real server (%s)" % g.raw[:200], "eq", 200, g.status)
                t = g.json["timings"]
                want.append([t["prompt_n"], g.json["tokens_evaluated"] - t["prompt_n"], t["predicted_n"], "ok"])
            g = w.gen("tiny", words("far too long", 700), 4)
            run.need("a prompt over the context", "eq", 400, g.status)
            want.append([0, 0, 0, "rejected"])
            rows = G3.rows_settle(w, len(want), 10)
            got = [[0 if r["status"] == "rejected" else r["prompt_tokens"], r["reused_tokens"], r["out_tokens"], r["status"]] for r in rows]
            run.check("new, reused, output and status of each call, against the server's own timings", "eq", want, got)
            run.check("reuse was exercised", "ge", 20, max(x[1] for x in want))
    return go


def lab_program(run):
    """The lab, built on its own: it is outside the workspace the contract's command builds."""
    if run.bins.lab:
        return run.bins.lab
    root, crate = run.bins.root, os.path.join(run.bins.root, "crates", "dash-lab")
    places = [os.path.join(crate, "target", "release", "dash-lab"), os.path.join(root, "target", "release", "dash-lab")]
    fresh = [p for p in places if os.path.isfile(p) and os.path.getmtime(p) > R.newest_source(root)]
    if not fresh:
        if not os.path.isfile(os.path.join(crate, "Cargo.toml")):
            raise Miss("the lab's crate", "crates/dash-lab/Cargo.toml", "not there")
        rc, out = R.run_command(["cargo", "build", "--release", "--manifest-path", os.path.join(crate, "Cargo.toml")], root, os.path.join(run.dir, "lab-build.log"), 1500)
        fresh = [p for p in places if os.path.isfile(p)]
        if rc != 0 or not fresh:
            raise Miss("cargo build of crates/dash-lab", "exit 0 and a dash-lab program", "exit %s, %s: %s" % (rc, fresh, out[-500:]))
    return [fresh[0]]


def heavy(run):
    env = dict(os.environ)
    if run.bins.bug:
        env["STANDIN_BUG"] = run.bins.bug
    d = os.path.join(run.dir, "lab")
    os.makedirs(d, exist_ok=True)
    p = lambda n: os.path.join(d, n)  # noqa: E731
    toks = [1, 17, 42, 5, 17, 60, 23]
    w = T.weights()
    T.write(p("tiny.gguf"), w)
    att, lens = T.forward(w, toks)
    right = T.top(lens[-1][-1], 10)
    T.reference(p("right.json"), right)
    T.reference(p("other.json"), T.top(T.forward(w, toks[:-1] + [24])[1][-1][-1], 10))
    T.reference(p("near.json"), [[t, lp - 0.03] for t, lp in right])  # amendment 1: 0.05 in log-probability is let through
    T.reference(p("far.json"), [[t, lp - 0.08] for t, lp in right])
    box = []

    def lab(cmd, ref, out=None):
        args = [cmd, "--model", p("tiny.gguf"), "--tokens", ",".join(map(str, toks)), "--reference", p(ref)] + (["--out", p(out)] if out else [])
        return R.run_command(box[0] + args, d, p("lab-%s-%s.log" % (cmd, ref)), 60, env)
    with run.unit("G8-LAB-CHECK"):
        box.append(lab_program(run))
        rc, out = lab("check", "right.json")
        run.check("check against the right predictions: exit code (%s)" % out[-200:], "eq", 0, rc)
        run.check("check against log-probabilities 0.03 off, tolerance 0.05: exit code", "eq", 0, lab("check", "near.json")[0])
        for ref, what in (("other.json", "another prompt's predictions"), ("far.json", "the right tokens, each log-probability 0.08 off")):
            run.check("check against %s: exit code" % what, "ne", 0, lab("check", ref)[0])
            rc, _ = lab("run", ref, "out-" + ref)
            left = os.listdir(p("out-" + ref)) if os.path.isdir(p("out-" + ref)) else []
            run.check("run against %s: refused, and nothing drawn" % what, "eq", [True, []], [rc != 0, [f for f in left if f in ("lab.json", "lab.html")]])
    with run.unit("G8-LAB-RUN"):
        if not box:
            box.append(lab_program(run))
        rc, out = lab("run", "right.json", "out")
        run.need("run: exit code (%s)" % out[-300:], "eq", 0, rc)
        run.need("files", "eq", [True, True], [os.path.isfile(p("out/" + f)) for f in ("lab.json", "lab.html")])
        with open(p("out/lab.json"), encoding="utf-8") as fh:
            doc = json.load(fh, object_pairs_hook=R.J)
        n, L, H = len(toks), T.HP["layers"], T.HP["heads"]
        run.check("layers, heads, tokens", "eq", [L, H, toks], [doc["layers"], doc["heads"], [t.get("token") if isinstance(t, dict) else t for t in doc["tokens"]]])
        a = doc["attention"]
        shape = lambda x: [len(x)] + shape(x[0]) if isinstance(x, list) else []  # noqa: E731
        run.need("shape of attention: layer, head, to, from", "eq", [L, H, n, n], shape(a))
        cells = [(x, y, t, f) for x in range(L) for y in range(H) for t in range(n) for f in range(n)]
        far = lambda m: max(abs(m[x][y][t][f] - att[x][y][t][f]) for x, y, t, f in cells)  # noqa: E731
        run.check("attention, against this lane's own forward pass: largest difference", "le", 0.002, far(a))
        turned = [[[list(c) for c in zip(*h)] for h in ly] for ly in att]
        run.control("attention-turned-round", "le", 0.002, far(turned))
        e = doc["entropy_bits"]
        run.check("entropy in bits: largest difference", "le", 0.01, max(abs(e[x][y][t] - T.entropy_bits(att[x][y][t])) for x, y, t, f in cells if f == 0))
        run.need("shape of the lens: layer, position", "eq", [L, n], shape(doc["lens"])[:2])
        worst, wrong = 0.0, []
        for x in range(L):
            for t in range(n):
                g, best = doc["lens"][x][t][0], T.top(lens[x][t], 2)
                worst = max(worst, abs(g["p"] - lens[x][t][g["token"]]))
                if g["token"] != best[0][0] and best[0][1] - best[1][1] > 0.01:
                    wrong.append([x, t, g["token"], best[0][0]])
        run.check("the lens: first guesses that are not the likeliest token", "eq", [], wrong)
        run.check("the lens: largest difference in probability", "le", 0.005, worst)
        run.check("the last layer's guess is the model's prediction", "eq", right[0][0], doc["lens"][-1][-1][0]["token"])


def drive(run):
    out = [(switch, ["G8-ENGINES"])] + [(counts(b), ["G8-COUNTS-" + b]) for b in R.BUILDS] + [(heavy, ["G8-LAB-CHECK", "G8-LAB-RUN"])]
    return out + [(real(b), ["G8-REAL-" + b]) for b in R.BUILDS]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("engine_ignored", "G8-ENGINES"), ("merge_calls", "G8-COUNTS-b13681")], p1_bugs=[("lab_draws_anyway", "G8-LAB-CHECK"), ("lab_transposed", "G8-LAB-RUN")])


if __name__ == "__main__":
    sys.exit(selftest())
