"""G7: Diagnosis and speed. Prereg: gym/prereg/G7.json. Contract: gym/contracts/G7-artifacts.md.

Each finding is planted by its cause and must appear, name the model and give a number; a healthy server must have none.
A probe's entropy is worked out again here. A speed test is run where nothing is better, where one change is, and is
cancelled and broken half-way; each time the first setup must be back and no file changed. Gateway answers are compared
with llama-server's own for the same request. Selftest: run with no argument.
"""
from __future__ import annotations

import configparser
import math
import os
import re
import signal
import sys
import time
import tomllib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import MIB, Miss, call, generate, toml_project, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G7", "Diagnosis and speed: findings, probe, speed test, reuse, gateway", "g7-v7"
m = lambda i, ctx=1024, slots=1, **k: dict({"id": i, "ctx": ctx, "slots": slots}, **k)  # noqa: E731


def card(used=3000.0, memory=None):
    return {"gpus": [{"name": "Fake", "used_mib": used, "total_mib": 10240.0, "util": 10.0, "temp": 50.0, "bandwidth_gbs": 900.0}], "memory": memory or {}}


def keys(w):
    return sorted({f["id"] for f in w.state()["findings"]})


def appears(run, w, key, model=None, timeout=8):
    f = wait(lambda: next((f for f in w.state()["findings"] if f["id"] == key), None), timeout, "the finding '%s' appears" % key)
    run.check("%s: title, evidence and suggestion are filled" % key, "eq", [True] * 3, [bool(f[k].strip()) for k in ("title", "evidence", "suggestion")])
    run.check("%s: the evidence has a number" % key, "eq", True, bool(re.search(r"\d", f["evidence"])) or f["evidence"])
    if model:
        run.check("%s: names the model" % key, "eq", True, f["model"] == model or model in f["title"] + f["evidence"])
    return f


def healthy(run):
    w = run.world("healthy", star="c = 4096\nparallel = 1\ncache-ram = 64", gpu=card())
    with run.unit("G7-HEALTHY"):
        w.up("alpha", "beta")
        talk = words("system", 150)
        for i in range(12):  # a conversation that grows: good reuse, half the context at most
            w.gen("alpha", talk, 30)
            talk += " " + words("turn%d" % i, 40)
            w.gen("beta", words("system", 100) + " " + words("q%d" % i, 5), 20)
        wait(lambda: len(w.calls()) >= 24, 5, "24 rows")
        time.sleep(2.5)
        run.check("findings on a healthy server after 24 good calls", "eq", [], w.state()["findings"])


def state_causes(run):
    port = R.free_port()
    w = run.world("causes", star="c = 1024\nparallel = 1\ncache-ram = 64", gpu=card(), watch=(port,))
    w.up("alpha")
    with run.unit("G7-SPILL"):
        run.check("no finding before the cause", "eq", [], keys(w))
        w.set_gpu(card(memory={str(w.model("alpha")["port"]): [2000.0, 900.0]}))
        appears(run, w, "spill", "alpha")
        w.set_gpu(card())
        wait(lambda: "spill" not in keys(w), 8, "the finding goes when the spill does")
    with run.unit("G7-LOW-VRAM"):
        w.set_gpu(card(used=10190.0))
        appears(run, w, "low_vram")
        w.set_gpu(card())
        wait(lambda: "low_vram" not in keys(w), 8, "the finding goes with its cause")
    with run.unit("G7-SHARING"):
        sim = w.single("beta", port)
        appears(run, w, "watched_sharing")
        sim.kill()
        sim.wait()
    with run.unit("G7-NOT-ANSWERING"):
        pid = w.child_pid("alpha")
        os.kill(pid, signal.SIGSTOP)
        try:
            appears(run, w, "not_answering", "alpha", 15)
        finally:
            os.kill(pid, signal.SIGCONT)


def call_causes(run):
    w = run.world("limits", models=("alpha", "beta", "gamma"), cfg={"models_max": 3}, star="c = 1024\nparallel = 1\ncache-ram = 64")
    w.up("alpha", "beta", "gamma")
    with run.unit("G7-CONTEXT"):
        run.check("no finding before the cause", "eq", [], keys(w))
        w.gen("alpha", words("nearly", 940), 30)
        appears(run, w, "near_context", "alpha")
        w.gen("beta", words("toolong", 1100), 5)
        appears(run, w, "rejected_calls", "beta")
        w.gen("gamma", words("runsout", 1000), 80)
        appears(run, w, "truncated", "gamma")


