"""G6: The new page. Prereg: gym/prereg/G6.json. Contract: gym/contracts/G6-artifacts.md.

Chromium opens the page, presses its controls by the contract's data-act hooks, and the effect is read from the server,
the process table and the files. Then the phone width, the keyboard, the contrast and the charts. page_driver.js runs
the browser and decides nothing. Selftest: run with no argument.
"""
from __future__ import annotations

import contextlib
import json
import os
import queue
import random
import re
import shutil
import subprocess
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import MIB, Miss, toml_project, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G6", "The new page: every action, phone and keyboard, charts", "g6-v12"
LONG = "Qwen2.5-VL-3B-Instruct-with-a-rather-long-name-Q4_K_M"
VIEWS = ("overview", "models", "performance", "projects", "tools", "log")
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
            raise Miss(what, "done", re.sub(r"\x1b\[[0-9;]*m", "", d["error"]))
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

    def profile(self, act, name):
        """A profile's own button, or one button beside a drop-down of profiles; then agree if the page asks."""
        self.js("%s for %s" % (act, name), """
            for (let i = 0; i < 2; i++) for (const v of ['projects', 'overview']) { await K.go(v); await page.waitForTimeout(300);
              for (const h of await page.$$(`[data-act="${arg[0]}"]`)) if (await h.evaluate((e, id) => window.__gym.seen(e) && !e.disabled && e.dataset.id === id, arg[1])) { await h.click(); return; }
              for (const h of await page.$$('select[data-field=profile]')) if (await h.evaluate(e => window.__gym.seen(e))) {
                const o = await h.evaluate((e, id) => ([...e.options].find(o => o.value === id || o.textContent.includes(id)) || {}).value, arg[1]);
                if (!o) continue;
                await h.selectOption(o); await page.waitForTimeout(200);
                for (const b of await page.$$(`[data-act="${arg[0]}"]`)) if (await b.evaluate(e => window.__gym.seen(e) && !e.disabled)) { await b.click(); return; } } }
            throw new Error('no visible data-act=' + arg[0] + ' with data-id=' + arg[1] + ', and no profile drop-down that offers it');""", [act, name])
        self.js("answer the question", "for (let i = 0; i < 8; i++) { if (await K.shown('confirm')) return K.press('confirm', null); await page.waitForTimeout(100); }")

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


def soon(run, what, expected, look, timeout=8):
    """A check of something the page needs a moment for: looked at until it is so, and judged as it then is."""
    end, seen = time.time() + timeout, look()
    while seen != expected and time.time() < end:
        time.sleep(0.25)
        seen = look()
    run.check(what, "eq", expected, seen)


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
        b.js("the panel opens", "await page.waitForTimeout(400)")
        b.field("ctx", "context|ctx", 2048)
        b.field("slots", "slot|parallel", 2)
        b.do("settings-save")
        wait(lambda: w.slots("alpha") == [2048, 2048], 12, "Save gives alpha 2 slots of 2048")
        run.check("models.ini has it", "eq", True, bool(re.search(r"\[alpha\][^\[]*c = 4096[^\[]*parallel = 2|\[alpha\][^\[]*parallel = 2[^\[]*c = 4096", w.read("models.ini"))))
    with run.unit("G6-PROFILES"):
        b.profile("profile-apply", "p/main")
        wait(lambda: w.state()["profile"]["active"] == "main" and w.slots("alpha") == [1536], 20, "Set up brings the profile up")
        n = b.sent()
        b.profile("profile-check", "p/main")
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
        where = []
        for v in VIEWS:
            b.view(v)
            if not b.js("is Allow there", "for (let i = 0; i < 15; i++) { if (await K.shown('allow') && await K.shown('deny')) return true; await page.waitForTimeout(100); } return false"):
                where.append(v)
        run.check("tabs without Allow and Deny while a project asks", "eq", [], where)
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
        n = b.sent()
        b.click("confirm")
        w.wait_lease(y["id"], "failed", timeout=8)
        said = lambda: [c for c in (json.loads(x["sent"] or "{}").get("confirm") for x in b.js("requests", "return K.net")[n:] if x["url"].startswith("/api/server/stop")) if c is not None]  # noqa: E731
        run.check("the page confirms with the id of the lease it named", "eq", [y["id"]], wait(said, 5, "a Stop that confirms"))
        wait(lambda: not w.pids(), 6, "a confirmed Stop stops the server")


FLIP = 0  # for twice(): the second press comes just after the button's meaning has flipped


class TooLate(Exception):
    """This machine pressed later than the promise under test reaches."""


