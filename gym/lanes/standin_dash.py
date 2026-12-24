"""A Python stand-in for llama-dash, for the lanes' selftests only: enough of docs/API.md to drive every lane without
Rust. Nothing here is graded, and it is no reference: it may cheat (it reads the fake server's ledger instead of the
log). Planted bugs (STANDIN_BUG) break one rule each, to prove a lane notices."""
import configparser
import contextlib
import html
import http.client
import json
import math
import os
import re
import signal
import socket
import sqlite3
import statistics
import subprocess
import sys
import threading
import time
import tomllib
import urllib.parse

from standin_fake import BUGS, H, Server

OVER = ("released", "expired", "failed", "refused")


def slowly(f, *a):
    """The planted bug slow_history: a quarter more time, and at least 4 ms."""
    t0 = time.time()
    r = f(*a)
    time.sleep(max(0.004, (time.time() - t0) / 4))
    return r


class Cancelled(Exception):
    pass


def http_json(method, url, body=None, timeout=2.0):
    u = urllib.parse.urlsplit(url)
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=timeout)
    try:
        c.request(method, u.path + ("?" + u.query if u.query else ""), None if body is None else json.dumps(body), {"Content-Type": "application/json"})
        r = c.getresponse()
        b = r.read()
        try:
            return r.status, json.loads(b)
        except ValueError:
            return r.status, b.decode("utf-8", "replace")
    except (OSError, http.client.HTTPException):
        return 0, None
    finally:
        c.close()


def listeners():
    """{port: pid} of listening sockets on this machine."""
    ino = {}
    for f in ("/proc/net/tcp", "/proc/net/tcp6"):
        with contextlib.suppress(OSError), open(f) as fh:
            for ln in list(fh)[1:]:
                p = ln.split()
                if p[3] == "0A":
                    ino[p[9]] = int(p[1].rsplit(":", 1)[1], 16)
    out = {}
    for d in os.listdir("/proc"):
        if d.isdigit():
            with contextlib.suppress(OSError):
                for fd in os.listdir("/proc/%s/fd" % d):
                    with contextlib.suppress(OSError):
                        m = re.match(r"socket:\[(\d+)\]", os.readlink("/proc/%s/fd/%s" % (d, fd)))
                        if m and m.group(1) in ino:
                            out.setdefault(ino[m.group(1)], int(d))
    return out


def is_llama(pid):
    try:
        with open("/proc/%d/cmdline" % pid, "rb") as fh:
            cmd = fh.read()
        with open("/proc/%d/stat" % pid) as fh:
            return b"llama-server" in cmd and fh.read().rsplit(")", 1)[1].split()[0] != "Z"
    except (OSError, TypeError):
        return False


def kill(pid):
    for s in (signal.SIGKILL, signal.SIGCONT):
        with contextlib.suppress(OSError, TypeError):
            os.kill(pid, s)


def port_open(p):
    with socket.socket() as s:
        s.settimeout(0.3)
        return s.connect_ex(("127.0.0.1", p)) == 0


def median(v):
    return statistics.median(v) if v else None


def pct(v, q):
    v = sorted(v)
    return v[min(len(v) - 1, int(math.ceil(q * len(v))) - 1)] if v else None


