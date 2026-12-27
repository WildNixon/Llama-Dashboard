"""End-to-end reliability suite for the llama dashboard.

Runs a second launcher on its own ports and data folder (test_data), so it
does not disturb a dashboard that is already open. Uses the real llama-server
and real (small) models.

    python test_dashboard.py            one run
    python test_dashboard.py --runs 10  ten consecutive runs
"""
import argparse
import json
import os
import shutil
import socket
import subprocess
import sys
import threading
import time
import traceback
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import launcher as L  # noqa: E402  (reuse its process helpers)

TD = os.path.join(HERE, "test_data")
DASH_PORT, ROUTER_PORT, W1, W2 = 8781, 8081, 18093, 18094
DASH = f"http://127.0.0.1:{DASH_PORT}"
ROUTER = f"http://127.0.0.1:{ROUTER_PORT}"
EXE = L.DEFAULT_CONFIG["server_exe"]
MODELS = L.DEFAULT_CONFIG["models_dir"]
A, B, C = "LFM2-1.2B-Q4_K_M", "qwen2.5-1.5b-instruct-q4_k_m", "Qwen2.5-VL-3B-Instruct-Q4_K_M"
NOWIN = 0x08000000
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))


class Fail(Exception):
    pass


def check(cond, msg):
    if not cond:
        raise Fail(msg)


def req(method, url, body=None, headers=None, timeout=60):
    h = {"Content-Type": "application/json"}
    h.update(headers or {})
    data = json.dumps(body).encode() if body is not None else (b"{}" if method == "POST" else None)
    r = urllib.request.Request(url, data=data, method=method, headers=h)
    try:
        with opener.open(r, timeout=timeout) as resp:
            return resp.status, json.loads(resp.read().decode())
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.loads(e.read().decode())
        except Exception:
            return e.code, None
    except Exception:
        return 0, None


def api(path, body=None, timeout=90):
    st, obj = req("POST", DASH + path, body, {"X-Llama-Dash": "1"}, timeout)
    check(obj is not None, f"{path}: no JSON (http {st})")
    return obj


def state():
    st, obj = req("GET", DASH + "/api/state", timeout=10)
    check(st == 200 and obj and obj.get("ready"), "state not available")
    return obj


def model(s, mid):
    for m in s["models"]:
        if m["id"] == mid:
            return m
    raise Fail(f"model {mid} not in state")


def wait_for(fn, timeout, what, interval=0.2):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            last = fn()
            if last:
                return last
        except Fail:
            pass
        time.sleep(interval)
    raise Fail(f"timed out after {timeout}s waiting for: {what}")


def wait_status(mid, status, timeout=90):
    return wait_for(lambda: model(state(), mid)["status"] == status, timeout, f"{mid} -> {status}")


def vram():
    r = subprocess.run(["nvidia-smi", "--query-gpu=memory.used", "--format=csv,noheader,nounits"],
                       capture_output=True, text=True, timeout=10, creationflags=NOWIN)
    return float(r.stdout.strip().splitlines()[0])


def llama_pids():
    return {p for p, (_, n) in L.processes().items() if n == L.EXE_NAME}


def generate(base, mid=None, n=3000):
    """Blocking streamed completion that always produces n tokens."""
    body = {"prompt": "Once upon a time", "n_predict": n, "ignore_eos": True, "stream": True}
    if mid:
        body["model"] = mid
    r = urllib.request.Request(base + "/completion", data=json.dumps(body).encode(), method="POST",
                               headers={"Content-Type": "application/json"})
    with opener.open(r, timeout=180) as resp:
        while resp.read(65536):
            pass


class Ctx:
    def __init__(self):
        self.launcher = None
        self.extra = []       # other subprocesses to clean up
        self.socks = []
        self.baseline = set()

    def start_launcher(self):
        out = open(os.path.join(TD, "launcher.out"), "ab")
        self.launcher = subprocess.Popen([sys.executable, os.path.join(HERE, "launcher.py"), "--dir", TD],
                                         stdout=out, stderr=subprocess.STDOUT, creationflags=NOWIN)
        out.close()
        wait_for(lambda: req("GET", DASH + "/api/ping", timeout=2)[0] == 200, 20, "launcher up")
        wait_for(lambda: state()["ready"], 10, "first state")

    def stop_launcher(self):
        if self.launcher and self.launcher.poll() is None:
            self.launcher.kill()
            self.launcher.wait(10)
        self.launcher = None
        wait_for(lambda: not L.port_open("127.0.0.1", DASH_PORT), 10, "launcher port free")

    def listen(self, port):
        s = socket.socket()
        s.bind(("127.0.0.1", port))
        s.listen(5)
        self.socks.append(s)
        return s

    def cleanup(self):
        for s in self.socks:
            try:
                s.close()
            except Exception:
                pass
        self.socks = []
        try:
            if self.launcher and self.launcher.poll() is None:
                try:
                    api("/api/server/stop", timeout=40)
                except Exception:
                    pass
            self.stop_launcher()
        except Exception:
            pass
        for p in self.extra:
            if p.poll() is None:
                L.kill_pid(p.pid)
        self.extra = []
        for pid in llama_pids() - self.baseline:
            L.kill_pid(pid)