def careful(run):
    """Clicks that come twice, and a State that lacks for a moment what the user has chosen."""
    pr = {"p": toml_project({"one": ([m("alpha", 1024)], {}), "two": ([m("beta", 1024)], {})}, allow_unattended=True)}
    w = run.world("careful", projects=pr)
    b = Browser(w)

    still_there = []  # buttons whose opposite never came to the same spot: nothing to press there
    late = []  # the page promises 700 ms: a second press that this machine brought later than that proves nothing

    flips = {"start": "stop", "stop": "start", "load": "unload", "unload": "load"}

    def flip(act, *ids):
        """Press, wait until the button at that spot means the opposite, and press again 200 ms later. The milliseconds from the flip."""
        return b.js("press %s, and again when it has flipped" % act, """let r = null; for (let i = 0; i < 10 && !r; i++) r = await (await K.still(arg.act, arg.ids)).boundingBox().catch(() => null);
            const x = r.x + r.width / 2, y = r.y + r.height / 2; await page.mouse.click(x, y); let t = Date.now(), end = t + 8000, hit = false;
            while (!hit && Date.now() < end) { const now = Date.now(); hit = await page.evaluate(([x, y, to]) => { const e = (document.elementFromPoint(x, y) || document.body).closest('[data-act]'); return !!e && e.dataset.act === to; }, [x, y, arg.to]); if (!hit) { t = now; await page.waitForTimeout(15); } }
            if (!hit) { await page.waitForTimeout(500); return -1; }
            await page.waitForTimeout(200); await page.mouse.click(x, y); const took = Date.now() - t; await page.waitForTimeout(1500); return took;""", {"act": act, "ids": list(ids) or None, "to": flips[act]})

    def twice(act, gap, *ids):
        n = b.sent()
        real = flip(act, *ids) if gap == FLIP else b.js("press %s twice, %d ms apart" % (act, gap), """let r = null; for (let i = 0; i < 10 && !r; i++) r = await (await K.still(arg.act, arg.ids)).boundingBox().catch(() => null);
            const x = r.x + r.width / 2, y = r.y + r.height / 2, t = Date.now(); await page.mouse.click(x, y); await page.waitForTimeout(arg.gap); await page.mouse.click(x, y); const took = Date.now() - t; await page.waitForTimeout(1800); return took;""", {"act": act, "ids": list(ids) or None, "gap": gap})
        if real < 0:
            still_there.append(act)
        if gap < 700 and real > 690:  # from before the first press, or the flip, until after the second
            late.append(real)
            raise TooLate()
        return [x["url"].split("?")[0].replace("/api/", "") for x in b.js("requests", "return K.net")[n:] if x["method"] == "POST" and re.search(r"server/|models/(un)?load", x["url"])]

    said = lambda gap: "the second time 200 ms after the button has flipped" if gap == FLIP else "%d ms apart" % gap  # noqa: E731

    def once_round(gap):
        got = twice("start", gap)
        run.check("Start twice, %s: what the page asked for" % said(gap), "eq", ["server/start"], got[:1] if set(got) == {"server/start"} else got)
        run.check("and the server runs", "eq", ["running", 1], [w.state()["server"]["phase"], len(w.pids())])
        got = twice("load", gap, "alpha")
        run.check("Load twice, %s" % said(gap), "eq", ["models/load"], got[:1] if set(got) == {"models/load"} else got)
        w.wait_status("alpha", "loaded", 6)
        got = twice("unload", gap, "alpha")
        run.check("Unload twice, %s" % said(gap), "eq", ["models/unload"], got[:1] if set(got) == {"models/unload"} else got)
        w.wait_status("alpha", "unloaded", 6)
        got = twice("stop", gap)
        run.check("Stop twice, %s" % said(gap), "eq", ["server/stop"], got[:1] if set(got) == {"server/stop"} else got)
        run.check("and the server stays down", "eq", ["stopped", {}], [w.state()["server"]["phase"], w.pids()])
    with run.unit("G6-DOUBLE-CLICK"):
        for gap in (100, 300, 500, FLIP):
            for _ in range(5):
                try:
                    once_round(gap)
                    break
                except TooLate:
                    time.sleep(1)
                    w.ok("/api/server/stop", {"confirm": True})
                    wait(lambda: w.state()["server"]["phase"] == "stopped" and not w.pids(), 10, "the server is down for another try")
                    b.js("the page shows it", "for (let i = 0; i < 80 && !(await K.shown('start')); i++) await page.waitForTimeout(100); await page.waitForTimeout(800)")
            else:
                run.blocked("G6-DOUBLE-CLICK", "this machine is too slow to press twice within 700 ms; the second press came after %s ms" % late)
                raise R.Stop()
        if still_there:
            run.note("double click: the opposite button does not come to the same spot for %s" % ", ".join(still_there))
        if late:
            run.note("double click: %d tries came too late and were made again" % len(late))
        got = twice("start", 1500)
        run.check("two presses 1.5 s apart are two wishes: Start, then Stop", "eq", ["server/start", "server/stop"], got)
    with run.unit("G6-SLIDE"):
        w.up()
        wait(lambda: w.state()["server"]["phase"] == "running", 5, "the server runs")
        whole = json.loads(json.dumps(w.state()))
        less = dict(whole, models=[x for x in whole["models"] if x["id"] != "alpha"])
        b.view("models")
        b.js("plant the whole state", "await K.plant(arg)", whole)
        n = b.sent()
        slide = lambda: b.js("alpha goes, and beta slides under the pointer", """K.planted = arg[1]; const r = await (await K.still('load', ['alpha'])).boundingBox(), x = r.x + r.width / 2, y = r.y + r.height / 2; await page.mouse.move(x, y);
            const under = () => page.evaluate(([x, y]) => { const e = (document.elementFromPoint(x, y) || document.body).closest('[data-act]'); return e ? e.dataset.act + ' ' + e.dataset.id : ''; }, [x, y]);
            K.planted = arg[0]; let u = '', t = Date.now(); for (let i = 0; i < 800 && u !== 'load beta'; i++) { const now = Date.now(); u = await under(); if (u !== 'load beta') { t = now; await page.waitForTimeout(10); } }
            await page.mouse.click(x, y); const late = Date.now() - t; await page.waitForTimeout(1200); return [u, late];""", [less, whole])
        for _ in range(6):  # the page promises 400 ms: a click that this machine brought later is made again
            n = b.sent()
            got, late_by = slide()
            if got != "load beta" or late_by < 390:
                break
            w.ok("/api/models/unload", {"model": "beta"})
            w.wait_status("beta", "unloaded", 6)
        else:
            run.blocked("G6-SLIDE", "this machine is too slow to click within 400 ms of a button's move: %d ms" % late_by)
            raise R.Stop()
        run.need("beta's Load button came to where alpha's was", "eq", "load beta", got)
        loads = lambda: [json.loads(x["sent"] or "{}").get("model") for x in b.js("requests", "return K.net")[n:] if x["url"].startswith("/api/models/load")]  # noqa: E731
        run.check("a click in that moment loads nothing", "eq", [[], "unloaded"], [loads(), w.model("beta")["status"]])
        b.click("load", "beta")
        w.wait_status("beta", "loaded", 8)
        run.check("a click after it has stood still loads beta, once", "eq", ["beta"], loads())
        b.js("the program's own state again", "await K.unplant(); await page.reload(); await page.waitForTimeout(600)")
        w.ok("/api/server/stop")
    with run.unit("G6-CHOICE"):
        w.up("alpha")
        whole = json.loads(json.dumps(w.state()))
        lacks = json.loads(json.dumps(whole))
        lacks["models"] = [x for x in lacks["models"] if x["id"] != "beta"]
        lacks["profile"]["names"] = [x for x in lacks["profile"]["names"] if x["name"] != "two"]
        for p in lacks["projects"]:
            p["profiles"] = [x for x in p["profiles"] if x["name"] != "two"]
        panel = """return page.evaluate(() => { let e = [...document.querySelectorAll('[data-field=ctx]')].find(e => window.__gym.seen(e)) || [...document.querySelectorAll('[data-act=settings-save]')].find(e => window.__gym.seen(e));
            while (e && !e.querySelector('[data-act=settings-save]')) e = e.parentElement; if (!e) return {text: 'no settings panel', save: false, ctx: null}; const s = e.querySelector('[data-act=settings-save]'), c = e.querySelector('[data-field=ctx]');
            return {text: e.innerText.replace(/\\s+/g, ' '), save: !s.disabled && s.getAttribute('aria-disabled') !== 'true', ctx: c && c.value.replace(/\\D/g, '')}; })"""
        b.view("models")
        b.js("plant the whole state", "await K.plant(arg)", whole)
        b.click("settings-open", "beta")
        b.field("ctx", "context|ctx", 3072)
        ini = w.read("models.ini")
        n = b.sent()
        b.js("a State without beta", "K.planted = arg; await page.waitForTimeout(2500)", lacks)
        missing = r"missing|not (there|listed|found|in)|gone|no longer"
        with contextlib.suppress(Miss):
            wait(lambda: re.search(missing, b.js("the panel", panel)["text"], re.I), 8, "the page has the State without beta", every=0.3)
        got = b.js("the panel", panel)
        run.check("the panel still names beta", "eq", True, "beta" in got["text"] or got["text"][:200])
        run.check("says that it is missing", "eq", True, bool(re.search(missing, got["text"], re.I)) or got["text"][:300])
        run.check("and Save is blocked", "eq", False, got["save"])
        b.js("press Save all the same", "const h = await page.$('[data-act=settings-save]'); if (h) await h.click({force: true, timeout: 1000}).catch(() => {}); await page.waitForTimeout(600)")
        run.check("nothing was saved", "eq", [ini, []], [w.read("models.ini"), [x["url"] for x in b.js("requests", "return K.net")[n:] if x["method"] == "POST" and "/api/fit" not in x["url"]]])
        b.js("beta is back", "K.planted = arg; await page.waitForTimeout(2500)", whole)
        with contextlib.suppress(Miss):
            wait(lambda: b.js("the panel", panel)["save"], 8, "Save is free again", every=0.3)
        got = b.js("the panel", panel)
        run.check("beta is still chosen, with what was typed", "eq", [True, "3072"], ["beta" in got["text"], got["ctx"]])
        b.click("settings-save")
        r, _ = b.request("POST", "/api/models/settings", n)
        run.check("Save changes beta alone", "eq", ["beta", 3072], [json.loads(r["sent"]).get(k) for k in ("model", "ctx")])
        wait(lambda: "c = 3072" in w.read("models.ini"), 5, "models.ini has it")
        run.check("alpha's section is as it was", "eq", ini.split("[alpha]")[1].split("[")[0], w.read("models.ini").split("[alpha]")[1].split("[")[0])
        chosen = "return page.evaluate(() => { const e = [...document.querySelectorAll('select[data-field=profile]')].find(e => window.__gym.seen(e)); return e ? e.value + ' ' + (e.selectedOptions[0] || {textContent: ''}).textContent : null; })"
        where = next((v for v in ("overview", "projects", "tools") if (b.view(v), b.js("profile", chosen))[1] is not None), None)
        run.need("a drop-down of profiles in some view", "ne", None, where)
        run.need("choose profile two", "eq", True, b.field("profile", "profile", "two"))
        b.js("a State without it", "K.planted = arg; await page.waitForTimeout(2500)", lacks)
        run.check("the choice of a profile does not move either", "has", "two", b.js("profile", chosen))
        b.js("it is back", "K.planted = arg; await page.waitForTimeout(2500)", whole)
        run.check("and is still the same after it", "has", "two", b.js("profile", chosen))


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
        b.view("performance")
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
        b.view("overview")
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
        b.view("performance")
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
        def tab_to(what, test, arg, act, i=None):
            """Tab to a control and wait until it stands still. A redraw in that moment may take the focus along: then Tab again, as a person would."""
            for _ in range(4):
                run.need("%s is reached by Tab" % what, "eq", True, b.js("Tab to " + what, "return K.tabTo(%s, arg)" % json.dumps(test), arg))
                b.js(what + " has come to rest", "await K.still(arg.act, arg.i ? [arg.i] : null)", {"act": act, "i": i})
                if b.js("focus", "return page.evaluate(([t, a]) => !!document.activeElement && (e => e.dataset && e.dataset.act === t && (!a || e.dataset.id === a))(document.activeElement), arg)", [act, i]):
                    return
            raise Miss("%s keeps the focus long enough to be pressed" % what, "in one of 4 tries", "in none")

        def key(act, i=None, press="Enter"):
            b.js("find the view of " + act, "await K.still(arg.act, arg.i ? [arg.i] : null)", {"act": act, "i": i})
            b.js("start at the top", "await page.evaluate(() => { document.activeElement && document.activeElement.blur(); })")
            tab_to(act, "e.dataset.act === a[0] && (!a[1] || e.dataset.id === a[1])", [act, i], act, i)
            b.js("press", "await page.keyboard.press(arg)", press)
        key("stop")
        b.js("the question comes", "for (let i = 0; i < 50; i++) { if (await K.shown('confirm')) return; await page.waitForTimeout(100); } throw new Error('no visible data-act=confirm')")
        run.need("confirm is reached by Tab", "eq", True, b.js("Tab to confirm", "if (await page.evaluate(() => (document.activeElement.dataset || {}).act === 'confirm')) return true; return K.tabTo('e.dataset.act === a', 'confirm')"))
        b.js("press", "await page.keyboard.press('Enter')")
        wait(lambda: not w.pids(), 10, "Stop and its question, by keyboard, stop the server")
        time.sleep(1.5)  # a button whose meaning has just flipped takes no press for a moment
        key("start")
        wait(lambda: w.state()["server"]["phase"] == "running", 10, "Start by keyboard")
        key("load", "alpha", "Space")
        w.wait_status("alpha", "loaded")
        key("settings-open", "alpha")
        b.js("the panel is there", "await page.waitForFunction(() => [...document.querySelectorAll('[data-field=ctx]')].some(e => window.__gym.seen(e)), null, {timeout: 8000}); await page.waitForTimeout(400)")
        run.need("the context input is reached by Tab", "eq", True, b.js("Tab to context", "return K.tabTo(\"e.tagName === 'INPUT' && (e.dataset.field === 'ctx' || /context|ctx/i.test(window.__gym.label(e)))\", null)"))
        b.js("type", "await page.keyboard.press('Control+A'); await page.keyboard.type('1280')")
        tab_to("save", "e.dataset.act === 'settings-save'", None, "settings-save")
        run.need("the typed context stands in its field", "eq", "1280", b.js("field", "return page.evaluate(() => [...document.querySelectorAll('[data-field=ctx]')].filter(e => window.__gym.seen(e)).map(e => e.value.replace(/\\D/g, ''))[0])"))
        b.js("press", "await page.keyboard.press('Enter')")
        wait(lambda: 1280 in w.slots("alpha"), 12, "a context typed by keyboard reaches the server")


