"""G1: Foundations. Prereg: gym/prereg/G1.json. Contract: gym/contracts/G1-artifacts.md.

Drives fake-llama-server itself, on both builds, with prompts whose token counts are known by construction (one word,
one token), and checks its answers, its ledger and its log against this lane's own arithmetic. It also runs the
project's tests, builds the Windows program and reads the GitHub workflow. Run with no argument for the selftest.
"""
from __future__ import annotations

import os
import re
import shutil
import struct
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import Miss, call, together, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G1", "Foundations: tests without a card, a faithful fake server, a Windows build", "g1-v2"

# What a finished or refused request writes, as text to find it by. The shape of the rest is compared with the real log.
ANCHORS = {"prompt time": r"prompt eval time", "output time": r"(?<!prompt )eval time", "total time": r"total time",
           "release": r"release: ", "refusal": r"exceeds the available context", "launch": r"launch_slot_"}
PLANTED = """[50001] slot launch_slot_: id  0 | task 0 | processing task, is_child = 0
[50001] prompt eval time =      12.34 ms /    10 tokens (    1.23 ms per token,   810.37 tokens per second)
[50001]        eval time =     100.00 ms /    16 tokens (    6.25 ms per token,   160.00 tokens per second)
[50001]       total time =     112.34 ms /    26 tokens
[50001] slot      release: id  0 | task 0 | stop processing: n_tokens = 25, truncated = 0
[50001] srv    send_error: task id = 3, error: request (9001 tokens) exceeds the available context size (8192 tokens), try increasing it
"""


def shape(line):
    """A log line without its numbers, its port prefix and its padding."""
    line = re.sub(r"^\s*\[\s*\d+\]\s*", "", line.strip())
    return re.sub(r"\s+", " ", re.sub(r"-?\d+(?:\.\d+)*", "#", line)).strip()


def shapes(text):
    return {k: {shape(x) for x in text.splitlines() if re.search(p, x)} for k, p in ANCHORS.items()}


def router(w, nmax=8, env=None, log="logs/llama-server.log"):
    """Start the fake as a router, as the dashboard would, without the dashboard."""
    p = w.spawn([w.bins.fake, "--host", "127.0.0.1", "--port", w.rport, "--models-preset", os.path.join(w.data, "models.ini"), "--models-max", nmax, "--metrics"],
                os.path.join("data", log), env)
    wait(lambda: call("GET", w.router + "/health", timeout=1).status == 200, 15, "the fake router answers /health")
    return p


def models(w):
    """The models of the preset. b9524 also lists an entry 'default' without a --model, as launcher.py knows."""
    return {m["id"]: m["status"] for m in call("GET", w.router + "/models", timeout=5).obj("/models")["data"] if "--model" in (m["status"].get("args") or [])}


def load(w, mid, want="loaded", timeout=10):
    r = call("POST", w.router + "/models/load", {"model": mid})
    if r.status != 200:
        raise Miss("POST /models/load %s" % mid, 200, "HTTP %s %s" % (r.status, r.text))
    if want:
        wait(lambda: models(w)[mid]["value"] == want, timeout, "%s is %s" % (mid, want))


def last(w, task, model="alpha"):
    return wait(lambda: next((x for x in reversed(w.ledger()) if x["task"] == task and x["model"] == model), None), 3, "a ledger row for task %s" % task)