def setup():
    if os.path.isdir(TD):
        shutil.rmtree(TD)
    os.makedirs(os.path.join(TD, "models"))
    cfg = dict(L.DEFAULT_CONFIG)
    cfg.update({"router_port": ROUTER_PORT, "dashboard_port": DASH_PORT,
                "models_dir": os.path.join(TD, "models"),
                "watch_ports": [W1, W2], "watch_names": {str(W1): "sim", str(W2): "other"}})
    with open(os.path.join(TD, "config.json"), "w") as f:
        json.dump(cfg, f, indent=2)
    ini = ["version = 1", "", "[*]", "n-gpu-layers = 99", "c = 8192", ""]
    for mid in (A, B):
        ini += [f"[{mid}]", f"model = {os.path.join(MODELS, mid + '.gguf')}", ""]
    ini += [f"[{C}]", f"model = {os.path.join(MODELS, C + '.gguf')}",
            f"mmproj = {os.path.join(MODELS, 'mmproj-Qwen2.5-VL-3B-Instruct-f16.gguf')}", "",
            "[missing-model]", f"model = {os.path.join(MODELS, 'does-not-exist.gguf')}", ""]
    with open(os.path.join(TD, "models.ini"), "w") as f:
        f.write("\n".join(ini))
    profiles = {
        "small": {"description": "two small models", "refuse_if_shiro_running": True,
                  "models": [{"id": A, "role": "writer", "ctx": 4096, "slots": 1},
                             {"id": B, "role": "grader", "ctx": 6144, "slots": 2}]},
        "small2": {"description": "other settings",
                   "models": [{"id": A, "ctx": 8192, "slots": 1}, {"id": C, "ctx": 4096, "slots": 1}]},
        "bad": {"models": [{"id": "no-such-model"}]},
        "broken": {"models": [{"id": A}, {"id": "missing-model"}]},
    }
    with open(os.path.join(TD, "profiles.json"), "w") as f:
        json.dump(profiles, f)


# ------------------------------------------------------------------- tests

def t00_stopped_state(c):
    s = state()
    check(s["server"]["phase"] == "stopped", f"phase {s['server']['phase']}")
    ids = [m["id"] for m in s["models"]]
    check(set(ids) == {A, B, C, "missing-model"}, f"models listed while stopped: {ids}")
    check(model(s, "missing-model")["missing"], "missing file not flagged")
    check(model(s, C)["vision"], "vision flag missing")
    r = api("/api/models/load", {"model": A})
    check(not r["ok"] and "not running" in r["error"], f"load while stopped: {r}")
    r = api("/api/server/stop")
    check(r["ok"] and r.get("already"), f"stop while stopped: {r}")


def t01_security(c):
    st, _ = req("POST", DASH + "/api/server/start")
    check(st == 403, f"POST without header gave {st}")
    st, _ = req("POST", DASH + "/api/server/start", headers={"X-Llama-Dash": "1", "Origin": "http://evil.example"})
    check(st == 403, f"POST with foreign origin gave {st}")
    st, _ = req("GET", DASH + "/api/state", headers={"Host": "evil.example"})
    check(st == 403, f"GET with foreign host gave {st}")
    check(state()["server"]["phase"] == "stopped", "server started by a forbidden request")


def t02_start(c):
    r = api("/api/server/start")
    check(r["ok"] and not r.get("already"), f"start: {r}")
    s = state()
    check(s["server"]["phase"] == "running" and s["server"]["pid"] == r["pid"], f"state {s['server']}")
    check(req("GET", ROUTER + "/health", timeout=5)[0] == 200, "router health")
    c.pid = r["pid"]