STORED = """
    await K.unplant();
    await page.route('**/api/history*', r => { const q = new URL(r.request().url()).searchParams;
      if (!q.get('metric')) return r.fulfill({json: {ok: true, now: Date.now() / 1000, seconds: 900, models: {}}});
      const to = +q.get('to') || Date.now() / 1000, from = +q.get('from') || to - 86400, step = (to - from) / 40;
      const points = [...Array(41).keys()].map(i => ({t: from + i * step, v: arg && i >= 15 && i <= 25 ? null : 50 + 30 * ((i * 7) % 5) / 4 + i / 2}));
      return r.fulfill({json: {ok: true, from, to, bucket_s: step, series: [{name: 'alpha', model: 'alpha', unit: 'tok/s', points}]}}); });
    await K.go('overview'); await page.reload(); await page.waitForTimeout(600); await K.go('performance'); await page.waitForTimeout(500);
    if (!await K.choose('range', '24|1 day')) throw new Error('no visible data-field="range" with a choice of 24 hours');
    await page.waitForTimeout(1500); return page.evaluate(() => window.__gym.lines(0.42, 0.58))"""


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
        lines = b.js("stored charts with a gap", STORED, True)
        run.need("charts drawn as SVG lines in #performance over 24 hours", "ge", 1, len(lines))
        run.check("points of a curve inside the gap", "eq", 0, sum(x["inside"] for x in lines))
        whole = b.js("stored charts without a gap", STORED, False)
        run.need("the same charts without a gap", "ge", 1, len(whole))
        crossing = sum(x["inside"] for x in whole)
        run.need("the detector sees a curve that does cross", "ge", 1, crossing)
        run.control("a-line-over-the-gap", "eq", 0, crossing)