def fake_scenario(build):
    b = build

    def go(run):
        mids = ("alpha", "beta", "gamma", "delta", "eps")
        w = run.world("fake-" + b, models=mids, build=b, star="n-gpu-layers = 99\nc = 512\nparallel = 1", start=False)
        w.set_fake(gen_tps=1000)
        router(w)
        with run.unit("G1-ROUTER-" + b):
            run.check("/props role", "eq", "router", call("GET", w.router + "/props").obj()["role"])
            run.check("ids in /models", "eq", sorted(mids), sorted(models(w)))
            run.check("nothing is loaded at the start", "eq", {m: "unloaded" for m in mids}, {m: s["value"] for m, s in models(w).items()})
            before = set(w.pids())
            load(w, "alpha")
            kids = {p: c for p, c in w.pids().items() if p not in before}
            args = models(w)["alpha"]["args"]
            port = args[args.index("--port") + 1]
            run.check("new processes after one load", "eq", 1, len(kids))
            run.check("the child listens on the port /models names", "eq", True, R.port_open(int(port)))
            run.check("--model in the args", "eq", w.model_path("alpha"), args[args.index("--model") + 1])
            run.check("/v1/models lists alpha", "has", "alpha", [m["id"] for m in call("GET", w.router + "/v1/models").obj()["data"]])
            run.check("loading a loaded model is refused", "ge", 400, call("POST", w.router + "/models/load", {"model": "alpha"}).status)
            run.check("an unknown model", "eq", 404, call("POST", w.router + "/models/load", {"model": "nobody"}).status)
            run.check("contexts in /slots", "eq", [512], w.slots("alpha"))
            run.check("POST /models/unload", "eq", 200, call("POST", w.router + "/models/unload", {"model": "alpha"}).status)
            wait(lambda: models(w)["alpha"]["value"] == "unloaded" and not any(R.alive(p) for p in kids), 5, "alpha is unloaded and its process gone")
        load(w, "alpha")
        with run.unit("G1-COUNTS-" + b):
            p1, tag = words("one" + b, 30), "x" + b
            a = R.generate(w.router + "/completion", {"model": "alpha", "prompt": p1})
            run.need("status of a plain call", "eq", 200, a.status)
            run.check("words when no length is asked", "eq", 16, len(a.text.split()))
            a2 = w.gen("alpha", p1, 16)
            run.check("the same prompt gives the same text", "eq", a.text.split(), a2.text.split())
            longer = w.gen("alpha", p1 + " " + words("more" + tag, 10), 7)
            other = w.gen("alpha", words("other" + tag, 25), 5)
            run.check("another prompt gives another text", "ne", a.text.split()[:5], other.text.split())
            again = w.gen("alpha", words("other" + tag, 25), 5, cache_prompt=False)
            chat = w.gen("alpha", words("chat" + tag, 12), 6, path="/v1/chat/completions")
            oai = w.gen("alpha", words("oai" + tag, 9), 4, path="/v1/completions")
            plan = [("first", a, 30, 0, 16), ("repeated", a2, 30, 29, 16), ("continued", longer, 40, 30, 7), ("unlike", other, 25, 0, 5),
                    ("repeated with cache_prompt off", again, 25, 0, 5), ("chat", chat, 12, 0, 6), ("v1 completion", oai, 9, 0, 4)]
            for name, g, n, reused, out in plan:
                run.need("%s: X-Fake-Task on the answer" % name, "ge", 0, g.task)
                x = last(w, g.task)
                run.check("%s: words in the answer" % name, "eq", out, len(g.text.split()))
                run.check("%s: ledger reused, out" % name, "eq", [reused, out], [x["reused"], x["out"]])
                run.check("%s: ledger prompt is the prompt's words, all or only the new ones" % name, "in", [n, n - reused], x["prompt"])
                run.check("%s: ledger times lie inside the request" % name, "eq", True, g.t0 - 0.5 <= x["started"] <= x["ended"] <= g.t1 + 0.5)
            run.control("repeat-counted-as-new-" + b, "eq", [0, 16], [last(w, a2.task)["reused"], last(w, a2.task)["out"]], [29, 16])
            run.note("%s: the ledger's prompt counts %s" % (b, "every token" if last(w, a2.task)["prompt"] == 30 else "new tokens only"))
            tot = call("GET", w.router + "/metrics?model=alpha&autoload=false").text
            m = re.search(r"tokens_predicted_total\s+([\d.e+]+)", tot)
            run.check("tokens_predicted_total in /metrics", "eq", float(sum(x[4] for x in plan)), float(m.group(1)) if m else None)
        with run.unit("G1-LIMITS-" + b):
            before = len(w.ledger())
            g = w.gen("alpha", words("big" + b, 512), 4)
            run.check("a prompt of exactly n_ctx tokens", "eq", 400, g.status)
            run.check("the refusal's text", "hasi", "exceeds the available context size", g.raw.decode("utf-8", "replace"))
            wait(lambda: "exceeds the available context size" in w.log_text(), 3, "the refusal is in the log")
            run.check("output of the refused call in the ledger", "eq", [0], [x["out"] for x in w.ledger()[before:]])
            run.check("a prompt of n_ctx - 1 tokens", "eq", 200, w.gen("alpha", words("fit" + b, 511), 1).status)
            g = w.gen("alpha", words("full" + b, 500), 60)
            run.check("output with room for 12 tokens", "near", [12, 1], len(g.text.split()))
            line = wait(lambda: next((x for x in w.log_text().splitlines() if "release" in x and re.search(r"task\s+%d\b" % g.task, x)), None), 3, "the release line of the cut call")
            run.check("the log says the context was full", "has", "truncated = 1", re.sub(r"\s+", " ", line))
        with run.unit("G1-STREAM-" + b):
            w.set_fake(gen_tps=50)
            p = words("st" + b, 20)
            s = w.gen("alpha", p, 30, stream=True, ignore_eos=True)
            w.set_fake(gen_tps=1000)
            run.check("a streamed text equals the same call not streamed", "eq", w.gen("alpha", p, 30).text.split(), s.text.split())
            run.check("the pieces come over time: seconds from first to last at 50 tok/s for 30 tokens", "ge", 0.35, s.t1 - (s.first or s.t1))
            c = w.gen("alpha", p, 8, stream=True, path="/v1/chat/completions")
            run.check("a streamed chat ends with [DONE]", "has", "[DONE]", c.raw.decode()[-60:])
            run.check("words in a streamed chat", "eq", 8, len(c.text.split()))
            pr = w.gen("alpha", p, 6, n_probs=5)
            cp = (pr.json or {}).get("completion_probabilities") if isinstance(pr.json, dict) else None
            run.check("n_probs = 5 gives five candidates for each of 6 tokens", "eq", [5] * 6, [len(t.get("top_logprobs") or t.get("top_probs") or []) for t in cp or []])
            w.set_fake(gen_tps=100)
            g = w.gen("alpha", p, 300, stream=True, cut=5)
            x = last(w, g.task)
            run.check("output after the client left at 5 of 300 tokens", "le", 150, x["out"])
            w.set_fake(gen_tps=1000)
        with run.unit("G1-BUSY-" + b):
            w.set_fake(gen_tps=200)
            t0 = time.time()
            two = together(*[lambda i=i: w.gen("alpha", words("q%d" % i + b, 10), 100) for i in range(2)])
            run.check("two calls on one slot both succeed", "eq", [200, 200], [g.status for g in two])
            run.check("one waits for the other: seconds for 2 x 100 tokens at 200 tok/s", "ge", 0.9, time.time() - t0)
            w.set_fake(prompt_tps=150, gen_tps=1000)

            def look():
                time.sleep(0.8)
                return call("GET", w.router + "/slots?model=alpha&autoload=false", timeout=0.8)
            _, r = together(lambda: w.gen("alpha", words("slow" + b, 450), 2), look)
            if b == "b9524":
                run.check("/slots while a prompt is read, b9524: no answer within 0.8 s", "eq", 0, r.status)
            else:
                run.check("/slots while a prompt is read, b13681: it answers", "eq", 200, r.status)
                run.check("and shows the slot at work", "eq", [True], [bool(s.get("is_processing")) for s in r.json or []] if isinstance(r.json, list) else r.text)
            w.set_fake(prompt_tps=20000)
        with run.unit("G1-LOG-" + b):
            d = os.path.join(run.bins.root, "crates", "dash-engine", "tests", "logs")
            if run.bins.stand_in:
                d = os.path.join(run.bins.samples, b)
                os.makedirs(d)
                with open(os.path.join(d, b + ".log"), "w") as fh:
                    fh.write(PLANTED)
            files = [os.path.join(x, f) for x, _, fs in os.walk(d) for f in fs if b[1:] in os.path.relpath(os.path.join(x, f), d)]
            run.need("a real log sample of %s under %s, by its file name" % (b, d), "ge", 1, len(files))
            text = ""
            for f in files:
                with open(f, encoding="utf-8", errors="replace") as fh:
                    text += fh.read() + "\n"
            real, mine = shapes(text), shapes(w.log_text())
            run.check("kinds of request line in the real sample", "ge", 4, sum(bool(v) for v in real.values()))
            for k in ANCHORS:
                if real[k]:
                    run.need("%s: the fake writes it" % k, "ge", 1, len(mine[k]))
                    for s in sorted(mine[k]):
                        run.check("%s: the fake's line has a shape the real log has" % k, "in", sorted(real[k]), s)
            run.control("wrong-shape-" + b, "in", sorted(real["release"]), shape("slot released id 3 task 4 with 5 tokens"))
        with run.unit("G1-FAULTS-" + b):
            w.set_fake(fail_load=["beta"], hang_load=["gamma"], die_load=["delta"], no_output=["eps"], load_ms=900)
            have = set(w.pids())
            load(w, "beta", None)
            s = wait(lambda: (lambda s: s if s.get("failed") else None)(models(w)["beta"]), 5, "beta (fail_load) is marked failed")
            run.check("exit code of a failed load", "eq", 1, s["exit_code"])
            load(w, "gamma", None)
            load(w, "delta", None)
            t0 = time.time()
            load(w, "eps")
            run.check("load_ms = 900: seconds to load", "ge", 0.8, time.time() - t0)
            time.sleep(1.2)
            st, new = models(w), {p: c for p, c in w.pids().items() if p not in have}
            run.check("hang_load and die_load both stay on loading", "eq", ["loading", "loading"], [st["gamma"]["value"], st["delta"]["value"]])
            run.check("the hanging child lives, the dying one does not", "eq", [1, 0], [sum(w.model_path(m) in c for c in new.values()) for m in ("gamma", "delta")])
            run.check("no_output: a loaded model answers a generation with", "eq", 500, w.gen("eps", "a b c", 4).status)
            w.set_fake(no_output=[])
            run.check("the file is read again: the same model works now", "eq", 200, w.gen("eps", "a b c", 4).status)
            R.end_all(w.mark)  # crash_after_calls counts from the router's start, so it gets a fresh one
            w.set_fake(crash_after_calls=2, fail_load=[], hang_load=[], die_load=[], load_ms=100)
            p = router(w)
            load(w, "alpha")
            run.check("crash_after_calls = 2: the first call", "eq", [200, True], [w.gen("alpha", "d e f", 2).status, R.alive(p.pid)])
            w.gen("alpha", "g h i", 2)
            wait(lambda: p.poll() is not None, 5, "crash_after_calls = 2: the router ends itself after the second")
    return go