def t03_start_idempotent(c):
    res = []
    ts = [threading.Thread(target=lambda: res.append(api("/api/server/start"))) for _ in range(3)]
    [t.start() for t in ts]
    [t.join() for t in ts]
    check(all(r["ok"] and r.get("already") and r["pid"] == c.pid for r in res), f"repeat start: {res}")
    routers = [p for p in llama_pids() - c.baseline if L.processes()[p][0] not in llama_pids()]
    check(routers == [c.pid], f"router processes: {routers}")


def t04_load(c):
    c.v0 = vram()
    r = api("/api/models/load", {"model": A})
    check(r["ok"], f"load: {r}")
    wait_status(A, "loaded")
    s = state()
    m = model(s, A)
    check(m["stats"] and m["stats"]["slots_ok"] and len(m["stats"]["slots"]) >= 1, f"no slots: {m['stats']}")
    check(s["server"]["children"] == 1, f"children {s['server']['children']}")
    v = vram()
    check(v - c.v0 > 300, f"VRAM did not rise ({c.v0} -> {v})")
    r = api("/api/models/load", {"model": A})
    check(r["ok"] and r.get("already"), f"load twice: {r}")


def t05_activity(c):
    seen = {"busy": False, "tps": 0.0, "ctx": 0}
    t = threading.Thread(target=generate, args=(ROUTER, A))
    t.start()
    while t.is_alive():
        st = model(state(), A)["stats"]
        if st and st["busy"]:
            seen["busy"] = True
            seen["zero"] = seen.get("zero", 0) + (st["tps_live"] == 0)
            seen["tps"] = max(seen["tps"], st["tps_live"])
            seen["ctx"] = max([seen["ctx"]] + [x["ctx_used"] for x in st["slots"]])
        time.sleep(0.2)
    t.join()
    check(seen["busy"], "never saw a busy slot during generation")
    check(seen["tps"] > 1, f"live tokens/sec never above zero ({seen})")
    check(seen["ctx"] > 0, "context use never above zero")
    check(seen.get("zero", 0) == 0, f"busy readings that showed 0 tok/s: {seen}")
    st = wait_for(lambda: (lambda x: x if x and x["busy"] == 0 and x["tokens_out"] >= 3000 else None)(
        model(state(), A)["stats"]), 10, "idle again with token totals")
    check(st["tps_avg"] > 1, f"average tokens/sec {st['tps_avg']}")


def t06_watching_does_not_load(c):
    time.sleep(3)
    s = state()
    check(model(s, B)["status"] == "unloaded" and model(s, C)["status"] == "unloaded", "a model loaded by itself")
    check(s["server"]["children"] == 1, f"children {s['server']['children']}")


def t07_eviction_and_vision(c):
    check(api("/api/models/load", {"model": B})["ok"], "load B")
    wait_status(B, "loaded")
    check(model(state(), A)["status"] == "loaded", "A should still be loaded")
    check(api("/api/models/load", {"model": C})["ok"], "load C")
    wait_status(C, "loaded", 120)
    s = wait_for(lambda: (lambda x: x if sum(m["status"] == "loaded" for m in x["models"]) == 2
                          and not any(m["status"] in ("loading", "unloading") for m in x["models"]) else None)(state()),
                 30, "exactly two loaded after eviction")
    check(model(s, C)["vision"] and model(s, C)["stats"]["slots_ok"], "vision model stats")
    check(s["server"]["children"] == 2, f"children {s['server']['children']}")


def t08_unload(c):
    r = api("/api/models/unload", {"model": C})
    check(r["ok"], f"unload: {r}")
    check(model(state(), C)["status"] in ("unloading", "unloaded"), "status right after unload")
    wait_status(C, "unloaded", 40)
    r = api("/api/models/unload", {"model": C})
    check(r["ok"] and r.get("already"), f"unload twice: {r}")
    r = api("/api/models/unload-all")
    check(r["ok"], f"unload all: {r}")
    s = wait_for(lambda: (lambda x: x if all(m["status"] == "unloaded" for m in x["models"])
                          and x["server"]["children"] == 0 else None)(state()), 40, "everything unloaded")
    wait_for(lambda: vram() - c.v0 < 300, 15, "VRAM back near baseline")
    check(s["server"]["phase"] == "running", "server should still run")