def tab_open(b):
    """The view whose tab is marked as the current one, by either ARIA way."""
    return b.js("current tab", "return page.evaluate(() => [...new Set([...document.querySelectorAll('[data-tab]')].filter(e => window.__gym.seen(e) && ((e.getAttribute('aria-current') || 'false') !== 'false' || e.getAttribute('aria-selected') === 'true')).map(e => e.dataset.tab))])")


def num(v):
    """A number as a page may write it: 1234, 1,234, 1 234."""
    return re.sub(r"(?<=\d)(?=(\d{3})+$)", lambda _: "[,.\\s\u202f\u00a0]?", str(v))


PARTS = """return page.evaluate(want => { const clean = t => (t || '').replace(/(\\d)[,.\\s\\u202f\\u00a0](?=\\d{3}\\b)/g, '$1');
    const has = t => { const n = (clean(t).match(/\\d+/g) || []); return want.every(w => n.includes(String(w))); };
    const out = [];
    for (const e of document.querySelectorAll('[aria-label],svg')) { if (!window.__gym.seen(e)) continue; const lab = e.getAttribute('aria-label') || (e.querySelector('title') || {}).textContent; if (!has(lab)) continue;
      const w = e.getBoundingClientRect(); out.push({label: lab, parts: [...e.querySelectorAll('*')].map(x => x.getBoundingClientRect()).filter(r => r.width > 0 && r.height > 2).map(r => Math.round(1000 * r.width / w.width) / 10)}); }
    return out; }, arg)"""

SPANS = """return page.evaluate(like => { const re = new RegExp(like, 'i'), out = [];
    for (const e of document.querySelectorAll('[aria-label],svg,[data-slot]')) { const lab = e.getAttribute('aria-label') || (e.querySelector('title') || {}).textContent || ''; if (!window.__gym.seen(e) || !re.test(lab)) continue;
      const b = e.getBoundingClientRect(); for (const x of e.querySelectorAll('*')) { const r = x.getBoundingClientRect(); if (r.width > 0 && r.height > 1) out.push([Math.round(1000 * (r.left - b.left) / b.width) / 10, Math.round(1000 * r.width / b.width) / 10]); } }
    return out; }, arg)"""


def slot(i, n_ctx, cached=0, fresh=0, out=0, phase="idle", tps=0.0, **params):
    busy = phase != "idle"
    return {"id": i, "busy": busy, "task": 70 + i if busy else None, "n_ctx": n_ctx, "ctx_used": cached + fresh + out, "decoded": out, "remaining": 100 if busy else None, "tps": tps,
            "activity": {"writing": "generating"}.get(phase, phase), "prompt_total": cached + fresh, "prompt_done": cached + fresh, "prompt_progress": 0.5 if phase == "reading" else None, "phase": phase, "cached": cached,
            "params": dict({"temperature": 0.7, "top_k": 40, "top_p": 0.9, "min_p": 0.05, "repeat_penalty": 1.1, "n_predict": 512}, **params) if busy else None}


def draw():
    """The figures planted in this run. They are drawn anew each time, so that nobody can know them before it."""
    r = random.SystemRandom()
    tenth = lambda a, b: r.randrange(a, b) + r.randrange(1, 10) / 10  # noqa: E731
    reads = [tenth(1, 3), tenth(4, 8), tenth(11, 30)]
    parts = r.sample(range(300, 1300, 37), 3)
    used, total = r.randrange(21, 89) * 1024 / 10, r.choice((10240, 12288, 16384))
    ago = sorted(r.sample(range(100, 860, 60), 3), reverse=True)  # reading starts, writing starts, writing ends
    # A width that nothing in the bar has: no part, no group of parts, not the free rest, nor a group with it.
    groups = [sum(p for i, p in enumerate(parts) if k >> i & 1) for k in range(8)]
    other = next((x for x in range(300, 3900, 10) if all(abs(x - g) > 80 and abs(x - (4096 - g)) > 80 for g in groups)), None)
    if other is None:
        return draw()
    f = {"tps": tenth(31, 120), "reads": reads, "deferred": r.randrange(5, 10), "wait": tenth(3, 9), "longest": tenth(31, 60), "used": used, "total": float(total), "util": r.randrange(21, 96), "temp": r.randrange(41, 83),
            "parts": parts, "reading": r.randrange(1500, 3500, 7), "other": other, "temperature": r.randrange(11, 99) / 100, "task": r.randrange(3000, 9000), "ago": ago, "queue": sorted(r.sample(range(80, 880, 70), 2), reverse=True)}
    # No figure may stand on the page for another reason: a page that lacks it would pass by chance.
    tenths = [f["tps"], f["wait"], f["longest"], used / 1024, (total - used) / 1024, total / 1024, 191.2, 55.5, 2.0] + reads + [x + 2 for x in reads]
    percents = [f["util"], 100 * used / total, 100 - 100 * used / total] + [100 * x / 4096 for x in (sum(parts), f["reading"], 3311)]
    apart = lambda xs, d: all(abs(a - c) > d for i, a in enumerate(xs) for c in xs[:i])  # noqa: E731
    return f if apart(tenths, 0.11) and all(abs(f["util"] - x) > 1.01 for x in percents[1:]) else draw()


