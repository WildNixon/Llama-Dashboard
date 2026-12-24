"""G6: The new page. Prereg: gym/prereg/G6.json. Contract: gym/contracts/G6-artifacts.md.

Chromium opens the page, presses its controls by the contract's data-act hooks, and the effect is read from the server,
the process table and the files. Then the phone width, the keyboard, the contrast and the charts. page_driver.js runs
the browser and decides nothing. Selftest: run with no argument.
"""
from __future__ import annotations

import json
import os
import queue
import re
import shutil
import subprocess
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import MIB, Miss, toml_project, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G6", "The new page: every action, phone and keyboard, charts", "g6-v5"
LONG = "Qwen2.5-VL-3B-Instruct-with-a-rather-long-name-Q4_K_M"
VIEWS = ("now", "projects", "calls", "history", "tools")
m = lambda i, ctx=1024, slots=1, **k: dict({"id": i, "ctx": ctx, "slots": slots}, **k)  # noqa: E731


class Browser:
    """One Chromium on a world's page. A JavaScript error in a command is the page's miss, told in its own words."""

    def __init__(self, w):
        self.w, self.q = w, queue.Queue()
        with open(os.path.join(w.dir, "browser.err"), "ab") as err:
            self.p = subprocess.Popen(["node", os.path.join(R.LANES_DIR, "page_driver.js")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err, env=w.env, cwd=w.dir)
        w.procs.append(self.p)
        threading.Thread(target=lambda: [self.q.put(x) for x in self.p.stdout] and None or self.q.put(None), daemon=True).start()
        self.answer("Chromium starts", 40)
        self.js("the page loads", "await page.goto(arg, {waitUntil: 'load', timeout: 20000}); await page.waitForTimeout(800)", w.url + "/")
        self.js("the page draws controls", "await page.waitForSelector('[data-act]', {state: 'attached', timeout: 15000})")

    def answer(self, what, timeout):
        try:
            line = self.q.get(timeout=timeout)
        except queue.Empty:
            line = None
        d = json.loads(line) if line else {"error": "no answer from the browser within %d s" % timeout}
        if "error" in d:
            raise Miss(what, "done", d["error"])
        return d["value"]

    def js(self, what, code, arg=None, timeout=60):
        self.p.stdin.write((json.dumps({"code": code, "arg": arg}) + "\n").encode())
        self.p.stdin.flush()
        return self.answer(what, timeout)

    def view(self, v):
        self.js("view #" + v, "await K.go(arg); await page.waitForTimeout(500)", v)

    def unfold(self):
        self.js("open the folded sections", "await K.unfold(); await page.waitForTimeout(200)")

    def click(self, act, *ids):
        self.js("press data-act=%s %s" % (act, "/".join(ids)), "return K.press(arg.act, arg.ids)", {"act": act, "ids": list(ids) or None})

    def do(self, act, *ids):
        """Press, and agree if the page asks."""
        self.click(act, *ids)
        self.js("answer the question", "for (let i = 0; i < 8; i++) { if (await K.shown('confirm')) return K.press('confirm', null); await page.waitForTimeout(100); }")

    def field(self, name, like, value, must=True):
        ok = self.js("field " + name, "return K.field(arg[0], arg[1], arg[2])", [name, like, value])
        if must and not ok:
            raise Miss("an input for '%s'" % name, "data-field=\"%s\", or a label like /%s/, that takes %r" % (name, like, value), "none visible")
        return ok

    def request(self, method, path, since=0, timeout=10):
        """The newest API answer the page got for a path."""
        def look():
            hits = [n for n in self.js("requests", "return K.net")[since:] if n["method"] == method and n["url"].split("?")[0] == path]
            return hits[-1] if hits else None
        r = wait(look, timeout, "the page asks %s %s" % (method, path), every=0.3)
        return r, R.parse(r["body"]) or R.J()

    def sent(self):
        return self.js("requests", "return K.net.length")

    def text(self):
        return self.js("text", "return page.evaluate(() => document.body.innerText)")

    def shows(self, pattern, timeout=6):
        return wait(lambda: re.search(pattern, self.text(), re.I), timeout, "the page shows /%s/" % pattern, every=0.3)


def buttons(run):
    fleet = R.free_port()
    pr = {"p": toml_project({"main": ([m("alpha", 1536)], {})}, name="Pea", allow_unattended=True), "asks": toml_project({"main": ([m("alpha", 900)], {})}, name="Asker")}
    w = run.world("buttons", projects=pr, watch=(fleet,))
    b = Browser(w)
    st = lambda i: w.model(i)["status"]  # noqa: E731
    with run.unit("G6-POLICY"):
        csp = {k: v for k, _, v in (x.strip().partition(" ") for x in w.get("/").headers.get("content-security-policy", "").split(";")) if k}
        want = {"default-src": "'none'", "script-src": "'self' 'wasm-unsafe-eval'", "style-src": "'self'", "img-src": "'self'", "connect-src": "'self'"}
        run.check("the page's Content-Security-Policy", "eq", want, {k: csp.get(k) for k in want})
        for v in VIEWS:
            b.view(v)
        errs = b.js("console", "return K.errors")
        run.check("nothing of the page is blocked by it, and no script fails", "eq", [], errs[:5])
    with run.unit("G6-SERVER"):
        b.do("start")
        wait(lambda: w.state()["server"]["phase"] == "running" and len(w.pids()) == 1, 10, "Start starts one server")
        b.do("load", "alpha")
        w.wait_status("alpha", "loaded")
        b.do("load", "beta")
        w.wait_status("beta", "loaded")
        b.do("unload", "alpha")
        w.wait_status("alpha", "unloaded")
        run.check("Unload of alpha leaves beta", "eq", "loaded", st("beta"))
        b.do("unload-all")
        wait(lambda: st("beta") == "unloaded" and len(w.pids()) == 1, 10, "Unload all empties the card")
        with open(w.model_path("newcomer"), "wb") as fh:
            fh.truncate(4096)
        b.do("rescan")
        wait(lambda: w.model("newcomer"), 8, "Rescan finds the new file")
        b.do("stop")
        wait(lambda: w.state()["server"]["phase"] == "stopped" and not w.pids(), 10, "Stop stops it")
        run.control("dead-control", "eq", "running", w.state()["server"]["phase"], "stopped")
    with run.unit("G6-SETTINGS"):
        w.ok("/api/server/start")
        w.load("alpha")
        b.click("settings-open", "alpha")
        b.js("the dialog opens", "await page.waitForTimeout(400)")
        b.field("ctx", "context|ctx", 2048)
        b.field("slots", "slot|parallel", 2)
        b.do("settings-save")
        wait(lambda: w.slots("alpha") == [2048, 2048], 12, "Save gives alpha 2 slots of 2048")
        run.check("models.ini has it", "eq", True, bool(re.search(r"\[alpha\][^\[]*c = 4096[^\[]*parallel = 2|\[alpha\][^\[]*parallel = 2[^\[]*c = 4096", w.read("models.ini"))))
    with run.unit("G6-PROFILES"):
        b.do("profile-apply", "p/main")
        wait(lambda: w.state()["profile"]["active"] == "main" and w.slots("alpha") == [1536], 20, "Set up brings the profile up")
        n = b.sent()
        b.click("profile-check", "p/main")
        r, o = b.request("GET", "/api/profile/ready", n)
        run.check("Check asks for readiness", "eq", [200, True], [r["status"], o["ready"]])
        b.shows(r"\bready\b")
        sim = w.single("beta", fleet)
        wait(lambda: any(x["up"] for x in w.state()["watched"]), 8, "the watched server is up")
        b.do("watched-stop", str(fleet))
        wait(lambda: not R.alive(sim.pid), 10, "Stop on a watched server stops it")
    with run.unit("G6-LEASES"):
        w.ok("/api/server/stop", {"confirm": True})
        x = w.ask("asks", "main")
        w.wait_lease(x["id"], "needs_allow", timeout=5)
        b.do("deny", x["id"])
        w.wait_lease(x["id"], "refused", timeout=6)
        x = w.ask("asks", "main")
        w.wait_lease(x["id"], "needs_allow", timeout=5)
        b.do("allow", x["id"])
        w.wait_lease(x["id"], "active")
        pids = sorted(w.pids())
        b.click("stop")
        b.js("the page asks before it disturbs a project", "for (let i = 0; i < 50; i++) { if (await K.shown('confirm')) return true; await page.waitForTimeout(100); } throw new Error('no visible data-act=confirm')")
        run.check("and names the project", "eq", True, bool(re.search(r"\basker\b|\basks\b", b.text(), re.I)))
        b.click("cancel")
        time.sleep(1)
        run.check("Cancel changes nothing", "eq", ["active", pids], [w.lease(x["id"])["status"], sorted(w.pids())])
        run.check("and closes the question", "eq", False, b.js("is the question open", "return K.shown('confirm')"))
        b.do("release", x["id"])
        w.wait_lease(x["id"], "released", timeout=6)
        y = w.hold("p", "main")
        b.click("stop")
        b.click("confirm")
        w.wait_lease(y["id"], "failed", timeout=8)
        wait(lambda: not w.pids(), 6, "a confirmed Stop stops the server")


def tools(run):
    gpu = {"gpus": [{"name": "Fake", "used_mib": 1000.0, "total_mib": 10240.0, "util": 1.0, "temp": 40.0, "bandwidth_gbs": 500.0}], "memory": {}}
    pr = {"p": toml_project({"main": ([m("alpha", 1024)], {})}, allow_unattended=True)}
    w = run.world("tools", projects=pr, gpu=gpu, sizes={"alpha": 1000 * MIB, "beta": 300 * MIB}, fake={"gen_tps": 200}, start=False)
    w.cfg["fit_exe"] = os.path.join(w.dir, "llama-fit-params")
    shutil.copy2(w.bins.fake, w.cfg["fit_exe"])
    w.save_cfg()
    w.start_dash()
    b = Browser(w)
    with run.unit("G6-COMPARE"):
        runs = []
        for k in (3, 7):
            x = w.hold("p", "main", name="run of %d" % k)
            for i in range(k):
                w.gen("alpha", words("k%d-%d" % (k, i), 12), 20)
            wait(lambda: len(w.calls("n=5000&run=%d" % x["run_id"])) >= k, 6, "the run's calls have rows")
            w.ok("/api/lease/release", {"id": x["id"]})
            runs.append(x["run_id"])
        time.sleep(1.5)
        b.view("tools")
        b.view("history")
        n = b.sent()
        for f, like, i in (("a", r"first|run a|\ba\b", runs[0]), ("b", r"second|run b|\bb\b", runs[1])):
            b.field(f, like, i)
        b.click("compare")
        r, o = b.request("GET", "/api/runs/compare", n)
        run.check("the two runs are compared", "eq", sorted(runs), sorted([o["a"]["id"], o["b"]["id"]]))
        s = w.fetch("/api/runs/compare?a=%d&b=%d" % tuple(runs))
        run.check("the sums behind it: output of 3 and of 7 calls of 20", "eq", 80, s["b"]["summary"]["out_tokens"] - s["a"]["summary"]["out_tokens"])
        calls = [s[k]["summary"]["calls"] for k in "ab"]
        run.check("the difference in calls", "eq", 4, calls[1] - calls[0])
        num = lambda v: r"\b%s\b" % re.sub(r"(?<=\d)(?=(\d{3})+$)", lambda _: "[,.\\s\u202f]?", str(v))  # noqa: E731
        for v in (s["a"]["summary"]["out_tokens"], s["b"]["summary"]["out_tokens"]):
            b.shows(num(v))
    with run.unit("G6-SPEED-LIMIT"):
        w.up("alpha")
        w.gen("alpha", words("speed", 10), 100)
        sp = wait(lambda: w.model("alpha")["speed"], 6, "speed of the model against its limit")
        last = wait(lambda: next((c for c in w.calls("n=5") if c["out_tokens"] == 100), None), 5, "the call has a row")["gen_tps"]
        limit = 500e9 / (1000 * MIB)  # 477 tok/s: bandwidth over model size
        run.check("limit in tok/s: 500 GB/s over 1000 MiB", "near", [limit, 0.08 * limit], sp["limit_tps"])
        wait(lambda: abs(w.model("alpha")["speed"]["last_tps"] - last) < 1, 5, "last_tps is the last call's speed")
        sp = w.model("alpha")["speed"]
        run.check("percent", "near", [100 * last / sp["limit_tps"], 0.6], sp["percent"])
        b.view("now")
        wait(lambda: any(abs(float(x.replace(",", ".")) - sp["percent"]) <= 1 for x in re.findall(r"(\d+(?:[.,]\d+)?)\s*%", b.text())), 6, "the page shows %.0f %%" % sp["percent"], every=0.3)
    with run.unit("G6-TOOLS"):
        b.view("tools")
        n = b.sent()
        b.field("model", "model", "alpha", must=False)
        b.click("fit")
        r, o = b.request("POST", "/api/fit", n)
        run.check("Fit gives an estimate", "eq", [200, True, True], [r["status"], o["ok"], o["total_mib"] > 1000])
        b.shows(r"fit|tight|spill")
        n = b.sent()
        b.field("prompt", "prompt|text", "the sea at night")
        b.click("probe")
        r, o = b.request("POST", "/api/probe", n, 25)
        run.check("Probe asks with the prompt that was typed", "eq", [200, True, "the sea at night"], [r["status"], o["ok"], json.loads(r["sent"])["prompt"]])
        b.shows(re.escape(o["tokens"][0]["text"].strip()))
        w.ok("/api/profile/apply", {"name": "p/main", "confirm": True})
        b.field("profile", "profile", "main", must=False)
        b.do("bench-start")
        look = lambda: (lambda d: d["bench"] if "bench" in d else d)(w.fetch("/api/bench"))  # noqa: E731
        wait(lambda: look() and look()["status"] == "running", 8, "Speed test starts")
        b.do("bench-cancel")
        wait(lambda: look()["status"] == "cancelled", 15, "Cancel ends it")


def looks(run):
    fleet = R.free_port()
    pr = {"p": toml_project({"main": ([m(LONG, 1024)], {})}, name="A project with a longer name", allow_unattended=True), "asks": toml_project({"main": ([m("alpha", 900)], {})})}
    w = run.world("looks", models=("alpha", LONG), projects=pr, watch=(fleet,))
    w.hold("p", "main", name="first")
    for i in range(12):
        w.gen(LONG, words("c%d" % i, 10 + i), 12)
    w.gen(LONG, words("refused", 1200), 3)
    w.ask("asks", "main")
    b = Browser(w)
    with run.unit("G6-NOT-KNOWN"):
        g = w.gen(LONG, words("leaves", 10), 500, stream=True, cut=4)
        c = wait(lambda: next((c for c in w.calls("n=5") if c["task"] == g.task and c["model"] == LONG), None), 6, "a call whose client left has a row")
        run.check("its status", "eq", "cancelled", c["status"])
        b.view("calls")
        if c.get("tokens_known") is False:
            b.shows(r"not known|unknown")
        else:
            b.shows(r"cancel")
    with run.unit("G6-PHONE"):
        b.js("phone width", "await page.setViewportSize({width: 390, height: 844}); await page.waitForTimeout(400)")
        for v in VIEWS:
            b.view(v)
            b.unfold()
            got = b.js("widths", """return page.evaluate(() => { const W = document.documentElement.clientWidth;
                const wide = [...document.querySelectorAll('body *')].filter(e => window.__gym.seen(e) && e.getBoundingClientRect().right > W + 1).slice(-3).map(e => e.tagName + '.' + e.className + ' to ' + Math.round(e.getBoundingClientRect().right));
                return {scroll: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth), wide}; })""")
            run.check("#%s at 390 px: width of the content (past the edge: %s)" % (v, got["wide"]), "le", 390, got["scroll"])
        b.js("back to a desk", "await page.setViewportSize({width: 1200, height: 900})")
    with run.unit("G6-CONTRAST"):
        for scheme in ("light", "dark"):
            b.js("colour scheme", "await page.emulateMedia({colorScheme: arg}); await page.waitForTimeout(300)", scheme)
            for v in VIEWS:
                b.view(v)
                b.unfold()
                c = b.js("contrast", "return page.evaluate(() => window.__gym.contrast())")
                run.check("#%s, %s: texts were found" % (v, scheme), "ge", 3, c["all"])
                run.check("#%s, %s: texts under 4.5 to 1, of %d (%d over a picture left out)" % (v, scheme, c["all"], c["skipped"]), "eq", [], c["low"][:6])
        c = b.js("planted grey", """return page.evaluate(() => { const d = document.createElement('p'); d.id = 'gymgrey'; d.textContent = 'planted grey'; d.style.cssText = 'color:#999;background:#fff;position:static;opacity:1;font-size:16px';
            document.body.append(d); const r = window.__gym.contrast(); d.remove(); return r; })""")
        run.control("grey-on-white", "eq", [], [x for x in c["low"] if x["text"] == "planted grey"])
        b.js("colour scheme", "await page.emulateMedia({colorScheme: 'light'})")
    with run.unit("G6-FOCUS"):
        for v in VIEWS:
            b.view(v)
            b.unfold()
            got = b.js("tab through #" + v, """
                const all = () => page.evaluate(() => { const o = {}; for (const e of document.querySelectorAll('[data-act],a[href],button,summary,input,select,textarea')) if (window.__gym.seen(e) && !e.disabled && !e.closest('[aria-hidden=true]') && !['tab', 'radio', 'menuitem', 'option'].includes(e.getAttribute('role')) && e.type !== 'radio') o[window.__gym.key(e)] = window.__gym.look(e); return o; });
                await page.evaluate(() => { document.activeElement && document.activeElement.blur(); window.scrollTo(0, 0); });
                const plain = await all(), reached = {}, count = Object.keys(plain).length;
                for (let i = 0; i < count * 2 + 25; i++) { await page.keyboard.press('Tab'); await page.waitForTimeout(15);
                  const f = await page.evaluate(() => { const e = document.activeElement; return e && e !== document.body ? [window.__gym.key(e), window.__gym.look(e)] : null; }); if (f) { if (reached[f[0]]) { if (Object.keys(plain).every(k => reached[k])) break; } reached[f[0]] = f[1]; } }
                const now = await all();
                return {count, missed: Object.keys(plain).filter(k => k in now && !reached[k]), dull: Object.keys(reached).filter(k => plain[k] && reached[k] === plain[k])};""")
            run.check("#%s: controls found" % v, "ge", 1, got["count"])
            run.check("#%s: controls that Tab never reaches, of %d" % (v, got["count"]), "eq", [], got["missed"][:6])
            run.check("#%s: controls that look the same with focus" % v, "eq", [], got["dull"][:6])
    with run.unit("G6-KEYBOARD"):
        def key(act, i=None, press="Enter"):
            b.js("find the view of " + act, "await K.find(arg.act, arg.i ? [arg.i] : null)", {"act": act, "i": i})
            ok = b.js("Tab to " + act, "await page.evaluate(() => { document.activeElement && document.activeElement.blur(); }); return K.tabTo('e.dataset.act === a[0] && (!a[1] || e.dataset.id === a[1])', arg)", [act, i])
            run.need("%s is reached by Tab" % act, "eq", True, ok)
            b.js("press", "await page.keyboard.press(arg)", press)
        key("stop")
        b.js("the question comes", "for (let i = 0; i < 50; i++) { if (await K.shown('confirm')) return; await page.waitForTimeout(100); } throw new Error('no visible data-act=confirm')")
        run.need("confirm is reached by Tab", "eq", True, b.js("Tab to confirm", "if (await page.evaluate(() => (document.activeElement.dataset || {}).act === 'confirm')) return true; return K.tabTo('e.dataset.act === a', 'confirm')"))
        b.js("press", "await page.keyboard.press('Enter')")
        wait(lambda: not w.pids(), 10, "Stop and its question, by keyboard, stop the server")
        key("start")
        wait(lambda: w.state()["server"]["phase"] == "running", 10, "Start by keyboard")
        key("load", "alpha", "Space")
        w.wait_status("alpha", "loaded")
        key("settings-open", "alpha")
        b.js("wait", "await page.waitForTimeout(400)")
        run.need("the context input is reached by Tab", "eq", True, b.js("Tab to context", "return K.tabTo(\"e.tagName === 'INPUT' && (e.dataset.field === 'ctx' || /context|ctx/i.test(window.__gym.label(e)))\", null)"))
        b.js("type", "await page.keyboard.press('Control+A'); await page.keyboard.type('1280')")
        run.need("save is reached by Tab", "eq", True, b.js("Tab to save", "return K.tabTo(\"e.dataset.act === 'settings-save'\", null)"))
        b.js("press", "await page.keyboard.press('Enter')")
        wait(lambda: 1280 in w.slots("alpha"), 12, "a context typed by keyboard reaches the server")


def planted_history(gap):
    """An answer to /api/history: a curve of 41 points, with 15 to 25 missing."""
    t1 = time.time()
    pts = [{"t": t1 - 3600 + 90 * i, "v": None if gap and 15 <= i <= 25 else 50 + 30 * ((i * 7) % 5) / 4 + i / 2} for i in range(41)]
    return {"ok": True, "from": pts[0]["t"], "to": t1, "bucket_s": 90, "series": [{"name": "alpha", "model": "alpha", "unit": "tok/s", "points": pts}]}


def charts(run):
    w = run.world("charts")
    w.up("alpha")
    with run.unit("G6-HISTORY"):
        t0 = time.time()
        for i in range(3):
            w.gen("alpha", words("early%d" % i, 10), 40)
        time.sleep(4)
        for i in range(2):
            w.gen("alpha", words("late%d" % i, 10), 40)
        wait(lambda: len(w.calls()) == 5, 5, "five rows")
        time.sleep(1.2)
        get = lambda k: w.fetch("/api/history?metric=%s&from=%f&to=%f&points=20&model=alpha" % (k, t0 - 10, t0 + 10))  # noqa: E731
        vals = [p["v"] for s in get("tps")["series"] for p in s["points"]]
        run.check("speed: buckets with a value, for two bursts of calls", "eq", True, 1 <= sum(v is not None for v in vals) <= 6)
        run.check("an empty bucket is null, never 0", "eq", [True, False], [None in vals, 0 in vals])
        run.check("the values are the calls' speeds", "eq", True, all(min(c["gen_tps"] for c in w.calls()) - 1 <= v <= max(c["gen_tps"] for c in w.calls()) + 1 for v in vals if v is not None))
        run.check("calls counted", "eq", 5, sum(p["v"] or 0 for s in get("calls")["series"] for p in s["points"]))
        bad = [k for k in "tps prompt_tps ttft_p50 ttft_p95 vram spill gpu_util gpu_temp ctx_used calls speed_limit_pct".split() if w.get("/api/history?metric=" + k).status != 200]
        run.check("metrics without an answer", "eq", [], bad)
    b = Browser(w)
    with run.unit("G6-GAPS"):
        route = "await page.unroute('**/api/history*').catch(() => {}); await page.route('**/api/history*', r => r.fulfill({json: arg})); await K.go('now'); await page.reload(); await page.waitForTimeout(500); await K.go('history'); await page.waitForTimeout(1500); return page.evaluate(() => window.__gym.lines(0.42, 0.58))"
        lines = b.js("charts with a gap", route, planted_history(True))
        run.need("charts drawn as SVG lines in #history", "ge", 1, len(lines))
        run.check("points of a curve inside the gap", "eq", 0, sum(x["inside"] for x in lines))
        whole = b.js("charts without a gap", route, planted_history(False))
        run.need("the same charts without a gap", "ge", 1, len(whole))
        crossing = sum(x["inside"] for x in whole)
        run.need("the detector sees a curve that does cross", "ge", 1, crossing)
        run.control("a-line-over-the-gap", "eq", 0, crossing)


def drive(run):
    u = lambda s: ["G6-" + x for x in s.split()]  # noqa: E731
    probe = subprocess.run(["node", "-e", "require('playwright')"], capture_output=True, text=True) if shutil.which("node") else None
    if probe is None or probe.returncode:
        def none(run):
            for x in u("POLICY SERVER SETTINGS PROFILES LEASES COMPARE SPEED-LIMIT TOOLS NOT-KNOWN PHONE CONTRAST FOCUS KEYBOARD HISTORY GAPS"):
                run.blocked(x, "this machine has no Node with Playwright")
        return [(none, u("SERVER"))]
    return [(buttons, u("POLICY SERVER SETTINGS PROFILES LEASES")), (tools, u("COMPARE SPEED-LIMIT TOOLS")), (looks, u("NOT-KNOWN PHONE CONTRAST FOCUS KEYBOARD")), (charts, u("HISTORY GAPS"))]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("dead_button", "G6-SERVER"), ("low_contrast", "G6-CONTRAST"), ("wide", "G6-PHONE"), ("no_focus", "G6-FOCUS"), ("line_over_gap", "G6-GAPS"), ("gap_zero", "G6-HISTORY")])


if __name__ == "__main__":
    sys.exit(selftest())