def t09_bad_models(c):
    r = api("/api/models/load", {"model": "missing-model"})
    check(r["ok"], f"router accepts the load then fails: {r}")
    wait_status("missing-model", "failed", 30)
    r = api("/api/models/load", {"model": "no-such-id"})
    check(not r["ok"] and "models.ini" in r["error"], f"unknown id: {r}")
    st, _ = req("POST", DASH + "/api/models/load", {}, {"X-Llama-Dash": "1"})
    check(st == 400, f"missing model field gave {st}")
    s = state()
    check(s["server"]["phase"] == "running" and s["server"]["pid"] == c.pid, "server died on bad model")
    check(api("/api/models/load", {"model": A})["ok"], "good model after bad one")
    wait_status(A, "loaded")


def t10_crash_and_recover(c):
    kids = L.llama_children(c.pid)
    check(len(kids) == 1, f"children before kill: {kids}")
    L.kill_pid(c.pid, tree=False)
    s = wait_for(lambda: (lambda x: x if x["server"]["phase"] == "crashed" else None)(state()), 10, "crash detected")
    check(s["server"]["message"], "no crash message")
    wait_for(lambda: not any(L.is_llama(k) for k in kids), 10, "orphaned model processes gone")
    check(all(m["status"] == "unloaded" for m in s["models"]), "models should show unloaded after crash")
    r = api("/api/server/start")
    check(r["ok"] and not r.get("already") and r["pid"] != c.pid, f"restart: {r}")
    c.pid = r["pid"]
    check(state()["server"]["phase"] == "running", "not running after recovery")


def t11_launcher_restart_adopts(c):
    check(api("/api/models/load", {"model": A})["ok"], "load A")
    wait_status(A, "loaded")
    c.stop_launcher()
    check(L.is_llama(c.pid) and req("GET", ROUTER + "/health", timeout=5)[0] == 200, "router died with launcher")
    c.start_launcher()
    s = state()
    check(s["server"]["phase"] == "running" and s["server"]["pid"] == c.pid, f"not adopted: {s['server']}")
    check(model(s, A)["status"] == "loaded", "loaded model lost across launcher restart")
    p = subprocess.run([sys.executable, os.path.join(HERE, "launcher.py"), "--dir", TD],
                       capture_output=True, text=True, timeout=20, creationflags=NOWIN)
    check(p.returncode == 0 and "already running" in p.stdout, f"second launcher: {p.returncode} {p.stdout!r}")


def t12_watched(c):
    sim = subprocess.Popen([EXE, "-m", os.path.join(MODELS, A + ".gguf"), "--host", "127.0.0.1",
                            "--port", str(W1), "-c", "4096", "-ngl", "99", "--no-webui"],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=NOWIN)
    c.extra.append(sim)

    def w(port):
        return next(x for x in state()["watched"] if x["port"] == port)
    e = wait_for(lambda: (lambda x: x if x["up"] and x["llama"] and x["model"] and x["stats"]
                          and x["stats"]["slots_ok"] else None)(w(W1)), 60, "watched server visible")
    check(e["model"] == A + ".gguf" and e["pid"] == sim.pid and e["name"] == "sim", f"watched entry {e}")
    seen = False
    t = threading.Thread(target=generate, args=(f"http://127.0.0.1:{W1}", None))
    t.start()
    while t.is_alive():
        st = w(W1)["stats"]
        seen = seen or bool(st and st["busy"] and st["tps_live"] > 1)
        time.sleep(0.2)
    t.join()
    check(seen, "never saw the watched server generating")
    c.listen(W2)
    e = wait_for(lambda: (lambda x: x if x["up"] else None)(w(W2)), 10, "foreign listener visible")
    check(not e["llama"], f"foreign listener marked as llama: {e}")
    r = api("/api/watched/stop", {"port": W2})
    check(not r["ok"] and "not llama-server" in r["error"], f"stop of foreign program: {r}")
    check(L.port_open("127.0.0.1", W2), "foreign listener was killed")
    r = api("/api/watched/stop", {"port": ROUTER_PORT})
    check(not r["ok"], f"stop of unwatched port: {r}")
    r = api("/api/watched/stop", {"port": W1})
    check(r["ok"] and not r.get("already"), f"stop watched: {r}")
    check(sim.poll() is not None or not L.is_llama(sim.pid), "watched server still alive")
    wait_for(lambda: not w(W1)["up"], 10, "watched server shown as off")
    r = api("/api/watched/stop", {"port": W1})
    check(r["ok"] and r.get("already"), f"stop watched twice: {r}")
    s = state()
    check(s["server"]["phase"] == "running" and s["server"]["pid"] == c.pid, "own server affected")