def planted(w, f):
    """The program's own State with the drawn figures in it."""
    s = json.loads(json.dumps(w.state()))
    a = next(x for x in s["models"] if x["id"] == "alpha")
    a["stats"].update(slots=[slot(0, 4096, *f["parts"], "writing", f["tps"], temperature=f["temperature"]), slot(1, 4096, 0, f["reading"], 0, "reading", temperature=f["temperature"])], slots_ok=True, busy=2,
                      tps_live=f["tps"], tps_avg=191.2, deferred=f["deferred"], ctx_peak=3311, waits={"count": 4, "longest": f["longest"], "now": f["wait"]}, drafted=0, draft_accepted=0)
    a.update(activity="generating", status="loaded")
    for x in s["models"]:
        if x["id"] != "alpha" and x["stats"]:
            x["stats"]["tps_avg"] = 55.5
    base = next(iter(s["calls"]))
    s["calls"] = [dict(base, id=900 + i, model="alpha", prompt_s=p, total_s=p + 2.0, gen_s=2.0, task=60 + i) for i, p in enumerate(f["reads"])]
    s["gpu"] = [{"name": "NVIDIA GeForce Fake 9000", "used_mib": f["used"], "total_mib": f["total"], "util": float(f["util"]), "temp": float(f["temp"]), "bandwidth_gbs": 900.0}]
    s["events"] = [["11:22:33", "Planted event about beta"], ["11:22:44", "Second planted event"]]
    s["log"] = ["srv  load_model: loading model planted-one", "slot launch_slot_: id 0 | task %d | processing task" % f["task"], "ggml: failed to allocate buffer planted", "main: hello from the planted log"]
    return s