def speed_causes(run):
    w = run.world("slow", star="c = 4096\nparallel = 1\ncache-ram = 64", gpu=card(), sizes={"alpha": 2000 * MIB}, fake={"gen_tps": 600, "prompt_tps": 20000})
    w.up("alpha")
    with run.unit("G7-SLOW"):
        for i in range(14):
            w.gen("alpha", words("base", 600) + " " + words("a%d" % i, 600), 90)
        wait(lambda: len(w.calls()) >= 14, 5, "14 rows")
        time.sleep(2)
        run.check("no speed finding at the usual speed", "eq", [], [k for k in keys(w) if k.startswith("s")])
        w.set_fake(gen_tps=100, prompt_tps=1500)
        for i in range(6):
            w.gen("alpha", words("b%d" % i, 1000), 50)
        appears(run, w, "slow_output", "alpha")
        time.sleep(1.5)
        run.check("prompts 13 times slower that still take 0.7 s: no slow_prompt, docs/API.md asks for 1 s", "eq", False, "slow_prompt" in keys(w))
        w.set_fake(prompt_tps=500)  # 1000 tokens in 2 s: slow against earlier calls, though over 200 tokens per second
        for i in range(6):
            w.gen("alpha", words("c%d" % i, 1000), 50)
        appears(run, w, "slow_prompt", "alpha")
        appears(run, w, "speed_limit_drop", "alpha")