def t13_rescan(c):
    new = os.path.join(TD, "models", "brand-new-model.gguf")
    open(new, "wb").close()
    r = api("/api/models/rescan")
    check(r["ok"] and r["added"] == ["brand-new-model"], f"rescan: {r}")
    r = api("/api/models/rescan")
    check(r["ok"] and r["added"] == [], f"second rescan: {r}")
    with open(os.path.join(TD, "models.ini")) as f:
        check(f.read().count("[brand-new-model]") == 1, "section count in models.ini")


def t14_stop(c):
    check(api("/api/models/load", {"model": B})["ok"], "load B")
    wait_status(B, "loaded")
    kids = L.llama_children(c.pid)
    check(len(kids) == 2, f"children before stop: {kids}")
    r = api("/api/server/stop")
    check(r["ok"] and not r.get("already"), f"stop: {r}")
    check(not any(L.is_llama(p) for p in [c.pid] + kids), "processes left after stop")
    check(not L.port_open("127.0.0.1", ROUTER_PORT), "router port still open")
    s = state()
    check(s["server"]["phase"] == "stopped" and all(m["status"] == "unloaded" for m in s["models"]), "state after stop")
    r = api("/api/server/stop")
    check(r["ok"] and r.get("already"), f"stop twice: {r}")


def t15_port_conflict(c):
    c.listen(ROUTER_PORT)
    t = time.time()
    r = api("/api/server/start")
    check(not r["ok"] and "in use" in r["error"], f"start on busy port: {r}")
    check(time.time() - t < 8, "port conflict took too long")
    check(state()["server"]["phase"] == "stopped", "phase after port conflict")
    c.socks.pop().close()
    time.sleep(0.5)


def t16_bad_exe_then_final_cycle(c):
    cfgp = os.path.join(TD, "config.json")
    with open(cfgp) as f:
        cfg = json.load(f)
    good = cfg["server_exe"]
    cfg["server_exe"] = good + ".nope"
    with open(cfgp, "w") as f:
        json.dump(cfg, f)
    c.stop_launcher()
    c.start_launcher()
    r = api("/api/server/start")
    check(not r["ok"] and "not found" in r["error"], f"bad exe: {r}")
    cfg["server_exe"] = good
    with open(cfgp, "w") as f:
        json.dump(cfg, f)
    c.stop_launcher()
    c.start_launcher()
    for _ in range(3):   # rapid start/stop cycles
        r = api("/api/server/start")
        check(r["ok"], f"cycle start: {r}")
        r = api("/api/server/stop")
        check(r["ok"], f"cycle stop: {r}")
    check(state()["server"]["phase"] == "stopped", "phase after cycles")


def get(path):
    st, obj = req("GET", DASH + path, timeout=30)
    check(st == 200 and obj is not None, f"GET {path} gave {st}")
    return obj


def rec_model(rec, mid):
    return next(m for m in rec["models"] if m["id"] == mid)