def design(run):
    gpu = {"gpus": [{"name": "Fake", "used_mib": 1000.0, "total_mib": 10240.0, "util": 1.0, "temp": 40.0, "bandwidth_gbs": 900.0}], "memory": {}}
    mids = ("alpha", "beta", "gamma-vl", "delta-vl")
    w = run.world("design", models=mids, ini={"gamma-vl": ["mmproj = /nowhere/a.gguf"], "delta-vl": ["mmproj = /nowhere/b.gguf"]}, star="n-gpu-layers = 99\nc = 4096\nparallel = 1\ncache-ram = 64", gpu=gpu, sizes={"alpha": 300 * MIB}, start=False)
    w.cfg["fit_exe"] = os.path.join(w.dir, "llama-fit-params")
    shutil.copy2(w.bins.fake, w.cfg["fit_exe"])
    w.save_cfg()
    w.start_dash()
    w.up("alpha", "gamma-vl")
    w.gen("alpha", words("seed", 30), 20)
    wait(lambda: w.state()["calls"], 5, "a call to plant from")
    b = Browser(w)
    with run.unit("G6-TABS"):
        for v in VIEWS:
            b.js("tab " + v, "const h = (await page.$$(`[data-tab=\"${arg}\"]`)); for (const e of h) if (await e.evaluate(x => window.__gym.seen(x))) { await e.click(); await page.waitForTimeout(250); return; } throw new Error('no visible data-tab=' + arg)", v)
            soon(run, "the tab %s opens its view, and the address says so" % v, [[v], "#" + v], lambda: [tab_open(b), b.js("address", "return page.evaluate(() => location.hash)")])
        for old, new in (("now", "overview"), ("calls", "performance"), ("history", "performance")):
            b.js("old address", "await page.evaluate(h => { location.hash = '#' + h; }, arg); await page.waitForTimeout(400)", old)
            soon(run, "#%s opens %s" % (old, new), [new], lambda: tab_open(b))
        b.view("overview")
        soon(run, "a running server offers Stop and not Start", [False, True], lambda: [b.js("start", "return K.shown('start')"), b.js("stop", "return K.shown('stop')")])
    with run.unit("G6-FIND"):
        b.view("models")
        rows = lambda: sorted(b.js("models shown", "return page.evaluate(() => [...new Set([...document.querySelectorAll('[data-act=settings-open]')].filter(e => window.__gym.seen(e) && e.dataset.id !== '*').map(e => e.dataset.id))])"))  # noqa: E731

        def pick(f):
            b.js("filter " + f, "const e = await page.$(`[data-filter=\"${arg}\"]`); await e.click(); await page.waitForTimeout(300)", f)
        soon(run, "all models", sorted(mids), rows)
        for f, want in (("loaded", ["alpha", "gamma-vl"]), ("vision", ["delta-vl", "gamma-vl"]), ("all", sorted(mids))):
            pick(f)
            soon(run, "filter " + f, sorted(want), rows)
        b.field("model-search", "find|search", "ta")
        b.js("wait", "await page.waitForTimeout(400)")
        soon(run, "search 'ta'", ["beta", "delta-vl"], rows)
        pick("vision")
        soon(run, "search and filter together", ["delta-vl"], rows)
        run.check("pressing a button does not lose the typed text", "eq", "ta", b.js("typed", "return page.evaluate(() => document.querySelector('[data-field=model-search]').value)"))
        pick("all")
        b.field("model-search", "find|search", "ALPHA")
        b.js("wait", "await page.waitForTimeout(400)")
        soon(run, "search in capitals", ["alpha"], rows)
        b.field("model-search", "find|search", "")
    with run.unit("G6-FIT-PANEL"):
        before = w.read("models.ini")
        # alpha needs 300 (file) + 100 + context x slots / 32 MiB, and does not stand in its own way. The card has 10240.
        r = random.SystemRandom()
        other = r.randrange(800, 1000, 10)  # other programs
        beside = 4208 - other - r.randrange(130, 470, 10)  # gamma-vl, which is loaded too
        gpu["gpus"][0]["used_mib"] = float(other + beside + 528)
        gpu["memory"] = {str(w.model(i)["port"]): [float(mib), 0.0] for i, mib in (("alpha", 528), ("gamma-vl", beside))}
        w.set_gpu(gpu)
        wait(lambda: w.model("gamma-vl")["vram_dedicated_mib"] == beside, 8, "the models' own card memory is read")
        run.note("fit panel: others %d MiB, gamma-vl %d MiB" % (other, beside))
        b.click("settings-open", "alpha")
        gb = r"\D{0,12}?(\d+[.,]\d)\s*GB"
        cases = (("fits beside what is loaded", 4096, 1, r"Fits, with" + gb + " to spare", lambda need: 10240 - other - beside - need),
                 ("fits, but only just", 90112, 2, r"Fits, but only just" + gb + " to spare", lambda need: 10240 - other - beside - need),
                 ("fits alone, not beside gamma-vl", 131072, 2, r"Fits by itself, but not beside gamma-vl, which is loaded now" + gb + " short", lambda need: need - (10240 - other - beside)),
                 ("does not fit at all", 131072, 4, r"Does not fit" + gb + " short, even with nothing else loaded", lambda need: need - (10240 - other)),
                 ("fits again with less", 8192, 2, r"Fits, with" + gb + " to spare", lambda need: 10240 - other - beside - need))
        for what, ctx, slots, pat, left in cases:
            b.field("ctx", "context|ctx", ctx)
            b.field("slots", "slot|parallel", slots)
            need = 400 + ctx * slots / 32
            says = lambda: [m for m in re.finditer(r"(?:Fits|Does not fit)[^\n]*?GB[^.\n]*", re.sub(r"[ \u00a0\u202f\n]+", " ", b.text()))]  # noqa: E731
            want, seen = left(need) / 1024, []

            def told(pat=pat, want=want, seen=seen):
                m = re.search(pat, re.sub(r"\s+", " ", b.text()), re.I)
                if m:
                    seen[:] = [float(m.group(1).replace(",", "."))]
                return bool(m) and abs(seen[0] - want) <= 0.11
            with contextlib.suppress(Miss):
                wait(told, 8, "the sentence with the right figure", every=0.3)
            title = "%s: context %d, %d slots, needs %d MiB: " % (what, ctx, slots, need)
            if seen:
                run.check(title + "GB in the sentence", "near", [round(want, 3), 0.11], seen[0])
            else:
                run.check(title + "the sentence of docs/DESIGN.md with about %.1f GB" % want, "eq", True, "the panel says: " + (" | ".join(x.group(0) for x in says())[:300] or "no sentence with GB that begins with Fits or Does not fit"))
        run.check("nothing is saved by looking", "eq", [before, [4096]], [w.read("models.ini"), w.slots("alpha")])
        b.click("settings-reset")
        b.js("wait", "await page.waitForTimeout(400)")
        run.check("settings-reset brings the saved context back", "eq", "4096", b.js("ctx", "return page.evaluate(() => [...document.querySelectorAll('[data-field=ctx]')].find(e => window.__gym.seen(e)).value.replace(/\\D/g, ''))"))
    f = draw()
    s = planted(w, f)
    run.note("figures drawn for this run: %s" % json.dumps(f))
    one = lambda v: r"(?<![\d.,])" + ("%.1f" % v).replace(".", "[.,]") + r"(?![\d])"  # noqa: E731
    with run.unit("G6-HEADLINES"):
        b.view("overview")
        b.js("plant a state", "await K.plant(arg)", s)
        t = b.text()
        for what, pat in (("writing speed now, %s" % f["tps"], one(f["tps"])), ("prompt reading time, the middle of %s s" % f["reads"], one(f["reads"][1])), ("the longest, %s s" % f["reads"][2], one(f["reads"][2])),
                          ("%d requests wait for a slot" % f["deferred"], r"\b%d\b\s*(requests?|waiting)" % f["deferred"]), ("how long they have waited, %s s" % f["wait"], one(f["wait"])),
                          ("card memory in use, %d MiB" % f["used"], one(f["used"] / 1024) + "|" + num(round(f["used"]))), ("of %d MiB" % f["total"], one(f["total"] / 1024) + "|" + num(int(f["total"]))),
                          ("card load %d %%" % f["util"], r"\b%d(\.0)?\s*%%" % f["util"]), ("card heat %d" % f["temp"], r"\b%d(\.0)?\s*°" % f["temp"])):
            run.check("Overview shows " + what, "eq", True, bool(re.search(pat, t, re.I)) or "not in: " + re.sub(r"\s+", " ", t)[:900])
    with run.unit("G6-CONTEXT-BAR"):
        got = b.js("context bars", PARTS, f["parts"] + [4096 - sum(f["parts"])])
        run.need("a bar whose label has the four parts: %d reused, %d new, %d written, %d free of 4096" % (*f["parts"], 4096 - sum(f["parts"])), "ge", 1, len(got))
        near = lambda x: min(((abs(p - x), p) for g in got for p in g["parts"]), default=(100, None))[1]  # noqa: E731
        for part, n in zip(("reused", "new prompt", "written"), f["parts"]):
            run.check("%s: width in percent of the bar" % part, "near", [100 * n / 4096, 0.8], near(100 * n / 4096))
        run.control("another-sum", "near", [100 * f["other"] / 4096, 0.8], near(100 * f["other"] / 4096))
        run.need("the reading slot's bar: %d new, %d free" % (f["reading"], 4096 - f["reading"]), "ge", 1, len(b.js("context bars", PARTS, [f["reading"], 4096 - f["reading"]])))
        t = b.text()
        run.check("a slot that reads its prompt says so", "eq", True, bool(re.search(r"reading", t, re.I)))
        run.check("and shows no speed of 0", "eq", [], re.findall(r"(?<![\d.,])0(?:[.,]0+)?\s*tok(?:en)?s?\s*/\s*s", t))
        b.unfold()
        b.shows(r"temperature\D{0,4}" + ("%.2f" % f["temperature"]).rstrip("0").replace(".", "[.,]"))
    with run.unit("G6-LOG"):
        b.view("log")
        seen = lambda: [i for i, x in enumerate(s["log"]) if x.split()[-1] in b.text() and re.sub(r"\s+", " ", x)[-24:] in re.sub(r"\s+", " ", b.text())]  # noqa: E731
        soon(run, "all four lines at first", [0, 1, 2, 3], seen)
        for x in s["events"]:
            run.check("what the dashboard did: %s" % x[1], "eq", True, x[1] in b.text() and x[0] in b.text())

        def logf(kind):
            b.js("log filter " + kind, "const e = await page.$(`[data-logf=\"${arg}\"]`); await e.click(); await page.waitForTimeout(400)", kind)
        for kind, want in (("bad", [2]), ("load", [0]), ("req", [1]), ("all", [0, 1, 2, 3])):
            logf(kind)
            soon(run, "filter %s shows the lines" % kind, want, seen)
        b.field("log-search", "find|search", str(f["task"]))
        b.js("wait", "await page.waitForTimeout(400)")
        soon(run, "search for a task number", [1], seen)
        b.field("log-search", "find|search", "")
        s["log"] = ["planted line %d" % i for i in range(118)]
        grow = lambda n: b.js("more lines", """
            K.planted = arg; await page.waitForTimeout(4500);
            const newest = arg.log[arg.log.length - 1]; for (let i = 0; i < 40 && !(await page.evaluate(() => document.body.textContent)).includes(newest); i++) await page.waitForTimeout(250);
            await page.waitForTimeout(300);
            return page.evaluate(() => { const last = [...document.querySelectorAll('*')].filter(e => e.scrollHeight > e.clientHeight + 40 && e.clientHeight > 60 && /auto|scroll/.test(getComputedStyle(e).overflowY) && /planted line/.test(e.textContent)).pop();
                return last ? Math.round(last.scrollHeight - last.scrollTop - last.clientHeight) : 'no scrolling box with the log'; })""", dict(s, log=s["log"][n:] + ["planted line %d" % (118 + i) for i in range(n)]))  # noqa: E731
        run.check("Follow is on: pixels left under the newest line", "le", 40, grow(3))
        b.click("follow")
        b.js("scroll up", "await page.evaluate(() => { const last = [...document.querySelectorAll('*')].filter(e => e.scrollHeight > e.clientHeight + 40 && e.clientHeight > 60 && /planted line/.test(e.textContent) && /auto|scroll/.test(getComputedStyle(e).overflowY)).pop(); last.scrollTop = 0; })")
        run.check("Follow is off: the view stays where it was put, pixels under it", "ge", 200, grow(6))
        b.js("the program's own state again", "await K.unplant(); await page.reload(); await page.waitForTimeout(600)")
    with run.unit("G6-TIMELINE"):
        now = time.time()
        (r0, w0, w1), (q0, q1) = f["ago"], f["queue"]
        code = lambda ago: 1 if r0 >= ago > w0 else 2 if w0 >= ago > w1 else 0  # noqa: E731
        ago = list(range(899, -1, -1))
        live = {"ok": True, "now": now, "seconds": 900, "models": {"alpha": {"t": [now - x for x in ago], "tps": [90.0 if code(x) == 2 else 0.0 for x in ago], "queued": [2 if q0 >= x > q1 else 0 for x in ago], "slots": [[code(x) for x in ago]]}}}
        b.view("performance")
        b.js("plant 15 minutes", "await K.plant(arg[0], arg[1]); await K.go('performance'); await K.choose('range', '15'); await page.waitForTimeout(1500)", [s, live])
        spans = b.js("slot 0", SPANS, r"slot\s*0\b")
        run.need("a lane whose label names slot 0", "ge", 1, len(spans))
        off = lambda left, width: round(min(max(abs(a - left), abs(c - width)) for a, c in spans), 2)  # noqa: E731
        run.check("reading, from %d to %d s ago: off by percent of the lane" % (r0, w0), "le", 1.5, off((900 - r0) / 9, (r0 - w0) / 9))
        run.check("writing, from %d to %d s ago: off by percent of the lane" % (w0, w1), "le", 1.5, off((900 - w0) / 9, (w0 - w1) / 9))
        waits = b.js("waiting", SPANS, r"wait")
        run.check("the wait from %d to %d s ago: off by percent of the lane" % (q0, q1), "le", 1.5, min([round(max(abs(a - (900 - q0) / 9), abs(c - (q0 - q1) / 9)), 2) for a, c in waits] or [100]))
        b.js("the program's own state again", "await K.unplant(); await page.reload(); await page.waitForTimeout(600)")