def env_and_single(run):
    w = run.world("env", models=("alpha", "beta", "gamma"), star="c = 512", start=False)
    with run.unit("G1-ENV"):
        t0 = time.time()
        os.remove(w.fake_cfg)
        p = w.spawn([w.bins.fake, "--host", "127.0.0.1", "--port", w.rport, "--models-preset", os.path.join(w.data, "models.ini"), "--models-max", 4],
                    env={"FAKE_LLAMA_FAIL_LOAD": "beta,gamma", "FAKE_LLAMA_GEN_TPS": "40", "FAKE_LLAMA_SLOW_START_MS": "1500"})
        wait(lambda: call("GET", w.router + "/health", timeout=0.4).status == 200, 15, "the router answers /health")
        run.check("slow_start_ms = 1500: seconds until /health answers", "ge", 1.4, time.time() - t0)
        for m in ("beta", "gamma"):
            load(w, m, None)
            wait(lambda m=m: models(w)[m].get("failed"), 5, "%s fails, from FAKE_LLAMA_FAIL_LOAD=beta,gamma" % m)
        load(w, "alpha")
        g = w.gen("alpha", "a b c", 40)
        run.check("FAKE_LLAMA_GEN_TPS = 40: seconds for 40 tokens", "near", [1.05, 0.35], g.t1 - g.t0)
        w.fake = {"gen_tps": 2000}
        w.set_fake()
        g = w.gen("alpha", "a b d", 40)
        run.check("the file wins over the environment: seconds for 40 tokens at 2000 tok/s", "le", 0.6, g.t1 - g.t0)
        p.kill()
    with run.unit("G1-SINGLE"):
        port = R.free_port()
        w.single("alpha", port)
        base = "http://127.0.0.1:%d" % port
        run.check("model_path in /props", "eq", w.model_path("alpha"), call("GET", base + "/props").obj()["model_path"])
        g = R.generate(base + "/completion", {"prompt": words("s", 10), "n_predict": 9})
        run.check("words from a single-model server", "eq", [200, 9], [g.status, len(g.text.split())])
        run.check("/slots is a list", "eq", True, isinstance(call("GET", base + "/slots").json, list))
    with run.unit("G1-FIT"):
        with open(w.model_path("gamma"), "wb") as fh:
            fh.truncate(48 * R.MIB)
        named = os.path.join(w.dir, "llama-fit-params")
        shutil.copy2(w.bins.fake, named)
        for what, cmd in (("-fitp on first", [w.bins.fake, "-fitp", "on"]), ("under the name llama-fit-params", [named])):
            rc, out = R.run_command(cmd + ["-m", w.model_path("gamma"), "-c", "8192"], w.dir, os.path.join(w.dir, "fit.out"), 20, w.env)
            run.check("%s: exit code" % what, "eq", 0, rc)
            nums = [set(float(x) for x in re.findall(r"\d+(?:\.\d+)?", ln)) for ln in out.splitlines()]
            ok = any({48.0, 256.0, 100.0} <= n for n in nums) or {48.0, 256.0, 100.0} <= set().union(*nums)
            run.check("%s: prints model 48, context 8192/32 = 256 and compute 100" % what, "eq", True, ok or out[-300:])