def t17_profiles(c):
    p = get("/api/profiles")
    check(set(p["profiles"]) == {"small", "small2", "bad", "broken"} and p["active"] is None, f"profiles: {p}")
    r = api("/api/profile/apply", {"name": "nope"})
    check(not r["ok"] and "no profile" in r["error"], f"unknown profile: {r}")
    r = api("/api/profile/apply", {"name": "bad"})
    check(not r["ok"] and "models.ini" in r["error"], f"bad profile: {r}")
    r = api("/api/profile/apply", {"name": "broken"})
    check(not r["ok"] and "missing" in r["error"], f"profile with missing file: {r}")
    check(state()["server"]["phase"] == "stopped", "a refused profile changed the server")

    r = api("/api/profile/apply", {"name": "small"}, timeout=400)
    check(r["ok"] and r["restarted"], f"apply small: {r.get('error')}")
    rec = r["record"]
    s = state()
    pid = s["server"]["pid"]
    check(rec["ready"] and rec["server"]["pid"] == pid and rec["server"]["pid_is_listener"], f"record server {rec['server']}")
    check(L.listeners().get(ROUTER_PORT) == pid, "state pid is not the listener")
    a, b = rec_model(rec, A), rec_model(rec, B)
    check((a["ctx"], a["slots"], b["ctx"], b["slots"]) == (4096, 1, 6144, 2), f"ctx/slots {a['ctx']} {a['slots']} {b['ctx']} {b['slots']}")
    check(a["role"] == "writer" and a["size_bytes"] > 1e8 and a["listed_in_v1_models"], "record model fields")
    check(a["vram_dedicated_mib"] is not None and a["vram_dedicated_mib"] > 300, f"per-model VRAM {a['vram_dedicated_mib']}")
    check(rec["server"]["build"] and rec["server"]["command"] and rec["gpu"]["free_mib"] > 0, "record build/command/gpu")
    check(os.path.isfile(rec["file"]) and os.path.isfile(os.path.join(TD, "logs", "last_profile_apply.json")), "record files")
    check(s["profile"]["active"] == "small" and s["profile"]["check"]["ready"], f"state profile {s['profile']}")
    st, v1 = req("GET", ROUTER + "/v1/models", timeout=5)
    check({A, B} <= {m["id"] for m in v1["data"]}, "/v1/models ids")

    time.sleep(1.5)                      # let the poller take its baseline
    generate(ROUTER, A, 300)
    call = wait_for(lambda: next((x for x in state()["calls"] if x["model"] == A and x["out_tokens"] == 300), None), 10, "call recorded")
    check(call["out_tokens"] == 300 and call["gen_s"] > 0 and call["gen_tps"] > 1 and call["profile"] == "small",
          f"call entry {call}")
    check(any(x["model"] == A and x["out_tokens"] == 300 for x in get("/api/calls")["calls"]), "/api/calls")

    r = api("/api/profile/apply", {"name": "small"}, timeout=400)
    check(r["ok"] and not r["restarted"] and r["record"]["server"]["pid"] == pid, f"re-apply: {r.get('error')}")
    check(api("/api/models/load", {"model": C})["ok"], "load C by hand")
    wait_status(C, "loaded", 120)
    r = api("/api/profile/apply", {"name": "small"}, timeout=400)
    check(r["ok"] and not r["restarted"], f"apply after drift: {r.get('error')}")
    s = state()
    check(model(s, C)["status"] == "unloaded" and model(s, A)["status"] == "loaded"
          and model(s, B)["status"] == "loaded", "profile not restored after drift")

    r = api("/api/profile/apply", {"name": "small2"}, timeout=400)
    check(r["ok"] and r["restarted"], f"apply small2: {r.get('error')}")
    s = state()
    pid2 = s["server"]["pid"]
    check(pid2 != pid and L.listeners().get(ROUTER_PORT) == pid2 and r["record"]["server"]["pid"] == pid2,
          "pid not accurate after profile restart")
    check(not L.is_llama(pid), "old server still alive after profile restart")
    check(rec_model(r["record"], A)["ctx"] == 8192 and rec_model(r["record"], C)["ctx"] == 4096, "small2 ctx")
    check(get("/api/profile/ready")["ready"], "ready check of the active profile")
    other = get("/api/profile/ready?name=small")
    check(not other["ready"] and other["problems"], "ready check of an inactive profile")

    sim = subprocess.Popen([EXE, "-m", os.path.join(MODELS, B + ".gguf"), "--host", "127.0.0.1",
                            "--port", str(W1), "-c", "2048", "-ngl", "0", "--no-webui"],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=NOWIN)
    c.extra.append(sim)
    wait_for(lambda: L.port_open("127.0.0.1", W1), 30, "fleet stand-in up")
    r = api("/api/profile/apply", {"name": "small"})
    check(not r["ok"] and "GPU to itself" in r["error"], f"apply with fleet server up: {r}")
    s = state()
    check(s["server"]["pid"] == pid2 and s["profile"]["active"] == "small2", "refused apply changed the server")
    check(any("sharing the GPU" in w for w in get("/api/profile/ready")["warnings"]), "no sharing warning")
    L.kill_pid(sim.pid)
    wait_for(lambda: not L.port_open("127.0.0.1", W1), 10, "fleet stand-in gone")

    c.stop_launcher()
    c.start_launcher()
    s = state()
    check(s["server"]["pid"] == pid2 and s["profile"]["active"] == "small2", "profile lost across launcher restart")
    check(get("/api/profile/ready")["ready"], "ready after launcher restart")
    check(api("/api/server/stop")["ok"], "stop")
    check(state()["profile"]["active"] is None, "profile still active after stop")
    check(api("/api/server/start")["ok"], "plain start")
    check(state()["profile"]["active"] is None, "plain start should not have a profile")
    check(not get("/api/profile/ready")["ready"], "ready without a profile")
    check(api("/api/server/stop")["ok"], "final stop")