def live_data(run):
    pr = {"p": toml_project({"main": ([m("alpha", 2048)], {})}, allow_unattended=True)}
    w = run.world("live", projects=pr, build="b13681", star="c = 2048\nparallel = 1\ncache-ram = 64", fake={"prompt_tps": 400, "gen_tps": 50})
    w.up("alpha")
    st = lambda: w.model("alpha")["stats"]  # noqa: E731
    with run.unit("G6-LIVE"):
        h = w.fetch("/api/history")
        run.check("seconds, and one entry for the loaded model alone", "eq", [900, ["alpha"]], [h["seconds"], sorted(h["models"])])
        log, stop = [], threading.Event()

        def look():
            while not stop.is_set():
                x = w.model("alpha")
                log.append((time.time(), x["stats"]))
                time.sleep(0.2)
        th = threading.Thread(target=look, daemon=True)
        th.start()
        time.sleep(2)
        t0 = time.time()
        # one slot, three calls: 3 s of prompt and 5 s of output each, so two wait in line
        gs = R.together(*[lambda i=i: (time.sleep(0.3 * i), w.gen("alpha", words("live%d" % i, 1200), 250, stream=True, temperature=0.35, top_k=17))[1] for i in range(3)])
        end = max(g.t1 for g in gs)
        time.sleep(3.5)
        stop.set()
        th.join(5)
        run.need("the three calls", "eq", [[200, 250]] * 3, [[g.status, len(g.text.split())] for g in gs])
        first = min(gs, key=lambda g: g.t1)
        busy = [s["slots"][0] for t, s in log if first.t0 + 1.5 < t < first.first - 0.2]
        run.check("phase while a prompt is read", "eq", ["reading"], sorted({x["phase"] for x in busy}))
        out = [s["slots"][0] for t, s in log if first.first + 1.5 < t < first.t1 - 0.2]
        run.check("phase while it writes", "eq", ["writing"], sorted({x["phase"] for x in out}))
        run.check("the call's own settings in the slot", "eq", [0.35, 17], [round((out[-1]["params"] or {}).get("temperature") or 0, 3), (out[-1]["params"] or {}).get("top_k")] if out else None)
        z = st()
        run.check("idle slot: phase and params", "eq", ["idle", None], [z["slots"][0]["phase"], z["slots"][0]["params"]])
        mid = [s["waits"] for t, s in log if first.t0 + 2.5 < t < first.t1 - 0.5]
        run.check("waits.now while two calls stand in line", "eq", True, bool(mid) and all(x["now"] is not None for x in mid))
        run.check("deferred at its highest", "eq", 2, max(s["deferred"] for t, s in log))
        queue_s = sorted(g.t1 for g in gs)[1] - (first.t0 + 0.3)  # from the second call's start until the third gets the slot
        run.check("waits afterwards: one queue, over", "eq", [1, None], [z["waits"]["count"], z["waits"]["now"]])
        run.check("its length in seconds", "near", [queue_s, 2.5], z["waits"]["longest"])
        run.check("most tokens in the slot: 1200 + 250, give or take one", "near", [1450, 1], z["ctx_peak"])
        h = w.fetch("/api/history")["models"]["alpha"]
        n = len(h["t"])
        run.check("one entry per reading in every list", "eq", [n, n, [n]], [len(h["tps"]), len(h["queued"]), [len(x) for x in h["slots"]]])
        run.check("times go up", "eq", True, all(a < c for a, c in zip(h["t"], h["t"][1:])))
        at = lambda a, c: [h["slots"][0][i] for i, t in enumerate(h["t"]) if a < t < c]  # noqa: E731
        run.check("slot codes: reading 1, writing 2, idle 0", "eq", [[1], [2], [0]], [sorted(set(at(first.t0 + 1.8, first.first - 0.2))), sorted(set(at(first.first + 1.8, first.t1 - 0.2))), sorted(set(at(end + 1.8, end + 9)))])
        run.check("queued at its highest", "eq", 2, max(h["queued"]))
        run.check("speed in the history while writing, for 50 tok/s", "near", [50, 20], sorted(v for v, t in zip(h["tps"], h["t"]) if first.first + 2 < t < first.t1 - 0.2)[0])
        w.set_fake(prompt_tps=20000, gen_tps=400)
        again = w.gen("alpha", words("live0", 1200) if first is gs[0] else words("rep", 50), 5)
        rep = w.gen("alpha", words("rep2", 60), 5), w.gen("alpha", words("rep2", 60), 5)
        c = wait(lambda: next((c for c in w.calls("n=9") if c["task"] == rep[1].task), None), 5, "a repeated call has a row")
        run.check("cached_tokens of a repeated prompt of 60", "eq", [200, 59, 59], [again.status, c["cached_tokens"], c["reused_tokens"]])
        g = w.gen("alpha", words("gone", 20), 400, stream=True, cut=4)
        c = wait(lambda: next((c for c in w.calls("n=9") if c["task"] == g.task), None), 5, "a call whose client left has a row")
        run.check("cached_tokens is null just when the tokens are not known", "eq", c["tokens_known"] is False, c["cached_tokens"] is None)
        ev = w.state()["events"]
        run.check("events are [time, text], 60 at most", "eq", True, 1 <= len(ev) <= 60 and all(len(e) == 2 and re.fullmatch(r"\d\d:\d\d:\d\d", e[0]) and e[1] for e in ev))
        run.check("an event tells of the server's start", "eq", True, any("start" in e[1].lower() for e in ev) or ev[-5:])
        w.ok("/api/models/settings", {"model": "beta", "ctx": 1536, "slots": 1})
        wait(lambda: any("beta" in e[1] for e in w.state()["events"]), 3, "an event tells of the change of beta's settings")
    b = Browser(w)
    with run.unit("G6-ADVICE"):
        b.view("overview")
        b.shows(r"waiting for a (free )?slot|waited", 8)
        run.check("the notice names the model", "eq", True, "alpha" in b.text())
        b.click("advice-open")
        got = lambda: b.js("settings open", "return page.evaluate(() => { const e = [...document.querySelectorAll('[data-field=ctx]')].find(e => window.__gym.seen(e)); return e ? e.value.replace(/\\D/g, '') : null; })")
        soon(run, "its button opens that model's settings: view, context", [["models"], "2048"], lambda: [tab_open(b), got()])
        b.view("overview")
        b.click("advice-hide")
        b.js("wait", "await page.waitForTimeout(1500)")
        soon(run, "hidden after it is dismissed", False, lambda: b.js("still there", "return K.shown('advice-open')"))
    with run.unit("G6-TILES"):
        w.set_fake(draft_accept=0.6)
        base = words("tile", 700)
        for i in range(5):
            w.gen("alpha", base + " " + words("t%d" % i, 20), 60)
        led = w.ledger()
        wait(lambda: len(w.calls()) >= len(led), 6, "every call has a row")
        rows = [c for c in w.calls() if c["cached_tokens"] is not None and c["model"] == "alpha"]
        new, old = sum(c["prompt_tokens"] for c in rows), sum(c["cached_tokens"] for c in rows)
        ok = [c for c in rows if c["status"] != "rejected"]
        run.check("the rows behind the tile agree with the ledger", "eq", sum(r["reused"] for r in led if r["task"] in {c["task"] for c in ok}), old)
        d, a = sum(r["draft"] or 0 for r in led), sum(r["draft_accepted"] or 0 for r in led)
        wait(lambda: st()["drafted"] == d, 6, "Stats.drafted is the ledger's %d" % d)
        run.check("Stats.draft_accepted", "eq", a, st()["draft_accepted"])
        b.view("performance")
        b.js("wait", "await page.waitForTimeout(2500)")
        t = b.text()
        for what, pat in (("reuse, %d %% of prompt tokens" % round(100 * old / (new + old)), r"\b%d\s*%%" % round(100 * old / (new + old))), ("most context used, %d" % st()["ctx_peak"], r"\b" + num(st()["ctx_peak"]) + r"\b"),
                          ("drafts accepted, %d %%" % round(100 * a / d), r"\b%d\s*%%" % round(100 * a / d)), ("a prompt reading time", r"reading time")):
            run.check("a tile shows " + what, "eq", True, bool(re.search(pat, t, re.I)) or "not in: " + re.sub(r"\s+", " ", t)[:1200])