def memory_causes(run):
    total = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") // MIB
    w = run.world("cache", star="c = 4096\nparallel = 1\ncache-ram = %d" % (total * 3 // 4))
    w.up("alpha")
    with run.unit("G7-CACHE-RAM"):
        appears(run, w, "cache_ram")
    with run.unit("G7-LOW-REUSE"):
        w.set_fake(prompt_tps=2500)  # reading costs real time: 16 x 1500 tokens, 10 s of prompts
        for i in range(16):
            w.gen("alpha", words("new%d" % i, 1500), 5)
        appears(run, w, "low_reuse", "alpha")


def bits(ps):
    z = sum(ps)
    return -sum(p / z * math.log2(p / z) for p in ps if p > 0)


def probe(run):
    w = run.world("probe")
    w.up("alpha")
    with run.unit("G7-PROBE"):
        text = words("ask", 12)
        r = w.ok("/api/probe", {"model": "alpha", "prompt": text, "n_predict": 9, "top": 5})
        t = r["tokens"]
        run.need("tokens in the answer", "eq", 9, len(t))
        run.check("candidates per token, at most top = 5 and at least 4", "eq", [], [len(x["alternatives"]) for x in t if not 4 <= len(x["alternatives"]) <= 5])
        ent = []
        for x in t:
            alt = [a["p"] for a in x["alternatives"]]
            whole = alt if any(a["text"] == x["text"] for a in x["alternatives"]) else [x["p"]] + alt
            ent.append(bits(whole))
        run.check("entropy in bits, worked out again from the candidates: largest difference", "le", 0.01, max(abs(a - x["entropy"]) for a, x in zip(ent, t)))
        run.check("mean entropy", "near", [sum(ent) / 9, 0.01], r["mean_entropy"])
        run.control("entropy-in-nats", "near", [sum(ent) / 9, 0.01], sum(ent) / 9 * math.log(2))
        run.check("the text is what the model writes for this prompt", "eq", w.gen("alpha", text, 9, temperature=0).text.split(), r["text"].split())
        run.check("a model that is not loaded", "eq", False, w.api("/api/probe", {"model": "beta", "prompt": "a", "n_predict": 2})["ok"])
        run.check("is not loaded by a probe", "eq", "unloaded", w.model("beta")["status"])


def draft(run):
    both = []
    for build in R.BUILDS:
        w = run.world("draft-" + build, build=build, fake={"draft_accept": 0})
        w.up("alpha", "beta")
        both.append((build, w))
    with run.unit("G7-DRAFT"):
        for build, w in both:
            plain = [w.gen("alpha", words("plain%d" % i, 9), 20).task for i in range(2)]
            w.set_fake(draft_accept=0.6)
            for i in range(6):
                w.gen("alpha" if i % 2 else "beta", words("draft%d" % i, 9), 25 + 9 * i, stream=i % 3 == 0)
            led = {(r["model"], r["task"]): r for r in w.ledger()}
            wait(lambda w=w, led=led: len(w.calls()) >= len(led), 5, "every call has a row")
            want = {k: [r["draft"], r["draft_accepted"]] if r["draft"] else [None, None] for k, r in led.items()}
            got = {(c["model"], c["task"]): [c["draft_tokens"], c["draft_accepted"]] for c in w.calls()}
            drafted = [v for v in want.values() if v[0]]
            run.need("%s: the fake drafted in the 6 later calls, and not all was accepted" % build, "eq", [6, True], [len(drafted), all(0 < a < d for d, a in drafted)])
            run.check("%s: drafted and accepted tokens of each call, null without drafting" % build, "eq", {"%s %s" % k: v for k, v in want.items()}, {"%s %s" % k: v for k, v in got.items()})
            run.check("%s: the calls without drafting" % build, "eq", [[None, None]] * 2, [got.get(("alpha", t)) for t in plain])
        run.control("accepted-for-drafted", "eq", drafted, [[a, d] for d, a in drafted])


def paste(text, keep):
    """The project's text after `keep` was pasted in, by the shape it has: a profile, a profile's models, or keys of one model."""
    doc, new = tomllib.loads(text), tomllib.loads(keep)
    main = doc["profile"]["main"]
    if "profile" in new:
        main.update(new["profile"].get("main") or {})
    elif "models" in new:
        main["models"] = new["models"]
    elif new:
        main["models"] = [dict(x, **dict(new, flags=dict(x.get("flags") or {}, **(new.get("flags") or {})))) for x in main["models"]]
    else:
        raise Miss("Bench.keep", "TOML with a profile, its models or a model's keys", keep)
    return toml_project({"main": (main["models"], {k: v for k, v in main.items() if k != "models"})}, **{k: v for k, v in doc.items() if k != "profile"})


def preset_of(w, mid):
    """What the running llama-server was told about a model: its section in the preset file, over [*]."""
    path = next((re.search(r"--models-preset[ =](\S+)", c).group(1) for c in w.pids().values() if "--models-preset" in c), None)
    cp = configparser.ConfigParser(interpolation=None, strict=False)
    cp.optionxform = str
    with open(path) as fh:
        cp.read_string("[__top__]\n" + fh.read())
    return dict(cp.items("*") if cp.has_section("*") else [], **dict(cp.items(mid)))


def bench(kind):
    def go(run):
        pr = {"p": toml_project({"main": ([m("alpha", 1024, role="writer")], {})}, allow_unattended=True)}
        w = run.world("bench-" + kind, projects=pr, fake={"gen_tps": 400 if kind != "same" else 200, "load_ms": 700 if kind != "same" else 100})
        files = lambda: {f: w.read(f) for f in ("models.ini", "profiles.json", "projects/p.toml", "config.json")}  # noqa: E731
        look = lambda: w.fetch("/api/bench")  # noqa: E731

        def view():
            b = look()
            return b.get("bench") if "bench" in b else b

        def begin(**kw):
            w.ok("/api/profile/apply", {"name": "p/main"})
            f = files()
            w.ok("/api/bench/start", dict({"project": "p", "profile": "main", "model": "alpha", "n_predict": 60, "confirm": True}, **kw))
            return f

        def end(timeout, *want):
            return wait(lambda: (lambda b: b if b["status"] in want else None)(view()), timeout, "the speed test is " + " or ".join(want))

        def back(before, unit):
            wait(lambda: w.state()["profile"]["active"] == "main" and w.slots("alpha") == [1024], 12, "%s: the first setup is back, profile and context" % unit)
            run.check("%s: a generation works" % unit, "eq", 200, w.gen("alpha", "a b c", 3).status)
            run.check("%s: no settings file was written" % unit, "eq", [], [f for f, t in files().items() if t != before[f]])
        if kind == "same":
            with run.unit("G7-BENCH-KEEP"):
                f = begin(n_predict=160)  # 0.8 s a sample: long enough that a busy machine is no gain of 5 percent
                b = end(90, "done", "failed", "cancelled")
                run.need("status (%s)" % b["error"], "eq", "done", b["status"])
                res = b["results"]
                run.check("results: the profile as it is, then context, cache types, ngram-mod and 2 slots", "ge", 5, len(res))
                run.check("the first is the baseline, each later one is one change", "eq", [None, []], [res[0]["change"], [i for i, x in enumerate(res[1:]) if not (x["change"] and x["change"]["setting"])]])
                run.check("baseline tok/s at 200", "near", [200, 60], res[0]["tps"])
                run.check("more than one sample each, low <= middle <= high", "eq", [], [x for x in res if not x["error"] and not (x["samples"] >= 2 and x["tps_low"] <= x["tps"] <= x["tps_high"])])
                run.check("nothing is better: no recommendation, and the advice is to keep the settings", "eq", [None, True], [b["recommended"], "keep" in b["advice"].lower()])
                run.check("the same prompt gave the same text", "eq", [], [x["change"] for x in res[1:] if not x["error"] and x["same_output"] is not True])
                mine = [x["reused"] for x in w.ledger() if x["out"] == 160]  # the test's own calls, by their length
                run.check("calls of 160 tokens: five settings, two samples and a thrown one at least", "ge", 15, len(mine))
                run.check("prompt cache off: reused tokens in them", "eq", 0, max(mine or [0]))
                back(f, "after a test")
        elif kind == "better":
            with run.unit("G7-BENCH-BETTER"):
                f = begin(tests=[{"setting": "ctx", "value": "768"}])
                seen = set()

                def changed():
                    b = view()
                    with_change = len(b["results"]) >= 1 and b["results"][0]["tps"]
                    return b if with_change else None
                wait(changed, 40, "the baseline is measured", every=0.03)
                w.set_fake(gen_tps=1600)  # from here on "context 768" is four times as fast
                while view()["status"] == "running":
                    s = call("GET", w.router + "/slots?model=alpha&autoload=false", timeout=1)
                    if s.status == 200 and isinstance(s.json, list):
                        seen.add(s.json[0]["n_ctx"])
                    time.sleep(0.05)
                b = end(60, "done")
                run.check("the change was really set: contexts seen on the server", "has", 768, sorted(seen))
                run.check("recommended", "eq", ["ctx", "768"], [str((b["recommended"] or {}).get(k)) for k in ("setting", "value")])
                back(f, "after a recommendation")
                run.check("keep_where says where the text goes", "eq", True, bool(b["keep_where"]))
                new = paste(w.read("projects/p.toml"), b["keep"])
                w.project("p", new)
                w.set_fake(gen_tps=400)
                time.sleep(1.5)
                w.ok("/api/profile/apply", {"name": "p/main", "confirm": True})
                run.check("Bench.keep in the project's file gives the tested setup: contexts", "eq", [768], w.slots("alpha"))
                f = begin(tests=[{"setting": "cache-type", "value": "q8_0"}])
                wait(changed, 40, "the second baseline is measured", every=0.03)
                w.set_fake(gen_tps=1600)
                b = end(60, "done")
                run.need("the cache types are recommended", "eq", True, bool(b["recommended"]))
                run.check("keep has llama-server's own flags, never cache-type", "eq", [True, True, False], [bool(re.search(p, b["keep"])) for p in (r"cache-type-k", r"cache-type-v", r"cache-type(?!-[kv])")])
                w.project("p", paste(w.read("projects/p.toml"), b["keep"]))
                time.sleep(1.5)
                w.ok("/api/profile/apply", {"name": "p/main", "confirm": True})
                run.check("pasted in, llama-server gets both, and the context stays", "eq", ["q8_0", "q8_0", [768]], [preset_of(w, "alpha").get("cache-type-k"), preset_of(w, "alpha").get("cache-type-v"), w.slots("alpha")])
        elif kind == "cancel":
            with run.unit("G7-BENCH-CANCEL"):
                f = begin(tests=[{"setting": "ctx", "value": "768"}], n_predict=400, repeats=5)
                wait(lambda: w.slots("alpha") == [768], 40, "the test has set context 768")
                w.ok("/api/bench/cancel")
                end(15, "cancelled")
                back(f, "after a cancel")
        else:
            with run.unit("G7-BENCH-FAIL"):
                f = begin(tests=[{"setting": "ctx", "value": "768"}], n_predict=400, repeats=5)
                wait(lambda: w.slots("alpha") == [768], 40, "the test has set context 768", every=0.03)
                routers = [p for p, c in w.pids().items() if "--models-preset" in c]
                run.need("one router runs", "eq", 1, len(routers))
                os.kill(routers[0], signal.SIGKILL)  # the server crashes inside the test
                b = end(40, "failed", "done")
                run.check("the failure is told", "eq", True, bool(b["error"]) or any(x["error"] for x in b["results"]))
                back(f, "after a failure")
    go.__name__ = "bench_" + kind
    return go


def refusals(run):
    pr = {"p": toml_project({"main": ([m("alpha", 1024, role="writer")], {})}, allow_unattended=True)}
    w = run.world("refusals", projects=pr)
    with run.unit("G7-BENCH-REFUSES"):
        w.ok("/api/profile/apply", {"name": "p/main"})
        pid, bad = w.state()["server"]["pid"], os.path.join(w.dir, "written-by-a-test")
        for setting, value in (("log-file", bad), ("slot-save-path", w.dir), ("port", "9"), ("model", "/etc/hostname"), ("LOG-FILE", bad), ("--log-file", bad), ("cache-type-k = q8_0\nlog-file", bad)):
            r = w.post("/api/bench/start", {"project": "p", "profile": "main", "model": "alpha", "n_predict": 5, "confirm": True, "tests": [{"setting": "ctx", "value": "768"}, {"setting": setting, "value": value}]})
            o = r.obj()
            run.check("a test of %r is refused, with a reason" % setting, "eq", [False, True], [o["ok"], bool(o.get("error"))])
        r = w.post("/api/bench/start", {"project": "p", "profile": "main", "model": "alpha", "n_predict": 5, "confirm": True, "tests": [{"setting": "cache-type-k", "value": "q8_0\nlog-file = " + bad}]}).obj()
        run.check("a value that brings a second line is refused", "eq", False, r["ok"])
        time.sleep(3)
        d = w.fetch("/api/bench")
        d = d["bench"] if "bench" in d else d
        run.check("no test ran, the server is the same, no file was written", "eq", [True, pid, False], [not d or d["status"] in ("idle", "failed") and not d["results"], w.state()["server"]["pid"], os.path.exists(bad)])


def mask(b):
    """An answer without what changes from call to call: ids and every number. The text is compared by itself."""
    b = re.sub(rb'"(id|system_fingerprint)"\s*:\s*"[^"]*"', rb'"\1":"#"', b)
    return re.sub(rb"-?\d+(\.\d+)?([eE][+-]?\d+)?", b"#", b)


def gateway(run):
    pr = {"book": toml_project({"main": ([m("alpha", 2048, role="writer"), m("beta", 1024, role="grader")], {})}, allow_unattended=True), "other": toml_project({"main": ([m("alpha", 900)], {})}, allow_unattended=True)}
    w = run.world("gateway", projects=pr, fake={"gen_tps": 400})
    gw = lambda p, body, project="book", **k: generate("%s/gw/%s%s" % (w.url, project, p), body, **k)  # noqa: E731
    chat = lambda model, text, n, **k: dict({"model": model, "messages": [{"role": "user", "content": text}], "max_tokens": n}, **k)  # noqa: E731
    P = "/v1/chat/completions"
    with run.unit("G7-GW-RULES"):
        run.check("no lease: 409", "eq", 409, gw(P, chat("alpha", "a", 2)).status)
        run.check("an unknown project: 404", "eq", 404, gw(P, chat("alpha", "a", 2), "nobody").status)
        x = w.hold("book", "main")
        run.check("another project than the holder: 409", "eq", 409, gw(P, chat("alpha", "a", 2), "other").status)
        n = len(w.ledger())
        run.check("a foreign Origin: 403", "eq", 403, gw(P, chat("alpha", "a", 2), headers={"Origin": "http://evil.example"}).status)
        run.check("a foreign Host: 403", "eq", 403, gw(P, chat("alpha", "a", 2), headers={"Host": "evil.example"}).status)
        run.check("refused requests reached no model", "eq", n, len(w.ledger()))
        run.check("GET /v1/models through it", "eq", 200, w.get("/gw/book/v1/models").status)
    with run.unit("G7-GW-PATHS"):
        pid, n = w.state()["server"]["pid"], len(w.ledger())
        ups = ("..", "%2e%2e", "%2E%2E", ".%2e", "%2e.")
        paths = ["/v1/%s/models/unload" % u for u in ups] + ["/v1/..%2fmodels/unload", "/v1/%2e%2e%2fmodels%2funload", "/v1/chat/../../models/unload", "/v1/..%5cmodels%5cunload", "/v1/./%2e%2e/models/unload", "/models/unload", "/v1/%252e%252e/models/unload"]
        for p in paths:
            r = call("POST", w.url + "/gw/book" + p, {"model": "alpha"})
            run.check("POST /gw/book%s is refused" % p, "in", [400, 403, 404], r.status)
        for p in ("/v1/../models", "/v1/%2e%2e/fake/ledger", "/v1/%2e%2e/health", "/v1/..%2fprops"):
            r = call("GET", w.url + "/gw/book" + p)
            run.check("GET /gw/book%s is refused" % p, "in", [400, 403, 404], r.status)
        time.sleep(1.5)
        run.check("both models are still loaded, on the same server", "eq", ["loaded", "loaded", pid, n], [w.model("alpha")["status"], w.model("beta")["status"], w.state()["server"]["pid"], len(w.ledger())])
        run.check("a proper path still works", "eq", 200, gw(P, chat("alpha", "still fine", 2)).status)
    with run.unit("G7-GW-BYTES"):
        for stream in (False, True):
            for path, body in ((P, chat("alpha", words("gw", 40), 25, stream=stream, cache_prompt=False)), ("/v1/completions", {"model": "alpha", "prompt": words("gw2", 30), "max_tokens": 18, "stream": stream, "cache_prompt": False})):
                a, b = generate(w.router + path, body), gw(path, body)
                what = "%s, stream %s: " % (path, stream)
                run.check(what + "status and type", "eq", [a.status, a.headers.get("content-type")], [b.status, b.headers.get("content-type")])
                run.check(what + "text", "eq", a.text, b.text)
                run.check(what + "bytes, numbers and ids masked", "eq", mask(a.raw).decode(), mask(b.raw).decode())
        run.control("one-byte-more", "eq", mask(a.raw).decode(), mask(a.raw + b" ").decode())
        a, b = (f(P, chat("beta", words("over", 1500), 5)) for f in (lambda p, d: generate(w.router + p, d), gw))
        run.check("a refusal comes through: status and body", "eq", [400, mask(a.raw).decode()], [b.status, mask(b.raw).decode()])
    with run.unit("G7-GW-ROWS"):
        w.set_fake(prompt_tps=1000, gen_tps=50)
        g = gw(P, chat("writer", words("role", 900), 40, stream=True, cache_prompt=False))
        run.need("a call by role", "eq", [200, 40], [g.status, len(g.text.split())])
        run.check("streamed through: seconds from the first piece to the end, for 40 tokens at 50 tok/s", "ge", 0.5, g.t1 - g.first)
        w.set_fake(prompt_tps=20000, gen_tps=400)
        led = w.ledger()
        row = wait(lambda: next((c for c in w.calls("n=5") if c["prompt_tokens"] == 900 and c["out_tokens"] == 40), None), 5, "the gateway call has a row")
        run.check("model from the role, project, run", "eq", ["alpha", "book", x["run_id"]], [row["model"], row["project"], row["run_id"]])
        run.check("first-token time in ms, against this client's own", "near", [(g.first - g.t0) * 1000, 250], row["ttft_ms"])
        run.check("ttft_exact", "eq", True, row["ttft_exact"])
        d = w.gen("alpha", words("direct", 21), 6)
        wait(lambda: len(w.calls()) >= len(led) + 1, 5, "every call has a row")
        time.sleep(1.5)
        rows = w.calls()
        run.check("one row per call, gateway or not", "eq", len(w.ledger()), len(rows))
        run.check("a direct call has no exact first-token time", "eq", False, next(c for c in rows if c["task"] == d.task and c["model"] == "alpha")["ttft_exact"])
    with run.unit("G7-GW-LEAVES"):
        w.set_fake(gen_tps=60)
        n = len(w.ledger())
        gw(P, chat("writer", words("leaves", 15), 600, stream=True), cut=5)
        r = wait(lambda: (w.ledger()[n:] or [None])[0], 5, "a client that leaves ends the call on the server")
        run.check("output of the 600 asked", "le", 200, r["out"])
        c = wait(lambda: next((c for c in w.calls("n=5") if c["task"] == r["task"] and c["model"] == r["model"]), None), 5, "it has a row")
        run.check("its status", "eq", "cancelled", c["status"])
        w.set_fake(gen_tps=400, no_output=["beta"])
        n = len(w.ledger())
        run.check("HTTP 500 from the server comes through", "eq", 500, gw(P, chat("grader", "a b", 3)).status)
        time.sleep(1.5)
        run.check("and is never tried again: calls that reached the server", "eq", 1, len(w.ledger()) - n)
        w.set_fake(no_output=[])
    with run.unit("G7-REUSE"):
        base = words("shared", 300)
        for i in range(6):
            gw(P, chat("writer", base + " " + words("t%d" % i, 10), 5))
        wait(lambda: len(w.calls()) >= len(w.ledger()), 5, "every call has a row")
        rep = {r["model"]: r for r in w.fetch("/api/reuse?project=book&days=7")["models"]}
        mine = [c for c in w.calls() if c["model"] == "alpha" and c["status"] != "rejected"]
        rows = [c for c in mine if c.get("tokens_known") is not False]
        run.check("calls whose tokens are not known: at most the one whose client left", "le", 1, len(mine) - len(rows))
        led = [r for r in w.ledger() if r["model"] == "alpha" and r["task"] in {c["task"] for c in rows}]
        new, old = sum(c["prompt_tokens"] for c in rows), sum(r["reused"] for r in led)
        run.check("reused tokens were there to count", "ge", 1500, old)
        a = rep.get("alpha") or {}
        run.check("alpha: new and reused tokens", "eq", [new, old], [a.get(k) for k in ("prompt_tokens", "reused_tokens")])
        run.check("alpha: calls, with or without the one whose tokens are not known", "in", [len(rows), len(mine)], a.get("calls"))
        run.check("alpha: percent", "near", [100.0 * old / (new + old), 0.6], a.get("reuse_pct"))
        run.check("a word of advice", "eq", True, bool(a.get("advice")))
        run.check("nothing for a project without calls", "eq", [], [r for r in w.fetch("/api/reuse?project=other&days=7")["models"] if r["calls"]])
    with run.unit("G7-GW-502"):
        os.kill(w.state()["server"]["pid"], signal.SIGKILL)
        run.check("the server is gone: 502", "eq", 502, gw(P, chat("writer", "a", 2)).status)


def drive(run):
    u = lambda s: ["G7-" + x for x in s.split()]  # noqa: E731
    return [(healthy, u("HEALTHY")), (state_causes, u("SPILL LOW-VRAM SHARING NOT-ANSWERING")), (call_causes, u("CONTEXT")), (speed_causes, u("SLOW")), (memory_causes, u("CACHE-RAM LOW-REUSE")), (probe, u("PROBE")), (draft, u("DRAFT")),
            (bench("same"), u("BENCH-KEEP")), (bench("better"), u("BENCH-BETTER")), (bench("cancel"), u("BENCH-CANCEL")), (bench("fail"), u("BENCH-FAIL")),
            (refusals, u("BENCH-REFUSES")), (gateway, u("GW-RULES GW-PATHS GW-BYTES GW-ROWS GW-LEAVES REUSE GW-502"))]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("always_finding", "G7-HEALTHY"), ("hasty_finding", "G7-SLOW"), ("bench_recommends", "G7-BENCH-KEEP"), ("bench_leaves_setting", "G7-BENCH-CANCEL"), ("gw_double", "G7-GW-ROWS"), ("gw_dotdot", "G7-GW-PATHS"), ("bench_anything", "G7-BENCH-REFUSES"), ("keep_wrong", "G7-BENCH-BETTER"), ("gw_alters", "G7-GW-BYTES"), ("entropy_nats", "G7-PROBE")], p1_bugs=[("draft_zero", "G7-DRAFT")])


if __name__ == "__main__":
    sys.exit(selftest())