def real_slots(mid):
    st, slots = req("GET", ROUTER + "/slots?model=" + urllib.request.quote(mid, safe="") + "&autoload=false", timeout=5)
    check(st == 200 and isinstance(slots, list), f"slots of {mid}: {st}")
    return [x["n_ctx"] for x in slots]


def ini_block(mid):
    with open(os.path.join(TD, "models.ini"), encoding="utf-8") as f:
        text = f.read()
    part = text.split(f"[{mid}]", 1)[1]
    return part.split("\n[", 1)[0]


def settings(mid, ctx, slots, timeout=400):
    return api("/api/models/settings", {"model": mid, "ctx": ctx, "slots": slots}, timeout=timeout)


def t18_settings(c):
    check(state()["server"]["phase"] == "stopped", "server should be stopped")
    r = settings(A, 2048, 2)
    check(r["ok"] and r["applied"] is False, f"save while stopped: {r}")
    m = model(state(), A)
    check((m["ctx"], m["slots_conf"]) == (2048, 2), f"state after save: {m['ctx']} {m['slots_conf']}")
    blk = ini_block(A)
    check("c = 4096" in blk and "parallel = 2" in blk and "model = " in blk and blk.count("c = ") == 1,
          f"models.ini block: {blk!r}")
    for bad in ((A, 100, 1), (A, 4096, 99), (A, 4096, "x"), ("no-such", 4096, 1)):
        r = settings(*bad)
        check(not r["ok"], f"bad settings {bad} accepted: {r}")
    st, _ = req("POST", DASH + "/api/models/settings", {"ctx": 4096}, {"X-Llama-Dash": "1"})
    check(st == 400, f"missing model gave {st}")

    r = settings("*", 4096, "auto")
    check(r["ok"], f"defaults: {r}")
    s = state()
    check(s["defaults"] == {"ctx": 4096, "slots": None}, f"defaults state {s['defaults']}")
    check((model(s, B)["ctx"], model(s, B)["slots_conf"]) == (4096, None), "B should follow the defaults")
    check((model(s, A)["ctx"], model(s, A)["slots_conf"]) == (2048, 2), "A keeps its own settings")

    check(api("/api/server/start")["ok"], "start")
    for mid in (A, B):
        check(api("/api/models/load", {"model": mid})["ok"], f"load {mid}")
    wait_status(A, "loaded")
    wait_status(B, "loaded")
    check(real_slots(A) == [2048, 2048], f"A real slots {real_slots(A)}")
    check(real_slots(B) == [4096] * 4, f"B real slots {real_slots(B)}")
    b_port = model(state(), B)["port"]

    r = settings(A, 3072, 1)
    check(r["ok"] and r["applied"] and r["reloaded"] == [A], f"save while loaded: {r}")
    check(real_slots(A) == [3072], f"A real slots after edit {real_slots(A)}")
    s = state()
    check(model(s, B)["status"] == "loaded" and model(s, B)["port"] == b_port, "B was disturbed by A's edit")
    check((model(s, A)["ctx"], model(s, A)["slots_conf"]) == (3072, 1), "state after live edit")

    r = settings(A, 4096, "auto")
    check(r["ok"] and r["reloaded"] == [A], f"auto slots: {r}")
    check(real_slots(A) == [4096] * 4, f"A real slots auto {real_slots(A)}")

    r = settings(C, 4096, 1)
    check(r["ok"] and r["applied"] and r["reloaded"] == [], f"edit of unloaded model: {r}")
    check(model(state(), C)["status"] == "unloaded", "editing an unloaded model loaded it")

    r = api("/api/profile/apply", {"name": "small"}, timeout=400)
    check(r["ok"], f"apply small: {r.get('error')}")
    pid = state()["server"]["pid"]
    r = settings(B, 5120, 1)
    check(r["ok"] and r["reloaded"] == [B] and "small" in r["note"], f"edit inside profile: {r}")
    check(real_slots(B) == [5120], f"B real slots in profile {real_slots(B)}")
    with open(os.path.join(TD, "profiles.json")) as f:
        pb = next(x for x in json.load(f)["small"]["models"] if x["id"] == B)
    check((pb["ctx"], pb["slots"]) == (5120, 1), f"profiles.json entry {pb}")
    check(get("/api/profile/ready")["ready"], "profile not ready after edit")
    r = api("/api/profile/apply", {"name": "small"}, timeout=400)
    check(r["ok"] and not r["restarted"] and state()["server"]["pid"] == pid, f"re-apply after edit restarted: {r.get('error')}")
    check(real_slots(B) == [5120], "B settings lost on re-apply")
    r = settings(B, 4096, "auto")
    check(r["ok"], f"auto inside profile: {r}")
    with open(os.path.join(TD, "profiles.json")) as f:
        pb = next(x for x in json.load(f)["small"]["models"] if x["id"] == B)
    check(pb["ctx"] == 4096 and "slots" not in pb and real_slots(B) == [4096] * 4, f"profile auto slots {pb}")
    check(api("/api/server/stop")["ok"], "stop")