def drive(run):
    u = lambda s: ["G6-" + x for x in s.split()]  # noqa: E731
    probe = subprocess.run(["node", "-e", "require('playwright')"], capture_output=True, text=True) if shutil.which("node") else None
    if probe is None or probe.returncode:
        def none(run):
            for x in u("POLICY SERVER SETTINGS PROFILES LEASES COMPARE SPEED-LIMIT TOOLS NOT-KNOWN PHONE CONTRAST FOCUS KEYBOARD HISTORY GAPS TABS FIND FIT-PANEL HEADLINES CONTEXT-BAR LOG TIMELINE LIVE ADVICE TILES DOUBLE-CLICK SLIDE CHOICE"):
                run.blocked(x, "this machine has no Node with Playwright")
        return [(none, u("SERVER"))]
    return [(buttons, u("POLICY SERVER SETTINGS PROFILES LEASES")), (careful, u("DOUBLE-CLICK SLIDE CHOICE")), (tools, u("COMPARE SPEED-LIMIT TOOLS")), (looks, u("NOT-KNOWN PHONE CONTRAST FOCUS KEYBOARD")), (charts, u("HISTORY GAPS")),
            (design, u("TABS FIND FIT-PANEL HEADLINES CONTEXT-BAR LOG TIMELINE")), (live_data, u("LIVE ADVICE TILES"))]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


def selftest():
    return R.selftest(LANE, drive, [("dead_button", "G6-LEASES"), ("low_contrast", "G6-CONTRAST"), ("wide", "G6-PHONE"), ("no_focus", "G6-FOCUS"), ("line_over_gap", "G6-GAPS"), ("gap_zero", "G6-HISTORY"), ("wrong_bar", "G6-CONTEXT-BAR"), ("double_click", "G6-DOUBLE-CLICK"), ("choice_moves", "G6-CHOICE"), ("slippery", "G6-SLIDE"), ("deaf_search", "G6-FIND"), ("always_fits", "G6-FIT-PANEL"), ("log_all", "G6-LOG"), ("kpi_zero", "G6-HEADLINES"), ("flat_timeline", "G6-LIVE")])


if __name__ == "__main__":
    sys.exit(selftest())