def tests(run):
    if run.bins.stand_in:
        run.blocked("G1-TESTS", "the stand-in has no crates")
        return
    with run.unit("G1-TESTS"):
        run.note("nvidia-smi here: %s" % (shutil.which("nvidia-smi") or "none"))
        rc, out = R.run_command(["cargo", "test", "--workspace"], run.bins.root, os.path.join(run.dir, "cargo-test.log"), 1500)
        res = [(int(a), int(b), int(c)) for a, b, c in re.findall(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", out)]
        if rc != 0:
            bad = re.findall(r"^test (.+) \.\.\. FAILED", out, re.M)
            raise Miss("cargo test --workspace", "exit 0", "exit %s; failed tests: %s; end of output: %s" % (rc, bad[:10], out[-500:]))
        run.check("failed tests", "eq", 0, sum(r[1] for r in res))
        run.check("tests that ran", "ge", 1, sum(r[0] for r in res))
        run.note("cargo test: %d passed, %d ignored" % (sum(r[0] for r in res), sum(r[2] for r in res)))


def windows(run):
    if run.bins.stand_in:
        run.blocked("G1-WINDOWS", "the stand-in has no crates")
        return
    target = "x86_64-pc-windows-gnu"
    rc, out = R.run_command(["rustc", "--print", "sysroot"], run.bins.root, os.path.join(run.dir, "sysroot.log"), 60)
    if rc != 0 or not os.path.isdir(os.path.join(out.strip().splitlines()[-1], "lib", "rustlib", target)):
        run.blocked("G1-WINDOWS", "this machine has no Rust target %s (rustup target add %s)" % (target, target))
        return
    if not shutil.which("x86_64-w64-mingw32-gcc"):
        run.blocked("G1-WINDOWS", "this machine has no x86_64-w64-mingw32-gcc (apt-get install gcc-mingw-w64-x86-64)")
        return
    with run.unit("G1-WINDOWS"):
        rc, out = R.run_command(["cargo", "build", "--release", "--target", target, "-p", "dash-server"], run.bins.root, os.path.join(run.dir, "windows.log"), 1500)
        if rc != 0:
            raise Miss("cargo build for " + target, "exit 0", "exit %s: %s" % (rc, out[-600:]))
        exe = os.path.join(run.bins.root, "target", target, "release", "llama-dash.exe")
        run.need("llama-dash.exe is there", "eq", True, os.path.isfile(exe))
        with open(exe, "rb") as fh:
            head = fh.read(4096)
        pe = struct.unpack_from("<I", head, 0x3C)[0]
        run.check("a Windows program for x86-64 (MZ, PE, machine)", "eq", ["MZ", "PE", 0x8664],
                  [head[:2].decode("latin1"), head[pe:pe + 2].decode("latin1"), struct.unpack_from("<H", head, pe + 4)[0]])


def workflow(run):
    if run.bins.stand_in:
        run.blocked("G1-CI", "the stand-in has no workflow")
        return
    with run.unit("G1-CI"):
        p = os.path.join(run.bins.root, ".github", "workflows", "ci.yml")
        run.need(".github/workflows/ci.yml is there", "eq", True, os.path.isfile(p))
        with open(p, encoding="utf-8") as fh:
            text = "\n".join(re.sub(r"(^|\s)#.*", "", x) for x in fh)
        for what, pat in (("a Windows runner", r"windows-(latest|20\d\d)"), ("a Linux runner", r"ubuntu-(latest|\d\d)"), ("cargo build", r"cargo\s+build"), ("cargo test", r"cargo\s+test"),
                          ("it runs on push or pull request", r"\b(push|pull_request)\b")):
            run.check("ci.yml has " + what, "eq", True, bool(re.search(pat, text)))


def drive(run):
    per = ("ROUTER", "COUNTS", "LIMITS", "STREAM", "BUSY", "LOG", "FAULTS")
    out = [(fake_scenario(b), ["G1-%s-%s" % (u, b) for u in per]) for b in R.BUILDS]

    def heavy(run):
        for fn in (workflow, tests, windows):
            fn(run)
    return out + [(env_and_single, ["G1-ENV", "G1-SINGLE", "G1-FIT"]), (heavy, ["G1-TESTS", "G1-WINDOWS", "G1-CI"])]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("no_reuse", "G1-COUNTS-b9524"), ("ctx_off_by_one", "G1-LIMITS-b13681")], contract_only=("G1-TESTS", "G1-WINDOWS", "G1-CI"))


if __name__ == "__main__":
    sys.exit(selftest())