def t19_profile_edits(c):
    names = lambda: list(get("/api/profiles")["profiles"])
    before = get("/api/profiles")["profiles"]
    r = api("/api/profile/add", {"name": "copy one", "from": "small", "description": "a copy"})
    check(r["ok"] and get("/api/profiles")["profiles"]["copy one"]["models"] == before["small"]["models"], f"add copy: {r}")
    for bad in ("SMALL", "  ", "*delete", "a/b", "x" * 41):
        r = api("/api/profile/add", {"name": bad, "from": "small"})
        check(not r["ok"], f"bad name {bad!r} accepted: {r}")
    r = api("/api/profile/add", {"name": "ghost", "from": "nope"})
    check(not r["ok"] and "no profile" in r["error"], f"copy of unknown: {r}")
    order = names()
    r = api("/api/profile/rename", {"name": "copy one", "to": "copy two"})
    check(r["ok"] and names() == [n.replace("copy one", "copy two") for n in order], f"rename: {r} {names()}")
    r = api("/api/profile/rename", {"name": "copy two", "to": "small"})
    check(not r["ok"] and "already" in r["error"], f"rename onto another: {r}")
    r = api("/api/profile/delete", {"name": "copy two"})
    check(r["ok"] and get("/api/profiles")["profiles"] == before, f"delete: {r}")
    r = api("/api/profile/delete", {"name": "copy two"})
    check(not r["ok"], f"delete twice: {r}")


TESTS = [t00_stopped_state, t01_security, t02_start, t03_start_idempotent, t04_load, t05_activity,
         t06_watching_does_not_load, t07_eviction_and_vision, t08_unload, t09_bad_models,
         t10_crash_and_recover, t11_launcher_restart_adopts, t12_watched, t13_rescan, t14_stop,
         t15_port_conflict, t16_bad_exe_then_final_cycle,
         t17_profiles, t18_settings, t19_profile_edits]


def run_once(n):
    for p in (DASH_PORT, ROUTER_PORT, W1, W2):
        if L.port_open("127.0.0.1", p):
            print(f"port {p} is in use; cannot run the suite")
            return False
    setup()
    c = Ctx()
    c.baseline = llama_pids()
    ok = True
    t0 = time.time()
    try:
        c.start_launcher()
        for t in TESTS:
            ts = time.time()
            try:
                t(c)
                print(f"  run {n}  PASS  {t.__name__}  ({time.time() - ts:.1f}s)", flush=True)
            except Exception as e:
                ok = False
                kind = "FAIL" if isinstance(e, Fail) else "ERROR"
                print(f"  run {n}  {kind}  {t.__name__}: {e}", flush=True)
                if not isinstance(e, Fail):
                    traceback.print_exc()
                break
    finally:
        c.cleanup()
    time.sleep(1)
    left = llama_pids() - c.baseline
    if left:
        ok = False
        print(f"  run {n}  FAIL  leftover llama-server processes: {sorted(left)}")
    for p in (DASH_PORT, ROUTER_PORT, W1, W2):
        if L.port_open("127.0.0.1", p):
            ok = False
            print(f"  run {n}  FAIL  port {p} still open")
    print(f"run {n}: {'PASS' if ok else 'FAIL'} in {time.time() - t0:.0f}s", flush=True)
    return ok


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=1)
    a = ap.parse_args()
    passed = 0
    for n in range(1, a.runs + 1):
        if not run_once(n):
            print(f"RESULT: FAILED on run {n} after {passed} clean runs")
            return 1
        passed += 1
    print(f"RESULT: {passed}/{a.runs} consecutive runs passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