class Dash:
    def __init__(self, d):
        self.dir, self.logs = d, os.path.join(d, "logs")
        os.makedirs(os.path.join(self.logs, "runs"), exist_ok=True)
        os.makedirs(os.path.join(d, "projects"), exist_ok=True)
        self.cfg = {"watch_ports": [], "watch_names": {}, "engines": {}, "fit_margin_mib": 600, "log_max_mb": 50}
        with open(self.p("config.json")) as fh:
            self.cfg.update(json.load(fh))
        self.base = "http://127.0.0.1:%d" % self.cfg["router_port"]
        self.mu, self.act, self.epoch = threading.RLock(), threading.RLock(), 0
        self.phase, self.pid, self.message, self.step, self.restarts, self.started_at, self.kids = "stopped", None, "", "", 0, None, []
        self.engine, self.active, self.applying, self.check, self.tests = "default", None, None, None, {}
        self.models, self.notices, self.snap, self.beat = [], [], None, threading.Condition()
        self.local_failed, self.dead, self.prev, self.gw, self.watch_up = set(), {}, {}, {}, None
        self.leases, self.runs, self.bench, self.bench_stop = [], [], None, False
        self.applying_project = None
        self.samples, self.boot, self.events, self.live, self.queues = [], time.time(), [], {}, {}
        self.db = sqlite3.connect(self.p("dash.db"), check_same_thread=False)
        self.db.execute("create table if not exists calls(id integer primary key, ts real, model text, body text)")
        self.db.execute("create table if not exists kv(k text primary key, v text)")
        # a series as the real program keeps it: a key of two parts and no rowid, for G10's month of history
        self.db.execute("create table if not exists series(ms integer not null, model integer not null, v real not null, primary key(ms, model)) without rowid")
        self.calls = sorted((dict(json.loads(b), ts=ts) for ts, b in self.db.execute("select ts, body from calls")), key=lambda c: c["ts"])
        self.seen = 0 if "repeat_rows" in BUGS else len(self.calls)
        kv = dict(self.db.execute("select k, v from kv"))
        saved = json.loads(kv.get("live", "null"))
        st, props = http_json("GET", self.base + "/props")
        pid = listeners().get(self.cfg["router_port"]) if st == 200 and (props.get("role") == "router" or "adopts_any" in BUGS) else None
        if pid and is_llama(pid):
            self.phase, self.pid = "running", pid
        if saved:
            self.runs = saved["runs"]
            if self.pid and self.pid == saved["pid"]:
                self.leases, self.active, self.engine, self.tests, self.restarts = saved["leases"], saved["active"], saved["engine"], saved["tests"], saved["restarts"]
            for r in self.runs:
                if r["status"] == "active" and not any(x["run_id"] == r["id"] and x["status"] == "active" for x in self.leases):
                    r.update(status="abandoned", ended=time.time())
        self.awake(self.holder() is not None and not self.holder()["implicit"])

    def p(self, *a):
        return os.path.join(self.dir, *a)

    def save(self):
        with self.mu:
            self.db.execute("insert or replace into kv values('live', ?)", (json.dumps({"pid": self.pid, "leases": self.leases, "active": self.active, "engine": self.engine,
                                                                                      "runs": self.runs, "tests": self.tests, "restarts": self.restarts}),))
            self.db.commit()

    # ---- settings files
    def ini(self):
        cp = configparser.ConfigParser(interpolation=None, strict=False)
        cp.optionxform = str
        with open(self.p("models.ini")) as fh:
            cp.read_string("[__top__]\n" + fh.read())
        return cp

    def ini_of(self, cp, s):
        def get(*ks):
            return next((cp.get(x, k) for x in (s, "*") if cp.has_section(x) for k in ks if cp.has_option(x, k)), None)
        c, n = get("c", "ctx-size"), get("parallel", "np")
        c, n = int(c) if c else None, int(n) if n else 0
        return (c // n, n) if n > 0 and c else (c, None)

    def projects(self):
        out = []
        for f in sorted(os.listdir(self.p("projects"))):
            if f.endswith(".toml"):
                pr = {"id": f[:-5], "name": f[:-5], "engine": None, "auto_restart": False, "allow_unattended": False, "blocked_by": [], "profiles": [], "error": None, "warnings": []}
                try:
                    with open(self.p("projects", f), "rb") as fh:
                        d = tomllib.load(fh)
                    pr.update({k: d[k] for k in ("name", "engine", "auto_restart", "allow_unattended", "blocked_by") if k in d})
                    pr["profiles"] = [self.profile(n, v) for n, v in (d.get("profile") or {}).items()]
                    pr["warnings"] = [] if "silent_keys" in BUGS else self.unknown_keys(self.p("projects", f), d)
                except Exception as e:  # noqa: BLE001
                    pr["error"] = "%s" % e
                out.append(pr)
        with contextlib.suppress(OSError, ValueError), open(self.p("profiles.json")) as fh:
            d = json.load(fh)
            if d:
                out.append({"id": "default", "name": "default", "engine": None, "auto_restart": False, "allow_unattended": True, "blocked_by": [], "error": None, "warnings": [],
                            "profiles": [dict(self.profile(n, v), refuse=bool(v.get("refuse_if_shiro_running"))) for n, v in d.items()]})
        return out

    def unknown_keys(self, path, d):
        bad = [k for k in d if k not in ("name", "engine", "auto_restart", "allow_unattended", "blocked_by", "profile")]
        for v in (d.get("profile") or {}).values():
            bad += [k for k in v if k not in ("description", "load_timeout_s", "flags", "models", "models_max")]
            bad += [k for m in v.get("models") or [] for k in m if k not in ("id", "role", "ctx", "slots", "flags", "min_tps")]
        with open(path) as fh:
            lines = fh.read().splitlines()
        return ["Line %d: the key %s means nothing here." % (next((i for i, x in enumerate(lines, 1) if k + " =" in x), 0), k) for k in bad]

    def profile(self, name, v):
        s = lambda f: {k: str(x).lower() if isinstance(x, bool) else str(x) for k, x in (f or {}).items()}  # noqa: E731
        return {"name": name, "description": v.get("description", ""), "load_timeout_s": v.get("load_timeout_s", 300), "models_max": v.get("models_max"), "flags": s(v.get("flags")),
                "models": [{"id": m["id"], "role": m.get("role", ""), "ctx": m.get("ctx"), "slots": m.get("slots"), "flags": s(m.get("flags")), "min_tps": m.get("min_tps")} for m in v.get("models") or []]}

    def resolve(self, name, project=None):
        """(project, profile) or an error text."""
        if project is None and "/" in name:
            project, name = name.split("/", 1)
        hits = [(p, f) for p in self.projects() if project in (None, p["id"]) for f in p["profiles"] if f["name"] == name]
        if len(hits) > 1:
            hits = [h for h in hits if h[0]["id"] != "default"]
        if not hits:
            return "There is no profile named '%s'." % name
        if len(hits) > 1:
            return "Profile '%s' is in several projects: %s" % (name, ", ".join("%s/%s" % (p["id"], f["name"]) for p, f in hits))
        return hits[0]

    def wanted_error(self, prof):
        cp = self.ini()
        if not prof["models"]:
            return "the profile lists no models"
        for m in prof["models"]:
            if not cp.has_option(m["id"], "model") if cp.has_section(m["id"]) else True:
                return "model %s is not in models.ini" % m["id"]
            if not os.path.isfile(cp.get(m["id"], "model")):
                return "the file for %s is missing" % m["id"]
        return None

    def preset(self, prof, extra=None, only=None):
        cp, over, out = self.ini(), {m["id"]: m for m in prof["models"]} if prof else {}, ["version = 1", ""]
        for s in cp.sections():
            if s == "__top__":
                continue
            it, w = dict(cp.items(s)), over.get(s)
            if s == "*" and prof:
                it.update(prof["flags"])
            if w:
                if w["ctx"]:
                    it.pop("ctx-size", None)
                    it["c"] = str(w["ctx"] * (w["slots"] or 1))
                    if not w["slots"]:
                        it.pop("parallel", None)
                if w["slots"]:
                    it["parallel"] = str(w["slots"])
                it.update(w["flags"])
            if extra and s == only:
                it.update(extra)
            out += ["[%s]" % s] + ["%s = %s" % kv for kv in it.items()] + [""]
        return "\n".join(out)

    # ---- the server
    def groups(self):
        g = self.cfg.get("watch_groups") or {"watched": {"ports": self.cfg["watch_ports"], "names": self.cfg["watch_names"]}}
        return g

    def busy_ports(self, names=None):
        lst = None
        out = []
        for g, v in self.groups().items():
            if names is None or g in names:
                for p in v["ports"]:
                    if port_open(p):
                        lst = lst or listeners()
                        if is_llama(lst.get(p)):
                            out.append(p)
        return out

    def guard(self, e):
        if e != self.epoch:
            raise Cancelled()

    def start(self, preset=None, nmax=None, engine="default"):
        with self.act:
            e = self.epoch
            port = self.cfg["router_port"]
            if self.phase == "running" and is_llama(self.pid):
                return {"ok": True, "already": True, "pid": self.pid}
            if port_open(port):
                return {"ok": False, "error": "Port %d is already in use by another program." % port}
            exe = self.cfg["server_exe"] if engine in (None, "default") or "engine_ignored" in BUGS else self.cfg["engines"].get(engine)
            if not exe or not os.path.isfile(exe):
                return {"ok": False, "error": "llama-server not found at %s" % exe}
            log = os.path.join(self.logs, "llama-server.log")
            if os.path.exists(log) and os.path.getsize(log) > self.cfg["log_max_mb"] * 1048576 and "no_rotate" not in BUGS:
                os.replace(log, log + ".old")
            cmd = [exe, "--host", "127.0.0.1", "--port", str(port), "--models-preset", preset or self.p("models.ini"), "--models-max", str(nmax or self.cfg["models_max"]), "--metrics"]
            with open(log, "ab") as fh:
                proc = subprocess.Popen(cmd, stdout=fh, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, start_new_session=True)
            threading.Thread(target=proc.wait, daemon=True).start()
            with self.mu:
                self.phase, self.pid, self.message, self.started_at, self.engine, self.active = "starting", proc.pid, "", time.time(), engine or "default", None
                self.local_failed.clear()
            end = time.time() + 45
            while time.time() < end:
                self.guard(e)
                if http_json("GET", self.base + "/props", timeout=1)[0] == 200:
                    self.phase = "running"
                    self.save()
                    return {"ok": True, "already": False, "pid": proc.pid}
                if proc.poll() is not None:
                    break
                time.sleep(0.05)
            kill(proc.pid)
            self.phase, self.pid, self.message = "crashed", None, "llama-server did not start"
            return {"ok": False, "error": self.message}

    def stop(self, keep_epoch=False):
        if "stop_waits" not in BUGS and not keep_epoch:
            self.epoch += 1
            self.bench_stop = True
        with self.act:
            pid = self.pid
            if not is_llama(pid):
                self.phase, self.pid, self.active, self.kids = "stopped", None, None, []
                return {"ok": True, "already": True}
            self.phase = "stopping"
            left = [pid] + self.children()
            for x in left:
                kill(x)
            end = time.time() + 5
            while time.time() < end and (any(is_llama(x) for x in left) or port_open(self.cfg["router_port"])):
                time.sleep(0.03)
            self.phase, self.pid, self.active, self.kids, self.message, self.started_at = "stopped", None, None, [], "", None
            self.save()
            return {"ok": True, "already": False}

    def children(self):
        ppid = {}
        for d in os.listdir("/proc"):
            if d.isdigit():
                with contextlib.suppress(OSError), open("/proc/%s/stat" % d) as fh:
                    ppid[int(d)] = int(fh.read().rsplit(")", 1)[1].split()[1])
        return [p for p, q in ppid.items() if q == self.pid and is_llama(p)]

    def router_models(self):
        st, o = http_json("GET", self.base + "/models", timeout=3)
        return {m["id"]: m["status"] for m in o["data"]} if st == 200 and isinstance(o, dict) else None

    def load(self, mid):
        if self.phase != "running":
            return {"ok": False, "error": "The server is not running. Start it first."}
        self.local_failed.discard(mid)
        st, o = http_json("POST", self.base + "/models/load", {"model": mid}, 20)
        msg = o["error"]["message"] if isinstance(o, dict) and "error" in o else ""
        if st == 200 or "already running" in msg:
            return {"ok": True} if st == 200 else {"ok": True, "already": True}
        return {"ok": False, "error": "Model '%s' is not in models.ini." % mid if st == 404 else msg or "no answer"}

    def unload(self, mid):
        if self.phase != "running":
            return {"ok": False, "error": "The server is not running. Start it first."}
        st, o = http_json("POST", self.base + "/models/unload", {"model": mid}, 20)
        msg = o["error"]["message"] if isinstance(o, dict) and "error" in o else ""
        if st == 200 or "not running" in msg:
            return {"ok": True} if st == 200 else {"ok": True, "already": True}
        return {"ok": False, "error": "Model '%s' is not in models.ini." % mid if st == 404 else msg or "no answer"}

    def load_wait(self, mid, timeout, e):
        self.step = "Loading " + mid
        try:
            r = self.load(mid)
            if not r["ok"]:
                return r["error"]
            t0, closed = time.time(), None
            while time.time() - t0 < timeout:
                self.guard(e)
                if not is_llama(self.pid):
                    return "The server stopped while loading %s." % mid
                s = (self.router_models() or {}).get(mid) or {}
                if s.get("value") == "loaded":
                    return None
                if s.get("failed") or mid in self.local_failed:
                    return "%s failed to load (exit code %s)" % (mid, s.get("exit_code"))
                if s.get("value") == "loading" and not port_open(int(s["args"][s["args"].index("--port") + 1])):
                    closed = closed or time.time()
                    if time.time() - closed > 3:
                        self.unload(mid)
                        self.local_failed.add(mid)
                        return "%s stopped while loading." % mid
                else:
                    closed = None
                time.sleep(0.05)
            return "%s did not finish loading within %d seconds." % (mid, timeout)
        finally:
            self.step = ""

    def test_gen(self, mid, min_tps):
        self.step = "Testing " + mid
        t0 = time.time()
        st, o = http_json("POST", self.base + "/completion", {"model": mid, "prompt": "Say a few words about the sea", "n_predict": 24}, 60)
        dt = max(time.time() - t0, 1e-3)
        self.step = ""
        n = len(o["content"].split()) if st == 200 else 0
        t = {"ok": st == 200 and n > 0, "tokens": n, "tps": round(n / dt, 1), "min_tps": min_tps, "error": None if st == 200 else "HTTP %s" % st, "time": time.strftime("%Y-%m-%d %H:%M:%S")}
        if min_tps and t["tps"] < min_tps:
            t.update(ok=False, error="%.1f tok/s is slower than %s" % (t["tps"], min_tps))
        if "ready_without_test" in BUGS:
            t.update(ok=True, error=None)
        self.tests[mid] = t

    def setup(self, pr, prof, extra=None, only=None):
        """Bring a profile up. Returns (error or None, restarted)."""
        with self.act:
            e = self.epoch
            text = self.preset(prof, extra, only)
            nmax = max(len(prof["models"]), prof["models_max"] or 0)
            sig = [text, nmax, pr["engine"] or "default"]
            reuse = self.phase == "running" and is_llama(self.pid) and self.active and self.active["sig"] == sig
            if not reuse:
                self.stop(keep_epoch=True)
                self.guard(e)
                path = os.path.join(self.logs, "profile-%s.ini" % prof["name"])
                with open(path, "w") as fh:
                    fh.write(text)
                r = self.start(path, nmax, pr["engine"])
                if not r["ok"]:
                    return r["error"], True
            self.active = {"project": pr["id"], "name": prof["name"], "sig": sig, "roles": {m["role"]: m["id"] for m in prof["models"] if m["role"]}}
            ids = [m["id"] for m in prof["models"]]
            for mid, s in (self.router_models() or {}).items():
                if mid not in ids and s["value"] in ("loaded", "loading"):
                    self.unload(mid)
            for m in prof["models"]:
                f = self.load_wait(m["id"], prof["load_timeout_s"], e)
                if f:
                    return f, not reuse
            for m in prof["models"]:
                self.guard(e)
                self.test_gen(m["id"], m["min_tps"])
            self.guard(e)
            self.save()
            return None, not reuse

    def readiness(self, name=None):
        res = {"profile": name, "ready": False, "problems": [], "warnings": [], "models": [], "time": time.strftime("%Y-%m-%d %H:%M:%S"), "server": None, "gpu": None}
        name = name or (self.active and self.active["project"] + "/" + self.active["name"])
        res["profile"] = name
        if not name:
            res["problems"].append("No profile is set up.")
            return res
        hit = self.resolve(name)
        if isinstance(hit, str):
            res["problems"].append(hit)
            return res
        res["project"] = hit[0]["id"]
        res["server"] = {"url": self.base, "pid": self.pid, "phase": self.phase, "pid_is_listener": self.phase == "running" and listeners().get(self.cfg["router_port"]) == self.pid}
        if self.phase != "running":
            res["problems"].append("The server is not running.")
            return res
        if not self.active or (self.active["project"], self.active["name"]) != (hit[0]["id"], hit[1]["name"]):
            res["problems"].append("Profile '%s' is not the one set up." % name)
        cur, cp, lst = self.router_models() or {}, self.ini(), listeners()
        for m in hit[1]["models"]:
            s = cur.get(m["id"], {})
            path = cp.get(m["id"], "model")
            row = {"id": m["id"], "role": m["role"], "path": path, "size_bytes": os.path.getsize(path), "status": s.get("value", "unknown"), "ctx_asked": m["ctx"], "ctx": None, "slots_asked": m["slots"],
                   "slots": None, "pid": None, "vram_dedicated_mib": None, "vram_shared_mib": None, "vram_dedicated_at_load_mib": None, "listed_in_v1_models": True, "args": s.get("args", []), "test": self.tests.get(m["id"])}
            res["models"].append(row)
            if row["status"] != "loaded":
                res["problems"].append("%s is not loaded." % m["id"])
                continue
            st, sl = http_json("GET", self.base + "/slots?model=%s&autoload=false" % m["id"], timeout=3)
            if st == 200:
                row.update(ctx=sl[0]["n_ctx"], slots=len(sl), pid=lst.get(int(row["args"][row["args"].index("--port") + 1])))
            if m["ctx"] and (row["ctx"] or 0) < m["ctx"]:
                res["problems"].append("%s has less context than asked." % m["id"])
            if not row["test"] or not row["test"]["ok"]:
                res["problems"].append("%s: the test generation failed: %s" % (m["id"], (row["test"] or {}).get("error")))
        b = self.busy_ports()
        if b:
            res["warnings"].append("Another llama-server is sharing the GPU on port(s) %s." % b)
        res["ready"] = not res["problems"]
        self.check = res
        return res

    def apply(self, name, confirm):
        hit = self.resolve(name)
        if isinstance(hit, str):
            return 200, {"ok": False, "error": hit}
        pr, prof = hit
        bad = self.wanted_error(prof)
        if bad:
            return 200, {"ok": False, "error": "Profile '%s': %s" % (name, bad)}
        ports = self.busy_ports(None if prof.get("refuse") else pr["blocked_by"])
        if ports:
            return 200, {"ok": False, "error": "A llama-server is running on watched port(s) %s. This profile needs the GPU to itself: stop it first." % ", ".join(map(str, ports))}
        c = self.conflict(confirm, pr["id"])
        if c:
            return c
        self.take("The user set up %s." % name)
        x = self.new_lease(pr["id"], prof["name"], 600, implicit=True)
        x["status"] = "preparing"
        self.leases.append(x)
        self.open_run(x, pr, prof)
        self.applying, self.applying_project = prof["name"], pr["id"]
        t0 = time.time()
        try:
            f, restarted = self.setup(pr, prof)
        except Cancelled:
            self.end_lease(x, "failed", "stopped")
            return 200, {"ok": False, "error": "The setup was stopped."}
        finally:
            self.applying = None
        if f:
            if "leaver_stuck" not in BUGS:
                self.end_lease(x, "failed", f)
            return 200, {"ok": False, "error": f}
        x.update(status="active", renewed=time.time())
        chk = self.readiness(pr["id"] + "/" + prof["name"])
        rec = {"time": time.strftime("%Y-%m-%dT%H:%M:%S"), "profile": prof["name"], "ready": chk["ready"], "problems": chk["problems"], "warnings": chk["warnings"], "models": chk["models"], "gpu": None,
               "server": dict(chk["server"], exe=self.cfg["server_exe"], build=http_json("GET", self.base + "/props")[1]["build_info"], command=["x"], restarted=restarted), "setup_seconds": time.time() - t0}
        rec["file"] = os.path.join(self.logs, "runs", time.strftime("%Y%m%d-%H%M%S-") + prof["name"] + ".json")
        for f in (rec["file"], os.path.join(self.logs, "last_profile_apply.json")):
            with open(f, "w") as fh:
                json.dump(rec, fh)
        out = {"ok": chk["ready"], "restarted": restarted, "record": rec, "record_file": rec["file"]}
        if not chk["ready"]:
            out["error"] = "Profile loaded but is not ready: " + " ".join(chk["problems"])
        self.save()
        return 200, out

    def settings(self, mid, ctx, slots, reload):
        slots = None if slots in ("auto", 0, None) else slots
        if not isinstance(ctx, int) or not 512 <= ctx <= 262144 or (slots is not None and (not isinstance(slots, int) or not 1 <= slots <= 16)):
            return {"ok": False, "error": "Context or slots out of range."}
        with self.act:
            e = self.epoch
            cp = self.ini()
            if mid != "*" and not cp.has_section(mid):
                return {"ok": False, "error": "Model '%s' is not in models.ini." % mid}

            def edit(path):
                with open(path) as fh:
                    lines = fh.read().splitlines()
                h = lines.index("[%s]" % mid)
                end = next((i for i in range(h + 1, len(lines)) if lines[i].startswith("[")), len(lines))
                blk = [x for x in lines[h + 1:end] if x.strip() and x.split("=")[0].strip() not in ("c", "ctx-size", "parallel", "np")]
                blk += ["c = %d" % (ctx * (slots or 1))] + (["parallel = %d" % slots] if slots else [])
                with open(path, "w") as fh:
                    fh.write("\n".join(lines[:h + 1] + blk + [""] + lines[end:]) + "\n")
            edit(self.p("models.ini"))
            note = ""
            if self.active:
                pid, name = self.active["project"], self.active["name"]
                if pid == "default":
                    with open(self.p("profiles.json")) as fh:
                        d = json.load(fh)
                    for m in d[name]["models"]:
                        if m["id"] == mid:
                            m["ctx"] = ctx
                            m.pop("slots", None)
                            if slots:
                                m["slots"] = slots
                            note = "Also saved to profile '%s'." % name
                    with open(self.p("profiles.json"), "w") as fh:
                        json.dump(d, fh, indent=2)
                else:
                    path = self.p("projects", pid + ".toml")
                    with open(path) as fh:
                        t = fh.read()

                    def sub(m):
                        s = re.sub(r"ctx = \d+", "ctx = %d" % ctx, m.group(0))
                        return re.sub(r"slots = \d+", "slots = %d" % slots, s) if slots else re.sub(r", slots = \d+", "", s)
                    a = t.index("[profile.%s]" % name)
                    with open(path, "w") as fh:
                        fh.write(t[:a] + re.sub(r"\{[^{}]*\"%s\"[^{}]*\}" % re.escape(mid), sub, t[a:], count=1))
                    note = "Also saved to profile '%s'." % name
                pr, prof = self.resolve(name, pid)
                text = self.preset(prof)
                self.active["sig"][0] = text
                with open(os.path.join(self.logs, "profile-%s.ini" % name), "w") as fh:
                    fh.write(text)
            if self.phase != "running":
                return {"ok": True, "applied": False, "note": note}
            before = {i for i, s in (self.router_models() or {}).items() if s["value"] == "loaded"}
            http_json("GET", self.base + "/models?reload=1", timeout=10)
            after = self.router_models() or {}
            out = {"ok": True, "applied": True, "reloaded": [], "note": note}
            for i in before:
                if after.get(i, {}).get("value") != "loaded" and reload:
                    f = self.load_wait(i, 300, e)
                    if f:
                        out.update(ok=False, error=f)
                    else:
                        out["reloaded"].append(i)
            return out

    def rescan(self):
        cp = self.ini()
        have = {cp.get(s, "model") for s in cp.sections() if cp.has_option(s, "model")}
        new = [f[:-5] for f in sorted(os.listdir(self.cfg["models_dir"])) if f.endswith(".gguf") and not f.startswith("mmproj") and os.path.join(self.cfg["models_dir"], f) not in have]
        with open(self.p("models.ini"), "a") as fh:
            fh.write("".join("\n[%s]\nmodel = %s\n" % (n, os.path.join(self.cfg["models_dir"], n + ".gguf")) for n in new))
        if new and self.phase == "running":
            http_json("GET", self.base + "/models?reload=1", timeout=5)
        return {"ok": True, "added": new, "note": ""}

    # ---- leases and runs
    def holder(self):
        return next((x for x in self.leases if x["status"] in ("preparing", "active")), None)

    def conflict(self, confirm, project=None, strict=True):
        """The 409 answer, or None. strict: also ask for an implicit lease. A confirmed action ends the lease."""
        h = self.holder()
        if not h or (project is not None and h["project"] == project):
            if h and h["implicit"] and project is not None:
                self.end_lease(h, "released", "replaced")
            return None
        if h["implicit"] and not strict:
            return None
        agreed = confirm is True or confirm == h["id"] or ("any_confirm" in BUGS and bool(confirm))
        if not agreed and "no_confirm" not in BUGS:
            return 409, {"ok": False, "needs_confirm": True, "holder": h["id"], "error": "Project '%s' is using the card (profile %s)." % (h["project"], h["profile"])}
        return None

    def take(self, why):
        h = self.holder()
        if h:
            self.end_lease(h, "failed", why)

    def new_lease(self, project, profile, ttl, implicit=False):
        return {"id": os.urandom(6).hex(), "project": project, "profile": profile, "status": "queued", "since": time.time(), "expires": None, "ttl_s": ttl, "implicit": implicit, "message": "", "run_id": None,
                "place": None, "allowed": False, "renewed": time.time(), "name": ""}

    def public(self, x):
        q = [y for y in self.leases if y["status"] in ("queued", "needs_allow")]
        d = {k: v for k, v in x.items() if k not in ("allowed", "renewed", "name", "held")}
        d["place"] = q.index(x) + 1 if x in q else None
        return d

    def lease_ask(self, b):
        pid, name = b.get("project"), b.get("profile")
        hit = self.resolve(str(name), pid)
        if isinstance(hit, str):
            return {"ok": False, "error": hit}
        if (b.get("ttl_s") or 600) > 86400:
            return {"ok": False, "error": "ttl_s is at most 86400."}
        with self.mu:
            for y in self.leases:
                if y["status"] not in OVER and not y["implicit"] and (y["project"], y["profile"]) == (pid, name):
                    y["renewed"] = time.time()
                    return {"ok": True, "lease": self.public(y)}
            x = self.new_lease(pid, name, b.get("ttl_s") or 600)
            x["name"] = b.get("name") or ""
            h = self.holder()
            ports = self.busy_ports(hit[0]["blocked_by"])
            if ports:
                x.update(status="refused", message="Watched servers are up on port(s) %s." % ", ".join(map(str, ports)))
            elif h and not (h["implicit"] and h["project"] == pid) and b.get("wait") is False:
                x.update(status="refused", message="Project '%s' holds the card." % h["project"])
            self.leases.append(x)
        self.tick()
        return {"ok": True, "lease": self.public(x)}

    def tick(self):
        with self.mu:
            h = self.holder()
            now = time.time()
            if h and h["status"] == "active":
                busy = any(m.get("activity") in ("reading", "generating", "not_answering") for m in self.models)
                last = max([h["renewed"]] + [c["ts"] for c in self.calls[-3:] if c["run_id"] == h["run_id"]] + ([now] if busy else []))
                h["expires"] = last + h["ttl_s"]
                if now > h["expires"] and "no_expiry" not in BUGS:
                    self.end_lease(h, "expired", "No renew and no call for %s s." % h["ttl_s"])
                    h = None
            for x in list(self.leases):
                h = self.holder()
                if x["status"] not in ("queued", "needs_allow"):
                    continue
                if h and h["implicit"] and h["status"] == "active" and h["project"] == x["project"]:
                    self.end_lease(h, "released", "replaced")
                    h = None
                if h and "two_active" not in BUGS:
                    break
                hit = self.resolve(x["profile"], x["project"])
                if isinstance(hit, str):
                    self.end_lease(x, "failed", hit)
                    continue
                if (not hit[0]["allow_unattended"] or x.get("held")) and not x["allowed"]:
                    x["status"] = "needs_allow"
                    if "allow_blocks" in BUGS:
                        break
                    continue
                x["status"] = "preparing"
                self.awake(True)
                self.open_run(x, *hit)
                threading.Thread(target=self.prepare, args=(x, *hit), daemon=True).start()
            self.save()

    def prepare(self, x, pr, prof):
        with contextlib.suppress(Exception):
            f = self.fit({"profile": pr["id"] + "/" + prof["name"]})
            if f["verdict"] == "spills":
                x["message"] = "Warning: this profile does not fit on the card (%d MiB)." % f["total_mib"]
        try:
            bad = self.wanted_error(prof)
            f = bad or self.setup(pr, prof)[0]
        except Cancelled:
            f = "The setup was stopped."
        if x["status"] != "preparing":
            return
        t = [m["id"] for m in prof["models"] if not (self.tests.get(m["id"]) or {}).get("ok")]
        if not f and t:
            f = "not ready: the test generation of %s failed: %s" % (t[0], self.tests[t[0]]["error"])
        if f:
            self.end_lease(x, "failed", f)
        else:
            x.update(status="active", renewed=time.time())
            self.save()
            self.poke()

    def end_lease(self, x, status, why):
        with self.mu:
            if x["status"] in OVER:
                return
            x.update(status=status, message=why, expires=None)
            for r in self.runs:
                if r["id"] == x["run_id"]:
                    r.update(status="failed" if status == "failed" else "finished", ended=time.time())
                    threading.Timer(0.6, self.write_report, (r["id"],)).start()
            if not self.holder():
                self.awake("awake_always" in BUGS)
            self.save()

    def awake(self, on):
        f = os.environ.get("LLAMA_DASH_AWAKE_FILE")
        if f:
            with open(f, "w") as fh:
                fh.write("on" if on else "off")

    def open_run(self, x, pr, prof):
        s = {}
        for m in prof["models"]:
            s[m["id"] + " ctx"], s[m["id"] + " slots"] = str(m["ctx"]), str(m["slots"])
        r = {"id": len(self.runs) + 1, "project": pr["id"], "profile": prof["name"], "name": x["name"], "status": "active", "started": time.time(), "ended": None, "engine": pr["engine"] or "default", "settings": s,
             "events": [], "restarts": 0}
        self.runs.append(r)
        x["run_id"] = r["id"]

    def event(self, kind, sev, text):
        self.notices.append(text)
        for r in self.runs:
            if r["status"] == "active":
                r["events"].append({"ts": time.time(), "severity": sev, "kind": kind, "text": text})

    def run_view(self, r):
        cs = [c for c in self.calls if c["run_id"] == r["id"]]
        def part(cs):
            tt = [c["ttft_ms"] for c in cs if c["ttft_ms"] is not None and c["status"] != "rejected"]
            return {"calls": len(cs) + ("report_off_by_one" in BUGS), "prompt_tokens": sum(c["prompt_tokens"] for c in cs), "reused_tokens": sum(c["reused_tokens"] for c in cs), "out_tokens": sum(c["out_tokens"] for c in cs),
                    "tps_p50": median([c["gen_tps"] for c in cs if c["gen_tps"]]), "ttft_p50_ms": median(tt), "ttft_p95_ms": pct(tt, 0.95)}
        n = lambda s: sum(c["status"] == s for c in cs)  # noqa: E731
        su = dict(part(cs), ok=n("ok"), rejected=n("rejected"), errors=n("error"), cancelled=n("cancelled"), truncated=n("truncated"), unknown_tokens=sum(not c["tokens_known"] for c in cs), restarts=r["restarts"], vram_peak_mib=None, spill_peak_mib=None,
                  by_model=[dict(part([c for c in cs if c["model"] == m]), model=m, not_ok=sum(c["status"] != "ok" for c in cs if c["model"] == m), draft_tokens=0, draft_accepted=0) for m in sorted({c["model"] for c in cs})],
                  warnings=r["events"], slowest=sorted(cs, key=lambda c: -c["total_s"])[:5])
        return dict({k: v for k, v in r.items() if k not in ("events", "restarts")}, summary=su)

    def report(self, rid):
        v = self.run_view(next(r for r in self.runs if r["id"] == rid))
        s = v["summary"]
        rows = "".join("<tr><td>%s<td>%s</tr>" % (html.escape(k), html.escape(str(s[k]))) for k in s if not isinstance(s[k], list))
        ev = "".join("<li>%s</li>" % html.escape(e["text"]) for e in s["warnings"])
        bm = "".join("<tr><td>%s<td>%d<td>%d<td>%d<td>%d</tr>" % (html.escape(m["model"]), m["calls"], m["prompt_tokens"], m["reused_tokens"], m["out_tokens"]) for m in s["by_model"])
        return "<!DOCTYPE html><html><title>Run %d</title><h1>%s / %s</h1><table>%s</table><table>%s</table><ul>%s</ul></html>" % (rid, html.escape(v["project"]), html.escape(v["profile"]), rows, bm, ev)

    def write_report(self, rid):
        with open(os.path.join(self.logs, "runs", "run-%d.html" % rid), "w") as fh:
            fh.write(self.report(rid))

    # ---- readings
    def read_calls(self):
        try:
            with open(os.environ["FAKE_LLAMA_LEDGER"]) as fh:
                rows = [json.loads(x) for x in fh if x.endswith("\n")]
        except (OSError, KeyError, ValueError):
            return
        with self.mu:
            for i, r in enumerate(rows[self.seen:], self.seen):
                g = self.gw.get((r["model"], r["task"]), {})
                late = r["ended"] < self.boot
                ts = time.time() if late and "late_ts" in BUGS else r["ended"]
                run = next((x for x in reversed(self.runs) if x["started"] <= r["ended"] and (x["ended"] is None or x["ended"] >= r["ended"])), None)
                ps, gs = r["prompt"] / 5000 + 1e-3, max(r["ended"] - r["started"], 1e-3)
                pt = r["prompt"]
                c = {"id": len(self.calls) + 1, "time": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(ts)), "ts": ts, "model": r["model"], "profile": run and run["profile"], "prompt_tokens": pt, "prompt_s": ps,
                     "out_tokens": r["out"], "gen_s": gs, "total_s": gs, "gen_tps": round(r["out"] / gs, 1) if r["out"] else None, "project": g.get("project") or (run and run["project"]), "run_id": run and run["id"],
                     "engine": self.engine, "task": r["task"], "status": r["status"], "reason": {"rejected": "Too long: the request exceeds the available context size", "error": "HTTP 500 no output"}.get(r["status"]),
                     "reused_tokens": r["reused"], "n_ctx": self.ctx_of(r["model"]), "ttft_ms": g.get("ttft") or (ps * 1e3 if r["status"] != "rejected" else None), "ttft_exact": bool(g.get("ttft")), "draft_tokens": r["draft"] or (0 if "draft_zero" in BUGS else None), "draft_accepted": r["draft_accepted"] or (0 if "draft_zero" in BUGS else None),
                     "source": "gateway" if g else "log", "caught_up": late, "tokens_known": r["status"] != "cancelled"}
                c["cached_tokens"] = r["reused"] if c["tokens_known"] else None
                if not c["tokens_known"]:
                    c.update(prompt_tokens=0, reused_tokens=0, out_tokens=0, gen_tps=None, ttft_ms=None, tokens_known="zero_known" in BUGS)
                self.seen = i + 1
                if "merge_calls" in BUGS and self.calls and self.calls[-1]["model"] == c["model"] and c["ts"] - self.calls[-1]["ts"] < 0.03:
                    self.calls[-1]["out_tokens"] += c["out_tokens"]
                    continue
                for _ in range(2 if g and "gw_double" in BUGS else 1):
                    self.calls.append(c)
                    self.db.execute("insert into calls(ts, model, body) values(?, ?, ?)", (ts, c["model"], json.dumps(c)))
                    self.db.execute("insert or ignore into series values(?, 1, 1.0)", (int(ts * 1000),))
            self.db.commit()

    def ctx_of(self, mid):
        m = next((m for m in self.models if m["id"] == mid), None)
        return m and m["ctx"]

    def fake_gpu(self):
        try:
            with open(os.environ["LLAMA_DASH_FAKE_GPU"]) as fh:
                return json.load(fh)
        except (KeyError, OSError, ValueError):
            return {}

    def stats(self, base, mid, key):
        q = "?model=%s&autoload=false" % urllib.parse.quote(mid) if mid else ""
        st, sl = http_json("GET", base + "/slots" + q, timeout=1.2)
        old = self.prev.get(key)
        if st != 200:
            return dict(old, slots_ok=False) if old else None, "idle" if "idle_when_slow" in BUGS else "not_answering"
        now, slots, live = time.time(), [], 0.0
        for s in sl:
            busy, dec = s["is_processing"], s["next_token"][0]["n_decoded"]
            act = "idle" if not busy else "generating" if dec else "reading"
            o = next((x for x in (old or {}).get("slots", []) if x["id"] == s["id"] and x["task"] == s["id_task"]), None)
            tps = max((dec - o["decoded"]) / (now - old["read_at"]), 0) if busy and o else 200.0 if busy and dec else 0.0
            live += tps
            slots.append({"id": s["id"], "busy": busy, "task": s["id_task"], "n_ctx": s["n_ctx"], "ctx_used": max(s["n_prompt_tokens_processed"], s["n_prompt_tokens_cache"]) + dec if busy else 0, "decoded": dec if busy else 0, "remaining": None, "tps": tps, "activity": act,
                          "phase": {"generating": "writing"}.get(act, act), "cached": s["n_prompt_tokens_cache"] if busy else 0, "params": s["params"] if busy else None, "prompt_total": s["n_prompt_tokens"], "prompt_done": s["n_prompt_tokens_processed"], "prompt_progress": s["n_prompt_tokens_processed"] / max(1, s["n_prompt_tokens"]) if act == "reading" else None})
        st, t = http_json("GET", base + "/metrics" + q, timeout=1.2)
        met = dict(re.findall(r"llamacpp:(\w+) ([\d.e+-]+)", t)) if st == 200 and isinstance(t, str) else {}
        last = next((c["gen_tps"] for c in reversed(self.calls) if c["model"] == mid and c["gen_tps"]), 0.0)
        r = {"slots": slots, "slots_ok": True, "tps_live": live, "busy": sum(s["busy"] for s in slots), "tps_avg": last, "prompt_tps_avg": float(met.get("prompt_tokens_seconds", 0)),
             "tokens_out": int(met.get("tokens_predicted_total", 0)), "tokens_in": int(met.get("prompt_tokens_total", 0)), "deferred": int(met.get("requests_deferred", 0)), "read_at": now, "ctx_peak": int(met.get("n_tokens_max", 0)), "busy_per_decode": 1.0}
        r["waits"] = self.wait_book(key, r["deferred"], now)
        ds = [c for c in self.calls if c["model"] == mid and c["draft_tokens"]]
        r.update(drafted=sum(c["draft_tokens"] for c in ds), draft_accepted=sum(c["draft_accepted"] for c in ds))
        if mid:
            h = self.live.setdefault(mid, {"t": [], "tps": [], "queued": [], "slots": [[] for _ in slots]})
            h["t"].append(now), h["tps"].append(round(live, 1)), h["queued"].append(r["deferred"])
            for k, x in enumerate(slots[:len(h["slots"])]):
                h["slots"][k].append({"idle": 0, "reading": 1, "writing": 2}[x["phase"]] if "flat_timeline" not in BUGS else 0)
        self.prev[key] = r
        a = [s["activity"] for s in slots]
        return r, "reading" if "reading" in a else "generating" if "generating" in a else "idle"

    def wait_book(self, key, deferred, now):
        """Queues for a slot: {count, longest, now}."""
        b = self.queues.setdefault(key, {"since": None, "over": []})
        if deferred and b["since"] is None:
            b["since"] = now
        if not deferred and b["since"] is not None:
            b["over"].append(now - b["since"])
            b["since"] = None
        return {"count": len(b["over"]), "longest": max(b["over"] or [0.0]), "now": now - b["since"] if b["since"] is not None else None}

    def poll(self):
        if "burns_cpu" in BUGS:
            end = time.time() + 0.4
            while time.time() < end:
                pass
        if self.phase == "running" and not is_llama(self.pid):
            self.crashed()
        elif self.phase in ("stopped", "crashed") and port_open(self.cfg["router_port"]):
            pid = listeners().get(self.cfg["router_port"])
            st, props = http_json("GET", self.base + "/props")
            if is_llama(pid) and st == 200 and (props.get("role") == "router" or "adopts_any" in BUGS) and self.act.acquire(blocking=False):
                try:
                    if self.phase in ("stopped", "crashed"):
                        self.phase, self.pid = "running", pid
                finally:
                    self.act.release()
        self.read_calls()
        g = self.fake_gpu()
        cur, ms, cp = self.router_models() if self.phase == "running" else None, [], self.ini()
        jobs = []
        for s in cp.sections():
            if not cp.has_option(s, "model"):
                continue
            path = cp.get(s, "model")
            ctx, n = self.ini_of(cp, s)
            m = {"id": s, "path": path, "size": os.path.getsize(path) if os.path.isfile(path) else None, "status": "unloaded", "exit_code": None, "missing": not os.path.isfile(path), "ctx": ctx, "slots_conf": n,
                 "vision": cp.has_option(s, "mmproj"), "port": None, "stats": None, "activity": None, "load_progress": None, "pid": None, "vram_dedicated_mib": None, "vram_shared_mib": None, "speed": None, "memory": None}
            ms.append(m)
            r = (cur or {}).get(s)
            if r:
                a = r["args"]
                tot, par = int(a[a.index("--ctx-size") + 1]), int(a[a.index("--parallel") + 1]) if "--parallel" in a else 0
                m.update(status="failed" if r.get("failed") or (s in self.local_failed and r["value"] == "unloaded") else r["value"], exit_code=r.get("exit_code"), ctx=tot // par if par else tot, slots_conf=par or None, port=int(a[a.index("--port") + 1]) or None)
                if m["status"] == "loading" and not port_open(m["port"]):
                    t0 = self.dead.setdefault((s, m["port"]), time.time())
                    if time.time() - t0 > 3:
                        self.unload(s)
                        self.local_failed.add(s)
                if m["status"] == "loaded":
                    def job(m=m, s=s):
                        m["stats"], m["activity"] = self.stats(self.base, s, s + str(m["port"]))
                        mem = (g.get("memory") or {}).get(str(m["port"]))
                        if mem:
                            m["vram_dedicated_mib"], m["vram_shared_mib"] = mem
                        bw = ((g.get("gpus") or [{}])[0]).get("bandwidth_gbs") or self.cfg.get("bandwidth_gbs")
                        lt = next((c["gen_tps"] for c in reversed(self.calls) if c["model"] == s and c["gen_tps"]), None)
                        if bw and lt and m["size"]:
                            lim = bw * 1e9 / m["size"]
                            m["speed"] = {"limit_tps": lim, "last_tps": lt, "percent": 100 * lt / lim}
                    jobs.append(threading.Thread(target=job, daemon=True))
        [j.start() for j in jobs]
        [j.join(4) for j in jobs]
        ms.sort(key=lambda m: m["id"].lower())
        lst, watched = listeners(), []
        for gn, v in self.groups().items():
            for p in v["ports"]:
                w = {"port": p, "name": (v.get("names") or {}).get(str(p), ""), "up": port_open(p), "llama": False, "model": None, "pid": None, "stats": None, "note": "", "group": gn}
                if w["up"]:
                    w["pid"], w["llama"] = lst.get(p), is_llama(lst.get(p))
                    if w["llama"]:
                        st, props = http_json("GET", "http://127.0.0.1:%d/props" % p)
                        w["model"] = os.path.basename(props["model_path"]) if st == 200 else None
                        w["stats"] = self.stats("http://127.0.0.1:%d" % p, None, p)[0]
                watched.append(w)
        up = {w["port"] for w in watched if w["llama"]}
        if self.watch_up is not None and "no_watch_event" not in BUGS:
            for p in up - self.watch_up:
                self.event("watched", "warning", "A watched server started on port %d." % p)
        self.watch_up = up
        spill = [m["id"] for m in ms if (m["vram_shared_mib"] or 0) > 300]
        for s in set(spill) - set(getattr(self, "spilled", [])):
            self.event("spill", "warning", "%s spilled out of card memory (spill above 300 MiB)." % s)
        self.spilled = spill
        with self.mu:
            self.kids = self.children() if self.phase == "running" else []
            self.models = ms
        gp = (g.get("gpus") or [None])[0]
        self.samples.append((time.time(), {m["id"]: sum(s["ctx_used"] for s in m["stats"]["slots"]) if m["stats"] else None for m in ms}, gp and gp.get("used_mib")))
        self.publish(g.get("gpus"), watched)

    def publish(self, gpus=None, watched=None):
        with self.mu:
            h = self.holder()
            old = self.snap or {}
            gpus = gpus if watched is not None else old.get("gpu")
            watched = watched if watched is not None else old.get("watched", [])
            log = []
            with contextlib.suppress(OSError), open(os.path.join(self.logs, "llama-server.log"), errors="replace") as fh:
                log = fh.read()[-60000:].splitlines()[-120:]
            c, n = self.ini_of(self.ini(), "*")
            run = next((r for r in reversed(self.runs) if r["status"] == "active"), None)
            chk = self.check
            s = {"ok": True, "ready": True, "time": time.time(), "version": "0.9.0", "models": self.models, "gpu": gpus, "watched": watched, "log": log, "calls": self.calls[-15:], "defaults": {"ctx": c, "slots": n},
                 "server": {"phase": self.phase, "pid": self.pid, "port": self.cfg["router_port"], "responsive": True if self.phase == "running" else None, "uptime": int(time.time() - self.started_at) if self.started_at else None, "message": self.message,
                            "models_max": self.cfg["models_max"], "exe": self.cfg["server_exe"], "url": self.base, "children": len(self.kids), "engine": self.engine, "build": None, "step": self.step, "restarts": self.restarts},
                 "profile": {"names": [{"name": f["name"], "description": f["description"], "models": [m["id"] for m in f["models"]], "project": p["id"]} for p in self.projects() for f in p["profiles"]],
                             "active": (self.active or {}).get("name"), "applying": self.applying, "applying_project": self.applying_project if self.applying else None, "active_project": (self.active or {}).get("project"), "check": chk},
                 "projects": self.projects(), "lease": {"holder": self.public(h) if h else None, "queue": [self.public(x) for x in self.leases if x["status"] in ("queued", "needs_allow")]},
                 "run": self.run_view(run) if run else None, "bench": self.bench, "calls_exact": True, "notices": self.notices[-20:], "events": self.events[-60:]}
            s["findings"] = self.findings(s)
            if "rename" in BUGS:
                s["server"]["state"] = s["server"].pop("responsive")
            self.snap = s
        with self.beat:
            self.beat.notify_all()

    def poke(self):
        with contextlib.suppress(Exception):
            self.poll()

    def crashed(self):
        h = self.holder()
        kids, self.kids = self.kids, []
        [kill(k) for k in kids if is_llama(k)]
        self.phase, self.pid, self.message, self.started_at = "crashed", None, "llama-server stopped unexpectedly.", None
        act, self.active = self.active, None
        if not h or h["status"] != "active" or (h["implicit"] and "no_implicit" in BUGS):
            return
        pr, prof = self.resolve(h["profile"], h["project"])
        run = next(r for r in self.runs if r["id"] == h["run_id"])
        if not pr["auto_restart"]:
            return
        if run["restarts"] >= 3 and "restart_forever" not in BUGS:
            self.phase = "stopped"
            self.end_lease(h, "failed", "The server crashed again after 3 restarts.")
            return
        run["restarts"] += 1
        self.restarts += 1
        self.event("restart", "warning", "The server crashed; restart %d of 3." % run["restarts"])
        pause = [2, 10, 30, 1][min(run["restarts"], 4) - 1]
        e = self.epoch

        def again():
            time.sleep(pause)
            if e != self.epoch or h["status"] != "active":
                return
            with contextlib.suppress(Cancelled):
                f = self.setup(pr, prof)[0]
                if f:
                    self.end_lease(h, "failed", f)
        threading.Thread(target=again, daemon=True).start()

    # ---- diagnosis
    def findings(self, s):
        out = []

        def add(i, sev, model, title, ev, fix):
            out.append({"id": i, "severity": sev, "model": model, "project": None, "title": title, "evidence": ev, "suggestion": fix})
        rec = [c for c in self.calls if c["ts"] > time.time() - 900]
        if "always_finding" in BUGS:
            add("low_reuse", "info", None, "x", "1", "y")
        for m in s["models"]:
            i, mine = m["id"], [c for c in rec if c["model"] == m["id"]]
            if (m["vram_shared_mib"] or 0) > 300:
                add("spill", "problem", i, "Spilled off the card", "%d MiB" % m["vram_shared_mib"], "Lower the context")
            if m["activity"] == "not_answering":
                add("not_answering", "problem", i, "Not answering", "0 readings", "Wait, or restart")
            for key, f in (("slow_output", "gen_tps"),):
                v = [c[f] for c in mine if c[f] and c["out_tokens"] >= 8]
                if len(v) >= 6 and median(v[-3:]) < median(v) / 2:
                    add(key, "warning", i, "Output is slow", "%.1f tok/s" % v[-1], "Check spill")
                    if m["speed"]:
                        add("speed_limit_drop", "warning", i, "Far from the speed limit", "%.0f%%" % m["speed"]["percent"], "Check spill")
            v = [c["prompt_tokens"] / max(c["total_s"] - c["out_tokens"] / 400, 1e-3) for c in mine if c["prompt_tokens"] >= 500]
            if len(v) >= 6 and median(v[-3:]) < median(v) / 2 and (median(v[-3:]) < 700 or "hasty_finding" in BUGS):
                add("slow_prompt", "warning", i, "Prompts are read slowly", "%.0f tok/s" % v[-1], "Check spill")
            if any(c["n_ctx"] and c["prompt_tokens"] + c["reused_tokens"] + c["out_tokens"] > 0.9 * c["n_ctx"] for c in mine if c["status"] in ("ok", "truncated")):
                add("near_context", "warning", i, "Close to the context limit", "over 90%", "Raise the context")
            for st, key in (("rejected", "rejected_calls"), ("truncated", "truncated")):
                n = sum(c["status"] == st for c in mine)
                if n:
                    add(key, "problem", i, "Calls were " + st, "%d calls" % n, "Raise the context")
            big = [c for c in mine if c["prompt_tokens"] + c["reused_tokens"] >= 300 and c["status"] == "ok"]
            if len(big) >= 10 and sum(c["reused_tokens"] for c in big) < 0.1 * sum(c["prompt_tokens"] for c in big):
                add("low_reuse", "info", i, "Little prompt reuse", "%d calls" % len(big), "Put fixed text first")
        g = (s["gpu"] or [None])[0]
        if g and g["total_mib"] - g["used_mib"] < 300:
            add("low_vram", "warning", None, "Card memory is nearly full", "%d MiB free" % (g["total_mib"] - g["used_mib"]), "Unload a model")
        if self.phase == "running" and any(w["llama"] for w in s["watched"]):
            add("watched_sharing", "warning", None, "A watched server shares the card", "%d up" % sum(w["llama"] for w in s["watched"]), "Stop it")
        cp, tot = self.ini(), 0
        for m in s["models"]:
            if m["status"] == "loaded":
                tot += int(next((cp.get(x, "cache-ram") for x in (m["id"], "*") if cp.has_option(x, "cache-ram")), 8192))
        if tot * 1048576 > os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2:
            add("cache_ram", "warning", None, "Prompt caches could fill memory", "%d MiB" % tot, "Set cache-ram")
        return out

    def fit(self, b):
        cp = self.ini()
        if b.get("profile"):
            hit = self.resolve(b["profile"])
            if isinstance(hit, str):
                return {"ok": False, "error": hit}
            ms = hit[1]["models"]
        else:
            ms = [{"id": b.get("model"), "ctx": b.get("ctx"), "slots": b.get("slots")}]
        out = []
        for m in ms:
            if not cp.has_section(str(m["id"])):
                return {"ok": False, "error": "Model '%s' is not in models.ini." % m["id"]}
            ctx, n = self.ini_of(cp, m["id"])
            tot = (m["ctx"] or ctx) * (m["slots"] or n or 1)
            r = subprocess.run([self.cfg.get("fit_exe") or os.path.join(os.path.dirname(self.cfg["server_exe"]), "llama-fit-params"), "-fitp", "on", "-m", cp.get(m["id"], "model"), "-c", str(tot)], capture_output=True, text=True, timeout=20)
            a, c, k = map(float, r.stdout.split()[1:4])
            out.append({"id": m["id"], "model_mib": a, "context_mib": c, "compute_mib": k, "total_mib": a + c + k, "error": None})
        g = self.fake_gpu()
        gp = (g.get("gpus") or [None])[0]
        ports = {str(m["port"]) for m in self.models if m["status"] == "loaded"}
        ours = sum(v[0] for p, v in (g.get("memory") or {}).items() if p in ports)
        tot, mar = sum(x["total_mib"] for x in out), self.cfg["fit_margin_mib"]
        other = gp and gp["used_mib"] - ours
        left = gp and gp["total_mib"] - other - tot
        v = "unknown" if not gp else "fits" if left >= (0 if "fit_ignores_margin" in BUGS else mar) else "tight" if left >= 0 else "spills"
        return {"ok": True, "error": None, "models": out, "total_mib": tot, "card_mib": gp and gp["total_mib"], "other_used_mib": other, "margin_mib": mar, "verdict": v, "text": v}

    def probe(self, b):
        mid = b.get("model")
        if next((m["status"] for m in self.models if m["id"] == mid), None) != "loaded":
            return {"ok": False, "error": "%s is not loaded." % mid}
        top = b.get("top") or 10
        st, o = http_json("POST", self.base + "/completion", {"model": mid, "prompt": b["prompt"], "n_predict": b.get("n_predict") or 64, "n_probs": top, "temperature": 0}, 120)
        if st != 200:
            return {"ok": False, "error": "HTTP %s" % st}
        toks = []
        for t in o["completion_probabilities"]:
            ps = [a["prob"] for a in t["top_logprobs"]]
            z = sum(ps)
            toks.append({"text": t["token"], "p": t["prob"], "entropy": -sum(p / z * (math.log(p / z) if "entropy_nats" in BUGS else math.log2(p / z)) for p in ps), "alternatives": [{"text": a["token"], "p": a["prob"]} for a in t["top_logprobs"]]})
        return {"ok": True, "error": None, "model": mid, "tokens": toks, "mean_entropy": sum(t["entropy"] for t in toks) / max(1, len(toks)), "text": o["content"], "top": top}

    def bench_run(self, pr, prof, b):
        x, mid = self.bench, b["model"]
        tests = b.get("tests") or [{"setting": "ctx", "value": "75%"}, {"setting": "cache-type-k", "value": "q8_0"}, {"setting": "spec-type", "value": "ngram-mod"}, {"setting": "slots", "value": "2"}]
        rep, n = b.get("repeats") or 3, b.get("n_predict") or 200
        x["total"] = len(tests) + 1
        err = None

        def extra(t):
            m = next(m for m in prof["models"] if m["id"] == mid)
            ctx, sl = m["ctx"] or 4096, m["slots"] or 1
            if t["setting"] in ("ctx", "c"):
                v = str(t["value"])
                return {"c": str((int(ctx * float(v[:-1]) / 100) if v.endswith("%") else int(v)) * sl)}
            if t["setting"] in ("slots", "parallel"):
                return {"parallel": str(t["value"]), "c": str(ctx * int(t["value"]))}
            if t["setting"] == "cache-type":
                return {"cache-type-k": str(t["value"]), "cache-type-v": str(t["value"])}
            return {t["setting"]: str(t["value"])}
        try:
            for t in [None] + tests:
                x["step"] = "Testing %s" % (t or "the profile as it is")
                f, _ = self.setup(pr, prof, extra(t) if t else None, mid)
                r = {"change": t and {"setting": t["setting"], "value": str(t["value"])}, "samples": 0, "tps": None, "tps_low": None, "tps_high": None, "ttft_ms": None, "total_tps": None, "vram_mib": None, "spill_mib": None, "same_output": None, "error": f}
                x["results"].append(r)
                if f:
                    if not t:
                        raise RuntimeError(f)
                    continue
                v, texts = [], []
                for i in range(rep + 1):
                    if self.bench_stop:
                        raise Cancelled()
                    t0 = time.time()
                    st, o = http_json("POST", self.base + "/completion", {"model": mid, "prompt": b.get("prompt") or "Tell a story about a lighthouse", "n_predict": n, "cache_prompt": False, "temperature": 0}, 120)
                    if st != 200:
                        raise RuntimeError("HTTP %s" % st)
                    if i:
                        v.append(len(o["content"].split()) / (time.time() - t0))
                        texts.append(o["content"])
                r.update(samples=len(v), tps=median(v), tps_low=min(v), tps_high=max(v), same_output=None if not t else texts[0] == x.get("_text"))
                if not t:
                    x["_text"] = texts[0]
                x["done"] += 1
            base = x["results"][0]
            best = [r for r in x["results"][1:] if r["tps"] and (r["tps_low"] > base["tps_high"] and r["tps"] >= 1.05 * base["tps"] or "bench_recommends" in BUGS)]
            x["recommended"] = max(best, key=lambda r: r["tps"])["change"] if best else None
            x["advice"] = "Use %s = %s." % (x["recommended"]["setting"], x["recommended"]["value"]) if best else "Keep the current settings."
            if best:
                c, keep = x["recommended"], json.loads(json.dumps(prof["models"]))
                for m in keep:
                    if m["id"] == mid and "keep_wrong" not in BUGS:
                        if c["setting"] in ("ctx", "slots"):
                            m[c["setting"]] = int(c["value"])
                        else:
                            m["flags"].update({k: c["value"] for k in (("cache-type-k", "cache-type-v") if c["setting"] == "cache-type" else (c["setting"],))})
                val = lambda v: "{ %s }" % ", ".join("%s = %s" % (k, json.dumps(y)) for k, y in v.items()) if isinstance(v, dict) else json.dumps(v)  # noqa: E731
                x["keep"] = "[profile.%s]\nmodels = [\n%s]\n" % (prof["name"], "".join("  { %s },\n" % ", ".join("%s = %s" % (k, val(v)) for k, v in m.items() if v not in (None, "", {})) for m in keep))
                x["keep_where"] = "In place of [profile.%s] in projects/%s.toml" % (prof["name"], pr["id"])
            x["status"] = "done"
        except Cancelled:
            x["status"] = "cancelled"
        except Exception as e:  # noqa: BLE001
            x.update(status="failed", error=repr(e))
            err = e
        x.pop("_text", None)
        final, x["status"] = x["status"], "running"
        if "bench_leaves_setting" not in BUGS and not (final == "cancelled" and self.phase == "stopped"):
            x["step"] = "Putting the original setup back"
            for _ in range(3 if err else 1):
                with contextlib.suppress(Exception):
                    if not self.setup(pr, prof)[0]:
                        break
                time.sleep(1)
        x.update(status=final, step="")

    def history(self, q):
        now = time.time()
        a, b, n, met = float(q.get("from") or now - 3600), float(q.get("to") or now), int(q.get("points") or 300), q.get("metric") or "tps"
        w = max((b - a) / n, 1e-6)
        ser = []
        for mid in sorted({c["model"] for c in self.calls}):
            if q.get("model") not in (None, mid):
                continue
            pts, bins = [], {}
            for c in self.calls:
                if c["model"] == mid and a <= c["ts"] < b:
                    bins.setdefault(int((c["ts"] - a) / w), []).append(c)
            for i in range(n):
                cs = bins.get(i, [])
                v = [c["gen_tps"] for c in cs if c["gen_tps"]]
                val = {"tps": median(v), "calls": len(cs) or None, "ttft_p50": median([c["ttft_ms"] for c in cs if c["ttft_ms"]])}.get(met)
                pts.append({"t": a + i * w, "v": val if not (val is None and "gap_zero" in BUGS) else 0})
            ser.append({"name": mid, "model": mid, "unit": "tok/s", "points": pts})
        return {"ok": True, "from": a, "to": b, "bucket_s": w, "series": ser}

    def compare(self, a, b):
        ra, rb = [self.run_view(next(r for r in self.runs if r["id"] == int(i))) for i in (a, b)]
        rows = []
        for k, unit in (("calls", ""), ("out_tokens", "tokens"), ("prompt_tokens", "tokens"), ("reused_tokens", "tokens"), ("tps_p50", "tok/s")):
            x, y = ra["summary"][k], rb["summary"][k]
            rows.append({"label": k, "a": x, "b": y, "unit": unit, "change_pct": 100.0 * (y - x) / x if x and y is not None else None, "better": None})
        return {"ok": True, "a": ra, "b": rb, "rows": rows, "notes": []}


# ------------------------------------------------------------------ web

def serve(D):
    port = D.cfg["dashboard_port"]
    mine = ("http://127.0.0.1:%d" % port, "http://localhost:%d" % port)

    class Web(H):
        def gate(self, api):
            o = self.headers.get("Origin")
            bad = self.headers.get("Host") not in (mine[0][7:], mine[1][7:]) or (o and o not in mine and "origin_ok" not in BUGS) or (api and self.command == "POST" and self.headers.get("X-Llama-Dash") != "1")
            if bad:
                self.body() if self.command == "POST" else None
                self.send(403, {"ok": False, "error": "forbidden"})
            return not bad

        def do_GET(self):
            p, q = self.q()
            if not self.gate(True):
                return
            if p == "/":
                import standin_page
                csp = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; connect-src 'self'"
                return self.send(200, standin_page.page(BUGS)[0].encode(), ctype="text/html; charset=utf-8", extra={"Content-Security-Policy": csp})
            if p in ("/page.js", "/page.css"):
                import standin_page
                return self.send(200, standin_page.page(BUGS)[1 if p.endswith("js") else 2].encode(), ctype="text/javascript" if p.endswith("js") else "text/css")
            if p == "/classic":
                import standin_page
                with open(standin_page.DESIGN, "rb") as fh:
                    return self.send(200, fh.read(), ctype="text/html; charset=utf-8")
            if p == "/api/events":
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Connection", "close")
                self.end_headers()
                self.close_connection = True
                with contextlib.suppress(OSError):
                    while True:
                        self.wfile.write(b"event: state\ndata: " + json.dumps(D.snap).encode() + b"\n\n")
                        self.wfile.flush()
                        with D.beat:
                            D.beat.wait(2)
                return
            if p.startswith("/gw/"):
                return self.gateway()
            m = re.fullmatch(r"/api/runs/(\d+)(/report)?", p)
            if m:
                r = next((r for r in D.runs if r["id"] == int(m.group(1))), None)
                if not r:
                    return self.send(404, {"ok": False, "error": "no such run"})
                D.read_calls()
                return self.send(200, D.report(r["id"]).encode(), ctype="text/html; charset=utf-8") if m.group(2) else self.send(200, {"ok": True, "run": D.run_view(r)})
            if p == "/api/lease":
                x = next((x for x in D.leases if x["id"] == q.get("id")), None)
                return self.send(200, {"ok": True, "lease": D.public(x)}) if x else self.send(404, {"ok": False, "error": "no such lease"})
            if p == "/api/profiles":
                try:
                    with open(D.p("profiles.json")) as fh:
                        d = json.load(fh)
                except (OSError, ValueError):
                    d = {}
                return self.send(200, {"ok": True, "error": None, "profiles": d, "active": (D.active or {}).get("name")})
            if p == "/api/calls":
                n = int(q["n"]) if q.get("n", "").isdigit() else 200
                cs = [c for c in D.calls if all(q.get(k) in (None, str(c[f])) for k, f in (("project", "project"), ("model", "model"), ("status", "status"), ("run", "run_id"))) and c["id"] < int(q.get("before") or 1e15)]
                return self.send(200, {"ok": True, "calls": cs[-max(1, min(5000, n)):]})
            if p == "/api/runs":
                return self.send(200, {"ok": True, "runs": [D.run_view(r) for r in reversed(D.runs) if q.get("project") in (None, r["project"])][:int(q.get("n") or 50)]})
            if p == "/api/reuse":
                ms = []
                for mid in sorted({c["model"] for c in D.calls}):
                    cs = [c for c in D.calls if c["tokens_known"] and c["model"] == mid and q.get("project") in (None, c["project"]) and c["status"] != "rejected"]
                    a, b = sum(c["prompt_tokens"] for c in cs), sum(c["reused_tokens"] for c in cs)
                    if cs:
                        ms.append({"model": mid, "calls": len(cs), "prompt_tokens": a, "reused_tokens": b, "reuse_pct": 100.0 * b / (a + b), "advice": "ok"})
                return self.send(200, {"ok": True, "models": ms})
            f = {"/api/state": lambda: D.snap, "/api/ping": lambda: {"ok": True, "app": "llama-dashboard", "version": "0.9.0"}, "/api/profile/ready": lambda: D.readiness(q.get("name")), "/api/bench": lambda: {"ok": True, "bench": D.bench},
                 "/api/projects": lambda: {"ok": True, "projects": D.projects()}, "/api/history": lambda: (slowly(D.history, q) if "slow_history" in BUGS else D.history(q)) if q.get("metric") else {"ok": True, "now": time.time(), "seconds": 900, "models": {k: v for k, v in D.live.items() if any(m["id"] == k and m["status"] == "loaded" for m in D.models)}}, "/api/runs/compare": lambda: D.compare(q["a"], q["b"])}.get(p)
            self.send(200, f()) if f else self.send(404, {"ok": False, "error": "not found"})

        def do_POST(self):
            p, _ = self.q()
            gw = p.startswith("/gw/")
            if not self.gate(not gw):
                return
            b = self.body()
            if gw:
                return self.gateway()
            try:
                b = json.loads(self.raw or b"{}")
            except ValueError:
                b = None
            if not isinstance(b, dict):
                return self.send(400, {"ok": False, "error": "bad request body"})
            try:
                D.events.append([time.strftime("%H:%M:%S"), "%s %s" % (p[5:].replace("/", " "), b.get("model") or b.get("name") or "")])
                code, r = self.action(p, b)
            except Cancelled:
                code, r = 200, {"ok": False, "error": "It was stopped."}
            D.poke()
            self.send(code, r)

        def action(self, p, b):
            conf = b.get("confirm") if isinstance(b.get("confirm"), str) else b.get("confirm") is True
            need = {"/api/models/load": "model", "/api/models/unload": "model", "/api/models/settings": "model", "/api/profile/apply": "name"}.get(p)
            if need and (not isinstance(b.get(need), str) or not b[need]):
                return 400, {"ok": False, "error": need + " is required"}
            if p == "/api/watched/stop" and not isinstance(b.get("port"), int):
                return 400, {"ok": False, "error": "port is required"}
            if p in ("/api/server/stop", "/api/models/load", "/api/models/unload", "/api/models/unload-all") or (p == "/api/models/settings" and any(m["id"] == b["model"] and m["status"] == "loaded" for m in D.models)):
                c = D.conflict(conf, strict=False)
                if c:
                    return c
                h = D.holder()
                if p == "/api/server/stop" and "stop_forgets" not in BUGS:
                    with D.mu:
                        for x in D.leases:
                            if x["status"] == "queued" or (x["status"] == "needs_allow" and not x["allowed"]):
                                x.update(held=True, status="needs_allow")
                if h and p == "/api/server/stop":
                    D.take("The user pressed Stop.")
                    if "restart_after_stop" in BUGS:
                        threading.Timer(3, D.start).start()
                elif h and not h["implicit"] and p != "/api/models/settings":
                    D.take("The user changed the loaded models.")
            if p == "/api/server/start":
                for x in D.leases:
                    if x.pop("held", None) and x["status"] == "needs_allow":
                        x["status"] = "queued"
                return 200, D.start()
            if p == "/api/server/stop":
                return 200, D.stop()
            if p == "/api/models/load":
                return 200, D.load(b["model"])
            if p == "/api/models/unload":
                return 200, D.unload(b["model"])
            if p == "/api/models/unload-all":
                rs = [D.unload(m["id"]) for m in D.models if m["status"] in ("loaded", "loading")] if D.phase == "running" else [D.unload("")]
                return 200, next((r for r in rs if not r["ok"]), {"ok": True, "count": len(rs)})
            if p == "/api/models/settings":
                return 200, D.settings(b["model"], b.get("ctx"), b.get("slots"), b.get("reload", True))
            if p == "/api/models/rescan":
                return 200, D.rescan()
            if p == "/api/profile/apply":
                r = D.apply(b["name"], conf)
                return r
            if p == "/api/watched/stop":
                port = b["port"]
                if not any(port in v["ports"] for v in D.groups().values()):
                    return 200, {"ok": False, "error": "Port %d is not a watched port." % port}
                pid = listeners().get(port)
                if not pid:
                    return 200, {"ok": True, "already": True}
                if not is_llama(pid):
                    return 200, {"ok": False, "error": "Port %d belongs to something that is not llama-server. Left alone." % port}
                kill(pid)
                while port_open(port):
                    time.sleep(0.05)
                return 200, {"ok": True, "already": False}
            if p == "/api/projects/import":
                f = D.p("projects", "imported.toml")
                if os.path.exists(f):
                    return 200, {"ok": False, "error": "imported.toml already exists"}
                import_profiles(D.dir)
                return 200, {"ok": True}
            if p == "/api/lease":
                return 200, D.lease_ask(b)
            if p.startswith("/api/lease/"):
                x, what = next((x for x in D.leases if x["id"] == b.get("id")), None), p.rsplit("/", 1)[1]
                if not x:
                    return 404, {"ok": False, "error": "no such lease"}
                if what == "renew":
                    x["renewed"] = time.time()
                    return 200, {"ok": x["status"] not in OVER, "lease": D.public(x)}
                if x["status"] not in OVER:
                    if what == "allow":
                        x.update(allowed=True, status="queued")
                    elif what == "deny":
                        D.end_lease(x, "refused", "The user said no.")
                    else:
                        D.end_lease(x, "released", "")
                    D.tick()
                return 200, {"ok": True, "lease": D.public(x)}
            if p == "/api/fit":
                return 200, D.fit(b)
            if p == "/api/probe":
                return 200, D.probe(b)
            if p == "/api/bench/cancel":
                D.bench_stop = True
                D.epoch += 1
                return 200, {"ok": True}
            if p == "/api/bench/start":
                hit = D.resolve(str(b.get("profile")), b.get("project"))
                if isinstance(hit, str):
                    return 200, {"ok": False, "error": hit}
                known = ("ctx", "slots", "cache-type", "cache-type-k", "cache-type-v", "spec-type")
                if "bench_anything" not in BUGS and any(t.get("setting") not in known or "\n" in str(t.get("value")) for t in b.get("tests") or []):
                    return 200, {"ok": False, "error": "A speed test cannot change that setting."}
                h = D.holder()
                c = D.conflict(conf) if h and h["project"] != b.get("project") else None
                if c:
                    return c
                if h and h["project"] != b.get("project"):
                    D.take("The user started a speed test.")
                D.bench_stop = False
                D.bench = {"id": 1 + ((D.bench or {}).get("id") or 0), "status": "running", "project": b["project"], "profile": b["profile"], "model": b["model"], "step": "", "done": 0, "total": 0, "results": [], "advice": "", "recommended": None, "keep": "", "keep_where": "", "error": None}
                threading.Thread(target=D.bench_run, args=(*hit, b), daemon=True).start()
                return 200, {"ok": True, "bench": D.bench}
            return 404, {"ok": False, "error": "not found"}

        def gateway(self):
            path, plain = self.path, urllib.parse.unquote(urllib.parse.unquote(self.path)).replace("\\", "/")
            if any(x in (".", "..") for x in plain.split("/")):
                if "gw_dotdot" not in BUGS:
                    return self.send(400, {"ok": False, "error": "bad path"})
                parts = []
                for x in plain.split("/")[3:]:
                    parts = parts[:-1] if x == ".." else parts + [x] if x != "." else parts
                path = "/gw/" + plain.split("/")[2] + "/v1/\0" + "/" + "/".join(parts)
            m = re.fullmatch(r"/gw/([^/]+)(/v1/.*)", path, re.S)
            if not m or not any(x["id"] == m.group(1) for x in D.projects()):
                return self.send(404, {"ok": False, "error": "unknown project"})
            h = D.holder()
            if not h or h["project"] != m.group(1) or h["status"] != "active":
                return self.send(409, {"ok": False, "error": "project %s does not hold the lease" % m.group(1)})
            raw, t0 = getattr(self, "raw", None), time.time()
            mid = None
            if raw:
                d = json.loads(raw)
                mid = (D.active or {}).get("roles", {}).get(d.get("model"), d.get("model"))
                if mid != d.get("model"):
                    raw = json.dumps(dict(d, model=mid)).encode()
            c = http.client.HTTPConnection("127.0.0.1", D.cfg["router_port"], timeout=300)
            try:
                c.request(self.command, m.group(2).split("\0")[-1], raw, {"Content-Type": "application/json"})
                box = []
                th = threading.Thread(target=lambda: box.append(c.getresponse()), daemon=True)
                th.start()
                while th.is_alive():
                    th.join(0.03)
                    if th.is_alive() and self.gone():
                        c.sock.shutdown(socket.SHUT_RDWR)
                        self.close_connection = True
                        return
                r = box[0]
            except (OSError, IndexError, http.client.HTTPException):
                return self.send(502, {"ok": False, "error": "llama-server does not answer"})
            task = r.getheader("X-Fake-Task")
            info = {"project": m.group(1), "ttft": None}
            if task and mid:
                D.gw[(mid, int(task))] = info
            self.send_response(r.status)
            for k, v in r.getheaders():
                self.send_header(k, v)
            self.end_headers()
            ch = r.getheader("Transfer-Encoding")
            try:
                while True:
                    b = r.read1(65536)
                    if not b:
                        break
                    info["ttft"] = info["ttft"] or (time.time() - t0) * 1e3
                    if "gw_alters" in BUGS:
                        b = b.replace(b'"object"', b'"Object"')
                    self.wfile.write(b"%x\r\n%s\r\n" % (len(b), b) if ch else b)
                    self.wfile.flush()
                if ch:
                    self.wfile.write(b"0\r\n\r\n")
            except OSError:
                self.close_connection = True
            finally:
                with contextlib.suppress(Exception):
                    c.sock.shutdown(socket.SHUT_RDWR)
                c.close()

    return Server(("127.0.0.1", port), Web)


def import_profiles(d):
    with open(os.path.join(d, "profiles.json")) as fh:
        ps = json.load(fh)
    out = ['name = "Imported"']
    for n, v in ps.items():
        out += ["", "[profile.%s]" % n, "description = %s" % json.dumps(v.get("description", "")), "models = ["]
        out += ["  { %s }," % ", ".join("%s = %s" % (k, json.dumps(m[k])) for k in ("id", "role", "ctx", "slots") if k in m) for m in v["models"]] + ["]"]
    os.makedirs(os.path.join(d, "projects"), exist_ok=True)
    with open(os.path.join(d, "projects", "imported.toml"), "w") as fh:
        fh.write("\n".join(out) + "\n")


def main(argv):
    if "--version" in argv:
        print("llama-dash 0.9.0")
        return
    d = argv[argv.index("--dir") + 1]
    if "import" in argv:
        if os.path.exists(os.path.join(d, "projects", "imported.toml")):
            print("imported.toml already exists")
            sys.exit(1)
        return import_profiles(d)
    with open(os.path.join(d, "config.json")) as fh:
        port = json.load(fh)["dashboard_port"]
    if port_open(port):
        st, o = http_json("GET", "http://127.0.0.1:%d/api/ping" % port)
        if isinstance(o, dict) and o.get("app") == "llama-dashboard":
            print("The dashboard is already running")
            return
        print("The port is in use by another program")
        sys.exit(2)
    D = Dash(d)
    D.poll()
    srv = serve(D)
    if "kills_on_exit" in BUGS:
        signal.signal(signal.SIGTERM, lambda *a: (kill(D.pid), os._exit(0)))

    def loop(fn, every):
        while True:
            t = time.time()
            try:
                fn()
            except Exception as e:  # noqa: BLE001
                print("loop:", repr(e), flush=True)
            time.sleep(max(0.02, every - (time.time() - t)))
    for fn, every in ((D.poll, 1.0), (D.tick, 0.15), (D.read_calls, 0.2)):
        threading.Thread(target=loop, args=(fn, every), daemon=True).start()
    srv.serve_forever()
