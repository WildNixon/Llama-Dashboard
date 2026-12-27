"""Local llama dashboard launcher.

Serves index.html and a small JSON API on 127.0.0.1, starts/stops a
llama.cpp `llama-server` in multi-model (router) mode, and watches other
llama-server instances on configured ports (Shiro's 8090-8094).

Standard library only. Windows only.
"""
import argparse
import configparser
import ctypes
import hashlib
import json
import os
import re
import socket
import subprocess
import sys
import threading
import time
from collections import deque
import urllib.error
import urllib.parse
import urllib.request
import webbrowser
from concurrent.futures import ThreadPoolExecutor
from ctypes import wintypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
EXE_NAME = "llama-server.exe"
NO_WINDOW = 0x08000000
NEW_GROUP = 0x00000200

DEFAULT_CONFIG = {
    "server_exe": r"D:\Shiro\llm\llamacpp-cuda\llama-server.exe",
    "models_dir": r"D:\Shiro\llm\models",
    "host": "127.0.0.1",
    "router_port": 8080,
    "dashboard_port": 8780,
    "models_max": 2,
    "default_ctx": 8192,
    "default_gpu_layers": 99,
    "extra_args": [],
    "watch_ports": [8090, 8091, 8092, 8093, 8094],
    "watch_names": {"8090": "phi", "8091": "magmell", "8092": "gemma",
                    "8093": "qwen4b", "8094": "llama8b"},
}


# ---------------------------------------------------------------- utilities

def log(msg):
    line = time.strftime("%Y-%m-%d %H:%M:%S ") + msg
    try:
        APP.events.append([time.strftime("%H:%M:%S"), msg])
    except Exception:
        pass
    try:
        with open(os.path.join(APP.logs, "launcher.log"), "a", encoding="utf-8") as f:
            f.write(line + "\n")
    except Exception:
        pass
    try:
        print(line, flush=True)
    except Exception:
        pass


_opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def http(method, url, body=None, timeout=2.0):
    """Returns (status, text). status 0 means no connection / timeout."""
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with _opener.open(req, timeout=timeout) as r:
            return r.status, r.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        try:
            return e.code, e.read().decode("utf-8", "replace")
        except Exception:
            return e.code, ""
    except Exception:
        return 0, ""


def http_json(method, url, body=None, timeout=2.0):
    st, text = http(method, url, body, timeout)
    try:
        return st, json.loads(text)
    except Exception:
        return st, None


def err_text(obj, fallback):
    if isinstance(obj, dict):
        e = obj.get("error")
        if isinstance(e, dict) and e.get("message"):
            return str(e["message"])
        if isinstance(e, str):
            return e
    return fallback


def port_open(host, port, timeout=0.25):
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except Exception:
        return False


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [("dwSize", wintypes.DWORD), ("cntUsage", wintypes.DWORD),
                ("th32ProcessID", wintypes.DWORD), ("th32DefaultHeapID", ctypes.c_size_t),
                ("th32ModuleID", wintypes.DWORD), ("cntThreads", wintypes.DWORD),
                ("th32ParentProcessID", wintypes.DWORD), ("pcPriClassBase", wintypes.LONG),
                ("dwFlags", wintypes.DWORD), ("szExeFile", wintypes.WCHAR * 260)]


_k32 = ctypes.WinDLL("kernel32", use_last_error=True)
_k32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
_k32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
_k32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
_k32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
_k32.CloseHandle.argtypes = [wintypes.HANDLE]
_INVALID = wintypes.HANDLE(-1).value


def processes():
    """{pid: (ppid, exe_name_lower)} for every process."""
    out = {}
    snap = _k32.CreateToolhelp32Snapshot(2, 0)
    if snap is None or snap == _INVALID:
        return out
    try:
        e = PROCESSENTRY32W()
        e.dwSize = ctypes.sizeof(PROCESSENTRY32W)
        ok = _k32.Process32FirstW(snap, ctypes.byref(e))
        while ok:
            out[e.th32ProcessID] = (e.th32ParentProcessID, e.szExeFile.lower())
            ok = _k32.Process32NextW(snap, ctypes.byref(e))
    finally:
        _k32.CloseHandle(snap)
    return out


def is_llama(pid, procs=None):
    procs = procs if procs is not None else processes()
    return bool(pid) and pid in procs and procs[pid][1] == EXE_NAME


def llama_children(pid, procs=None):
    """llama-server.exe descendants of pid."""
    procs = procs if procs is not None else processes()
    found, frontier = [], [pid]
    while frontier:
        p = frontier.pop()
        for cpid, (ppid, name) in procs.items():
            if ppid == p and name == EXE_NAME and cpid not in found and cpid != pid:
                found.append(cpid)
                frontier.append(cpid)
    return found


def listeners():
    """{port: pid} of listening TCP sockets, from netstat."""
    out = {}
    try:
        r = subprocess.run(["netstat", "-ano", "-p", "TCP"], capture_output=True, text=True,
                           timeout=8, creationflags=NO_WINDOW)
        for line in r.stdout.splitlines():
            parts = line.split()
            if len(parts) >= 5 and parts[0] == "TCP" and parts[3] == "LISTENING":
                try:
                    out[int(parts[1].rsplit(":", 1)[1])] = int(parts[4])
                except ValueError:
                    pass
    except Exception:
        pass
    return out


def kill_pid(pid, tree=True):
    args = ["taskkill", "/PID", str(pid), "/F"] + (["/T"] if tree else [])
    try:
        subprocess.run(args, capture_output=True, timeout=15, creationflags=NO_WINDOW)
    except Exception:
        pass


CTX_KEYS = ("c", "ctx-size")
SLOT_PARAMS = ("temperature", "top_k", "top_p", "min_p", "repeat_penalty", "n_predict")
HISTORY_SECONDS = 900


def memory_summary(mem):
    """Graphics memory a model needs, from the `memory` field newer llama.cpp
    routers put on each model in GET /models. None when the server has none."""
    if not isinstance(mem, dict):
        return None

    def gpu(part, keys):
        if not isinstance(part, dict):
            return None
        total = 0
        for d in part.get("devices") or []:
            if isinstance(d, dict) and d.get("kind") == "device":
                total += sum(d.get(k) or 0 for k in keys)
        return total / 1048576

    out = {"status": mem.get("status"), "loaded_mib": None, "fixed_mib": None, "mib_per_token": None}
    eff = gpu(mem.get("effective"), ("model", "context", "compute"))
    if eff:
        out["loaded_mib"] = round(eff)
    low = mem.get("min")
    n_ctx = low.get("n_ctx") if isinstance(low, dict) else None
    if n_ctx:
        out["fixed_mib"] = round(gpu(low, ("model", "compute")))
        out["mib_per_token"] = gpu(low, ("context",)) / n_ctx
    return out
SLOT_KEYS = ("parallel", "np")


def split_ctx(ctx, parallel):
    """(context per request, slots or None for auto) from the server's total
    --ctx-size and --parallel. With a fixed slot count llama.cpp divides the
    context between the slots; with auto slots they share one pool."""
    try:
        total = int(ctx)
    except (TypeError, ValueError):
        return None, None
    try:
        n = int(parallel)
    except (TypeError, ValueError):
        n = 0
    if n >= 1:
        return total // n, n
    return total, None


def tail(path, max_lines=200, max_bytes=65536):
    try:
        with open(path, "rb") as f:
            f.seek(0, os.SEEK_END)
            size = f.tell()
            f.seek(max(0, size - max_bytes))
            data = f.read().decode("utf-8", "replace")
        return data.splitlines()[-max_lines:]
    except Exception:
        return []


# -------------------------------------------------------------- application

class App:
    def __init__(self, data_dir):
        self.dir = data_dir
        self.logs = os.path.join(data_dir, "logs")
        os.makedirs(self.logs, exist_ok=True)
        self.cfg_path = os.path.join(data_dir, "config.json")
        self.ini_path = os.path.join(data_dir, "models.ini")
        self.pid_path = os.path.join(self.logs, "router.pid")
        self.server_log = os.path.join(self.logs, "llama-server.log")
        self.cfg = dict(DEFAULT_CONFIG)
        self.action_lock = threading.RLock()  # serialises start/stop/apply
        self.profiles_path = os.path.join(data_dir, "profiles.json")
        self.active_path = os.path.join(self.logs, "active_profile.json")
        self.calls_path = os.path.join(self.logs, "calls.jsonl")
        self.runs_dir = os.path.join(self.logs, "runs")
        self.active = None                    # {name, sig, pid, preset, cmd}
        self.applying = None                  # profile name while apply runs
        self.last_check = None                # last readiness result
        self.counters = {}                    # (model id, port) -> metric counters
        self.calls = []                       # recent finished calls
        self.router_cmd = None
        self.lock = threading.Lock()          # guards the fields below
        self.phase = "stopped"                # stopped starting running stopping crashed
        self.pid = None
        self.proc = None
        self.started_at = None
        self.message = ""
        self.children = []
        self.unloading = {}                   # model id -> deadline
        self.prev_decoded = {}                # (base, slot, task) -> (t, n)
        self.snapshot = {"ok": True, "ready": False}
        self.gpu = None
        self.gpu_at = 0.0
        self.pool = ThreadPoolExecutor(max_workers=12)
        self.poll_lock = threading.Lock()
        self.dead_since = {}                  # (model id, port) -> first seen dead
        self.local_failed = set()             # ids whose load died (see reap_dead_loaders)
        self.events = deque(maxlen=60)        # [clock time, message] of what the launcher did
        self.history = {}                     # model id -> deque of [t, tok/s, queued, [slot phase]]
        self.wait_since = {}                  # model id -> when requests started queueing
        self.waits = deque(maxlen=200)        # finished queueing spells: (end time, model id, seconds)
        self.slot_cache = {}                  # model id -> {task: prompt tokens reused from cache}
        self.done_cache = {}                  # model id -> (time, tokens reused by the call just finished)

    # ---- config and preset

    def load_config(self):
        if os.path.exists(self.cfg_path):
            try:
                with open(self.cfg_path, encoding="utf-8") as f:
                    self.cfg.update(json.load(f))
            except Exception as e:
                log(f"config.json unreadable ({e}); using defaults")
        else:
            with open(self.cfg_path, "w", encoding="utf-8") as f:
                json.dump(self.cfg, f, indent=2)

    @property
    def base(self):
        return f"http://{self.cfg['host']}:{self.cfg['router_port']}"

    def scan_models(self):
        """[(id, model_path, mmproj_path_or_None)] for every usable .gguf."""
        d = self.cfg["models_dir"]
        try:
            names = sorted(os.listdir(d), key=str.lower)
        except Exception:
            return []
        ggufs = [n for n in names if n.lower().endswith(".gguf")
                 and os.path.isfile(os.path.join(d, n))]
        projs = [n for n in ggufs if n.lower().startswith("mmproj")]
        out = []
        for n in ggufs:
            if n in projs:
                continue
            stem = n[:-5]
            core = stem.lower()
            for suffix in ("-q4_k_m", "-q5_k_m", "-q6_k", "-q8_0", "-f16"):
                if core.endswith(suffix):
                    core = core[: -len(suffix)]
            mm = next((p for p in projs if core in p.lower()), None)
            out.append((stem, os.path.join(d, n), os.path.join(d, mm) if mm else None))
        return out

    def ini_sections(self):
        cp = configparser.ConfigParser(interpolation=None, strict=False)
        cp.optionxform = str
        try:
            with open(self.ini_path, encoding="utf-8") as f:
                text = f.read()
            # 'version = 1' sits above the first section; give it a section to parse.
            cp.read_string("[__top__]\n" + text)
        except Exception:
            return None
        return cp

    def ensure_preset(self):
        """Create models.ini if missing. Returns ids added."""
        if os.path.exists(self.ini_path):
            return []
        lines = ["version = 1", "",
                 "; Defaults for every model. Keys are llama-server flags without the dashes.",
                 "[*]",
                 f"n-gpu-layers = {self.cfg['default_gpu_layers']}",
                 f"c = {self.cfg['default_ctx']}", ""]
        added = []
        for mid, path, mm in self.scan_models():
            lines += [f"[{mid}]", f"model = {path}"]
            if mm:
                lines.append(f"mmproj = {mm}")
            lines.append("")
            added.append(mid)
        with open(self.ini_path, "w", encoding="utf-8") as f:
            f.write("\n".join(lines))
        log(f"created models.ini with {len(added)} models")
        return added

    def rescan(self):
        """Append sections for model files not yet in models.ini."""
        if not os.path.exists(self.ini_path):
            return self.ensure_preset()
        cp = self.ini_sections()
        if cp is None:
            raise RuntimeError("models.ini could not be read")
        known_paths = set()
        known_ids = set(s.lower() for s in cp.sections())
        for s in cp.sections():
            if cp.has_option(s, "model"):
                known_paths.add(os.path.normcase(os.path.normpath(cp.get(s, "model"))))
        add, added = [], []
        for mid, path, mm in self.scan_models():
            if os.path.normcase(os.path.normpath(path)) in known_paths or mid.lower() in known_ids:
                continue
            add += ["", f"[{mid}]", f"model = {path}"]
            if mm:
                add.append(f"mmproj = {mm}")
            added.append(mid)
        if added:
            with open(self.ini_path, "a", encoding="utf-8") as f:
                f.write("\n".join(add) + "\n")
        return added

    # ---- router process

    def router_alive(self, timeout=1.5):
        if not port_open(self.cfg["host"], self.cfg["router_port"], 0.3):
            return False
        st, obj = http_json("GET", self.base + "/props", timeout=timeout)
        return st == 200 and isinstance(obj, dict) and obj.get("role") == "router"

    def write_pid(self, pid):
        try:
            with open(self.pid_path, "w") as f:
                f.write(str(pid))
        except Exception:
            pass

    def clear_pid(self):
        try:
            os.remove(self.pid_path)
        except Exception:
            pass

    def adopt_on_boot(self):
        port = self.cfg["router_port"]
        if self.router_alive():
            pid = listeners().get(port)
            if is_llama(pid):
                with self.lock:
                    self.pid, self.phase, self.message = pid, "running", ""
                    self.started_at = None
                self.write_pid(pid)
                log(f"adopted running llama-server pid {pid}")
                return
        self.clear_pid()

    def start(self, preset=None, models_max=None):
        with self.action_lock:
            port = self.cfg["router_port"]
            if self.router_alive():
                pid = listeners().get(port)
                with self.lock:
                    if self.phase != "running" or self.pid != pid:
                        self.pid, self.phase, self.message = pid, "running", ""
                self.write_pid(pid)
                return {"ok": True, "already": True, "pid": pid}
            if port_open(self.cfg["host"], port):
                owner = listeners().get(port)
                name = processes().get(owner, (0, "another program"))[1]
                return {"ok": False, "error": f"Port {port} is already in use by {name} "
                                              f"(pid {owner}). Close it or change router_port in config.json."}
            exe = self.cfg["server_exe"]
            if not os.path.isfile(exe):
                return {"ok": False, "error": f"llama-server not found at {exe}"}
            try:
                self.ensure_preset()
            except Exception as e:
                return {"ok": False, "error": f"Could not write models.ini: {e}"}
            cmd = [exe, "--host", self.cfg["host"], "--port", str(port),
                   "--models-preset", preset or self.ini_path,
                   "--models-max", str(models_max or self.cfg["models_max"]), "--metrics"]
            cmd += [str(a) for a in self.cfg.get("extra_args", [])]
            try:
                if os.path.exists(self.server_log) and os.path.getsize(self.server_log) > 5_000_000:
                    os.replace(self.server_log, self.server_log + ".old")
            except Exception:
                pass
            try:
                logf = open(self.server_log, "ab")
                logf.write(f"\n===== dashboard start {time.strftime('%Y-%m-%d %H:%M:%S')} =====\n".encode())
                logf.flush()
                proc = subprocess.Popen(cmd, stdout=logf, stderr=subprocess.STDOUT,
                                        stdin=subprocess.DEVNULL, cwd=os.path.dirname(exe),
                                        creationflags=NO_WINDOW | NEW_GROUP)
                logf.close()
            except Exception as e:
                return {"ok": False, "error": f"Could not start llama-server: {e}"}
            self.set_active(None)
            self.router_cmd = cmd
            with self.lock:
                self.proc, self.pid = proc, proc.pid
                self.phase, self.message = "starting", ""
                self.started_at = time.time()
                self.unloading.clear()
            self.write_pid(proc.pid)
            log(f"started llama-server pid {proc.pid}")
            deadline = time.time() + 45
            while time.time() < deadline:
                if proc.poll() is not None:
                    msg = f"llama-server exited during startup (code {proc.returncode})."
                    with self.lock:
                        self.phase, self.message, self.pid, self.proc = "crashed", msg, None, None
                    self.clear_pid()
                    log(msg)
                    return {"ok": False, "error": msg, "log": tail(self.server_log, 15)}
                if self.router_alive(timeout=1.0):
                    with self.lock:
                        self.phase = "running"
                    return {"ok": True, "already": False, "pid": proc.pid}
                time.sleep(0.2)
            kill_pid(proc.pid)
            msg = "llama-server did not answer within 45 seconds and was stopped."
            with self.lock:
                self.phase, self.message, self.pid, self.proc = "crashed", msg, None, None
            self.clear_pid()
            return {"ok": False, "error": msg, "log": tail(self.server_log, 15)}

    def stop(self):
        with self.action_lock:
            port = self.cfg["router_port"]
            procs = processes()
            with self.lock:
                pid = self.pid
            if not is_llama(pid, procs):
                pid = None
                if self.router_alive():
                    owner = listeners().get(port)
                    if is_llama(owner, procs):
                        pid = owner
            if not pid:
                with self.lock:
                    self.phase, self.pid, self.proc, self.message = "stopped", None, None, ""
                    self.children, self.unloading = [], {}
                self.clear_pid()
                return {"ok": True, "already": True}
            with self.lock:
                self.phase = "stopping"
                kids = list(set(self.children) | set(llama_children(pid, procs)))
            kill_pid(pid, tree=True)
            deadline = time.time() + 20
            left = []
            while time.time() < deadline:
                procs = processes()
                left = [p for p in [pid] + kids if is_llama(p, procs)]
                if not left and not port_open(self.cfg["host"], port):
                    break
                for p in left:
                    kill_pid(p, tree=False)
                time.sleep(0.25)
            still = port_open(self.cfg["host"], port)
            with self.lock:
                self.pid, self.proc, self.children, self.unloading = None, None, [], {}
                self.started_at = None
                if left or still:
                    self.phase = "crashed"
                    self.message = "Stop did not complete: a llama-server process is still running."
                else:
                    self.phase, self.message = "stopped", ""
            self.clear_pid()
            log(f"stopped llama-server pid {pid} (children {kids})")
            if left or still:
                return {"ok": False, "error": self.message}
            return {"ok": True, "already": False}

    # ---- model actions

    def require_running(self):
        with self.lock:
            if self.phase != "running":
                return {"ok": False, "error": "The server is not running. Start it first."}
        return None

    def load(self, model):
        bad = self.require_running()
        if bad:
            return bad
        self.local_failed.discard(model)
        st, obj = http_json("POST", self.base + "/models/load", {"model": model}, timeout=20)
        if st == 200:
            with self.lock:
                self.unloading.pop(model, None)
            return {"ok": True}
        msg = err_text(obj, f"llama-server answered {st}" if st else "llama-server did not answer")
        if "already running" in msg:
            return {"ok": True, "already": True}
        if st == 404:
            msg = f"Model '{model}' is not in models.ini."
        return {"ok": False, "error": msg}

    def unload(self, model):
        bad = self.require_running()
        if bad:
            return bad
        st, obj = http_json("POST", self.base + "/models/unload", {"model": model}, timeout=20)
        if st == 200:
            with self.lock:
                self.unloading[model] = time.time() + 30
            return {"ok": True}
        msg = err_text(obj, f"llama-server answered {st}" if st else "llama-server did not answer")
        if "not running" in msg:
            return {"ok": True, "already": True}
        if st == 404:
            msg = f"Model '{model}' is not in models.ini."
        return {"ok": False, "error": msg}

    def unload_all(self):
        bad = self.require_running()
        if bad:
            return bad
        st, obj = http_json("GET", self.base + "/models", timeout=5)
        if st != 200 or not isinstance(obj, dict):
            return {"ok": False, "error": "Could not read the model list."}
        errors, n = [], 0
        for m in obj.get("data", []):
            if (m.get("status") or {}).get("value") in ("loaded", "loading"):
                r = self.unload(m["id"])
                n += 1
                if not r["ok"]:
                    errors.append(f"{m['id']}: {r['error']}")
        if errors:
            return {"ok": False, "error": "; ".join(errors)}
        return {"ok": True, "count": n}

    def rescan_action(self):
        try:
            added = self.rescan()
        except Exception as e:
            return {"ok": False, "error": str(e)}
        note = ""
        with self.lock:
            running = self.phase == "running"
        if added and running:
            http("GET", self.base + "/models?reload=1", timeout=5)
            st, obj = http_json("GET", self.base + "/models", timeout=5)
            ids = [m.get("id") for m in (obj or {}).get("data", [])] if st == 200 else []
            if not all(a in ids for a in added):
                note = "Restart the server to see the new models."
        return {"ok": True, "added": added, "note": note}

    def stop_watched(self, port):
        if port not in self.cfg["watch_ports"]:
            return {"ok": False, "error": f"Port {port} is not a watched port."}
        pid = listeners().get(port)
        if not pid:
            return {"ok": True, "already": True}
        procs = processes()
        if not is_llama(pid, procs):
            name = procs.get(pid, (0, "unknown"))[1]
            return {"ok": False, "error": f"Port {port} belongs to {name}, not llama-server. Left alone."}
        kill_pid(pid, tree=True)
        deadline = time.time() + 10
        while time.time() < deadline:
            if not is_llama(pid) and not port_open(self.cfg["host"], port):
                log(f"stopped watched llama-server pid {pid} on port {port}")
                return {"ok": True, "already": False}
            time.sleep(0.2)
        return {"ok": False, "error": f"The server on port {port} did not stop."}

    # ---- per-model context and slots

    def ini_settings(self, cp, section):
        """Configured (context per request, slots or None) for a section, with [*] as fallback."""
        def get(keys):
            for sec in (section, "*"):
                if cp.has_section(sec):
                    for k in keys:
                        if cp.has_option(sec, k):
                            return cp.get(sec, k).strip()
            return None
        return split_ctx(get(CTX_KEYS), get(SLOT_KEYS))

    def default_settings(self):
        cp = self.ini_sections()
        if cp is None or not cp.has_section("*"):
            return {"ctx": None, "slots": None}
        c, n = self.ini_settings(cp, "*")
        return {"ctx": c, "slots": n}

    def ini_write_settings(self, section, ctx, slots):
        """Set context and slots in one models.ini section, keeping every other line."""
        with open(self.ini_path, encoding="utf-8") as f:
            lines = f.read().splitlines()
        head = next((i for i, ln in enumerate(lines) if ln.strip() == f"[{section}]"), None)
        if head is None:
            raise ValueError(f"[{section}] is not in models.ini")
        end = next((i for i in range(head + 1, len(lines)) if lines[i].strip().startswith("[")), len(lines))
        drop = set(CTX_KEYS) | set(SLOT_KEYS)
        block = [ln for ln in lines[head + 1:end]
                 if not ("=" in ln and not ln.lstrip().startswith((";", "#"))
                         and ln.split("=", 1)[0].strip() in drop)]
        while block and not block[-1].strip():
            block.pop()
        block.append(f"c = {ctx * (slots or 1)}")
        if slots:
            block.append(f"parallel = {slots}")
        new = lines[:head + 1] + block + ([""] if end < len(lines) else []) + lines[end:]
        tmp = self.ini_path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            f.write("\n".join(new) + "\n")
        os.replace(tmp, self.ini_path)

    def save_settings(self, model, ctx, slots, reload_loaded=True):
        """Set a model's (or '*' defaults') context per request and slot count.
        slots None means auto. Applies to the running server at once."""
        if not isinstance(ctx, int) or isinstance(ctx, bool) or not 512 <= ctx <= 262144:
            return {"ok": False, "error": "Context must be a whole number from 512 to 262144."}
        if slots is not None and (not isinstance(slots, int) or isinstance(slots, bool) or not 1 <= slots <= 16):
            return {"ok": False, "error": "Slots must be a whole number from 1 to 16, or auto."}
        with self.action_lock:
            cp = self.ini_sections()
            if cp is None:
                return {"ok": False, "error": "models.ini could not be read."}
            if model != "*" and (not cp.has_section(model) or not cp.has_option(model, "model")):
                return {"ok": False, "error": f"Model '{model}' is not in models.ini."}
            if model == "*" and not cp.has_section("*"):
                with open(self.ini_path, encoding="utf-8") as f:
                    text = f.read()
                text = text.replace("version = 1", "version = 1\n\n[*]", 1) if "version = 1" in text \
                    else "[*]\n" + text
                with open(self.ini_path, "w", encoding="utf-8") as f:
                    f.write(text)
            try:
                self.ini_write_settings(model, ctx, slots)
            except Exception as e:
                return {"ok": False, "error": f"Could not write models.ini: {e}"}
            note = ""
            act = self.active_profile()
            if act:
                try:
                    note = self.refresh_active_preset(act, model, ctx, slots)
                except Exception as e:
                    return {"ok": False, "error": f"Saved to models.ini, but the profile could not be updated: {e}"}
            with self.lock:
                running = self.phase == "running"
            log(f"settings {model}: ctx {ctx} per request, slots {slots or 'auto'}")
            if not running:
                return {"ok": True, "applied": False, "note": note}
            before = self.router_models() or {}
            was = {i for i, m in before.items() if (m.get("status") or {}).get("value") in ("loaded", "loading")}
            st, _ = http("GET", self.base + "/models?reload=1", timeout=15)
            if st != 200:
                return {"ok": True, "applied": False,
                        "note": "Saved. Restart the server to use the new settings."}
            after = self.router_models() or {}
            dropped = [i for i in was if (after.get(i, {}).get("status") or {}).get("value") == "unloaded"]
            reloaded, errors = [], []
            if reload_loaded:
                for i in dropped:
                    fail = self.load_and_wait(i, 300)
                    if fail:
                        errors.append(fail)
                    else:
                        reloaded.append(i)
            out = {"ok": not errors, "applied": True, "reloaded": reloaded, "note": note}
            if errors:
                out["error"] = "Saved, but reloading failed: " + " ".join(errors) + \
                    " Try a smaller context or fewer slots."
            return out

    def profile_sig(self, text, nmax):
        return hashlib.sha1((text + f"|{nmax}|{self.cfg.get('extra_args')}").encode()).hexdigest()

    def refresh_active_preset(self, act, model, ctx, slots):
        """Keep the running profile in step with an edit: update the profile's own
        entry for that model, then rebuild its preset from models.ini."""
        profiles, err = self.load_profiles()
        if err:
            raise ValueError(err)
        p = profiles.get(act.get("name"))
        if not isinstance(p, dict):
            return ""
        note = ""
        for m in p.get("models") or []:
            if isinstance(m, dict) and m.get("id") == model:
                m["ctx"] = ctx
                if slots:
                    m["slots"] = slots
                else:
                    m.pop("slots", None)
                self.write_profiles(profiles)
                note = f"Also saved to profile '{act['name']}'."
        text = self.profile_preset(self.profile_models(p))
        with open(act["preset"], "w", encoding="utf-8") as f:
            f.write(text)
        ids = [m.get("id") for m in p.get("models") or [] if isinstance(m, dict)]
        nmax = act.get("nmax") or max(len(ids), int(p.get("models_max") or 0))
        self.set_active(dict(act, sig=self.profile_sig(text, nmax), nmax=nmax))
        return note

    # ---- test profiles

    def ensure_profiles(self):
        if os.path.exists(self.profiles_path):
            return
        def foundry(grader, label):
            return {"description": f"Novel Foundry: Mag-Mell writer + {label} grader, one request at a time",
                    "models": [{"id": "MN-12B-Mag-Mell-R1-Q4_K_M", "role": "writer", "ctx": 16384, "slots": 1},
                               {"id": grader, "role": "grader", "ctx": 8192, "slots": 1}],
                    "refuse_if_shiro_running": True, "load_timeout_s": 300}
        data = {"foundry-e2b": foundry("gemma-4-E2B-it-Q4_K_M", "Gemma E2B"),
                "foundry-e4b": foundry("google_gemma-4-E4B-it-Q4_K_M", "Gemma E4B")}
        try:
            with open(self.profiles_path, "w", encoding="utf-8") as f:
                json.dump(data, f, indent=2)
        except Exception as e:
            log(f"could not write profiles.json: {e}")

    def load_profiles(self):
        """(profiles dict, error text or None)."""
        try:
            with open(self.profiles_path, encoding="utf-8") as f:
                data = json.load(f)
            if not isinstance(data, dict):
                raise ValueError("top level must be an object")
            return data, None
        except FileNotFoundError:
            return {}, None
        except Exception as e:
            return {}, f"profiles.json could not be read: {e}"

    def profile_names(self):
        data, _ = self.load_profiles()
        return [{"name": k, "description": v.get("description", ""),
                 "models": [m.get("id") for m in v.get("models", []) if isinstance(m, dict)]}
                for k, v in data.items() if isinstance(v, dict)]

    def write_profiles(self, profiles):
        tmp = self.profiles_path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(profiles, f, indent=2)
        os.replace(tmp, self.profiles_path)

    def edit_profiles(self, change):
        """Run change(profiles) -> (result, error text) and save. A file that
        cannot be read is left alone rather than overwritten."""
        busy = {"ok": False, "error": "A profile is being set up. Try again when it has finished."}
        if self.applying:
            return busy
        with self.action_lock:
            profiles, err = self.load_profiles()
            if err:
                return {"ok": False, "error": err}
            res, err = change(profiles)
            if err:
                return {"ok": False, "error": err}
            try:
                self.write_profiles(res.pop("profiles"))
            except Exception as e:
                return {"ok": False, "error": f"Could not write profiles.json: {e}"}
            after = res.pop("after", None)
            if after:
                after()
            return dict(res, ok=True)

    @staticmethod
    def profile_name_error(name, profiles, ignore=None):
        if not name or len(name) > 40 or not all(c.isalnum() or c in " -_." for c in name):
            return "Use 1 to 40 letters, numbers, spaces, hyphens, underscores or dots."
        if any(k.lower() == name.lower() for k in profiles if k != ignore):
            return f"There is already a profile named '{name}'."
        return None

    def loaded_profile_models(self):
        """The loaded models with the context and slots they are running with."""
        out = []
        for m in self.snapshot.get("models") or []:
            if m.get("status") not in ("loaded", "sleeping"):
                continue
            entry = {"id": m["id"]}
            if m.get("ctx"):
                entry["ctx"] = m["ctx"]
            if m.get("slots_conf"):
                entry["slots"] = m["slots_conf"]
            out.append(entry)
        return out

    def add_profile(self, name, source, description):
        """New profile: a copy of profile `source`, or of the loaded models."""
        name = name.strip()

        def change(profiles):
            err = self.profile_name_error(name, profiles)
            if err:
                return None, err
            if source is None:
                models = self.loaded_profile_models()
                if not models:
                    return None, "No model is loaded. Load the models you want, then add the profile."
                p = {"models": models, "load_timeout_s": 300}
            elif isinstance(profiles.get(source), dict):
                p = json.loads(json.dumps(profiles[source]))
            else:
                return None, f"There is no profile named '{source}'."
            p["description"] = description.strip()[:200]
            profiles[name] = p
            log(f"profile {name} added")
            return {"profiles": profiles, "name": name}, None
        return self.edit_profiles(change)

    def rename_profile(self, name, to):
        to = to.strip()

        def change(profiles):
            if name not in profiles:
                return None, f"There is no profile named '{name}'."
            err = self.profile_name_error(to, profiles, ignore=name)
            if err:
                return None, err
            renamed = {to if k == name else k: v for k, v in profiles.items()}  # keeps the order

            def after():
                if self.active and self.active.get("name") == name:
                    self.set_active(dict(self.active, name=to))
                elif (self.last_check or {}).get("profile") == name:
                    self.last_check = None
                log(f"profile {name} renamed to {to}")
            return {"profiles": renamed, "name": to, "after": after}, None
        return self.edit_profiles(change)

    def delete_profile(self, name):
        """Forget a profile. A running server and its models are left as they are."""
        def change(profiles):
            if name not in profiles:
                return None, f"There is no profile named '{name}'."
            del profiles[name]

            def after():
                if self.active and self.active.get("name") == name:
                    self.set_active(None)
                elif (self.last_check or {}).get("profile") == name:
                    self.last_check = None
                log(f"profile {name} deleted")
            return {"profiles": profiles, "after": after}, None
        return self.edit_profiles(change)

    def set_active(self, active):
        self.active = active
        self.last_check = None
        try:
            if active is None:
                if os.path.exists(self.active_path):
                    os.remove(self.active_path)
            else:
                with open(self.active_path, "w", encoding="utf-8") as f:
                    json.dump(active, f)
        except Exception:
            pass

    def load_active(self):
        try:
            with open(self.active_path, encoding="utf-8") as f:
                self.active = json.load(f)
            self.router_cmd = self.active.get("cmd")
        except Exception:
            self.active = None

    def active_profile(self):
        a = self.active
        return a if a and a.get("pid") and a.get("pid") == self.pid else None

    def profile_models(self, p):
        """Validated [{id, role, ctx, slots, flags, path}] for a profile."""
        cp = self.ini_sections()
        if cp is None:
            raise ValueError("models.ini could not be read")
        out, seen = [], set()
        for m in p.get("models") or []:
            if not isinstance(m, dict) or not isinstance(m.get("id"), str):
                raise ValueError("each profile model needs an \"id\"")
            mid = m["id"]
            if mid in seen:
                raise ValueError(f"model {mid} is listed twice")
            seen.add(mid)
            if not cp.has_section(mid) or not cp.has_option(mid, "model"):
                raise ValueError(f"model {mid} is not in models.ini")
            path = cp.get(mid, "model")
            if not os.path.isfile(path):
                raise ValueError(f"the file for {mid} is missing: {path}")
            ctx, slots = m.get("ctx"), m.get("slots")
            for label, v in (("ctx", ctx), ("slots", slots)):
                if v is not None and (not isinstance(v, int) or isinstance(v, bool) or v < 1):
                    raise ValueError(f"{label} for {mid} must be a positive whole number")
            flags = m.get("flags") or {}
            if not isinstance(flags, dict):
                raise ValueError(f"flags for {mid} must be an object")
            out.append({"id": mid, "role": m.get("role", ""), "ctx": ctx, "slots": slots,
                        "flags": flags, "path": path})
        if not out:
            raise ValueError("the profile lists no models")
        return out

    def profile_preset(self, wanted):
        """Preset text: models.ini with the profile's per-model settings applied."""
        cp = self.ini_sections()
        over = {w["id"]: w for w in wanted}
        lines = ["version = 1", ""]
        for sec in cp.sections():
            if sec == "__top__":
                continue
            items = dict(cp.items(sec))
            w = over.get(sec)
            if w:
                if w["ctx"]:
                    for k in ("c", "ctx-size"):
                        items.pop(k, None)
                    # With a fixed slot count llama.cpp divides the context between
                    # the slots, so ask for ctx per slot.
                    items["c"] = str(w["ctx"] * (w["slots"] or 1))
                    if not w["slots"]:
                        for k in ("np", "parallel"):
                            items.pop(k, None)
                if w["slots"]:
                    for k in ("np", "parallel"):
                        items.pop(k, None)
                    items["parallel"] = str(w["slots"])
                for k, v in w["flags"].items():
                    items[str(k)] = str(v).lower() if isinstance(v, bool) else str(v)
            lines.append(f"[{sec}]")
            lines += [f"{k} = {v}" for k, v in items.items()]
            lines.append("")
        return "\n".join(lines)

    def router_models(self, timeout=3.0):
        st, obj = http_json("GET", self.base + "/models", timeout=timeout)
        if st == 200 and isinstance(obj, dict):
            return {m.get("id"): m for m in obj.get("data", [])}
        return None

    def apply_profile(self, name):
        with self.action_lock:
            self.applying = name
            try:
                return self._apply_profile(name)
            except Exception as e:
                log(f"apply {name} failed: {e!r}")
                return {"ok": False, "error": f"Internal error: {e}"}
            finally:
                self.applying = None

    def _apply_profile(self, name):
        profiles, err = self.load_profiles()
        if err:
            return {"ok": False, "error": err}
        p = profiles.get(name)
        if not isinstance(p, dict):
            return {"ok": False, "error": f"There is no profile named '{name}' in profiles.json."}
        try:
            wanted = self.profile_models(p)
            text = self.profile_preset(wanted)
        except ValueError as e:
            return {"ok": False, "error": f"Profile '{name}': {e}"}
        if p.get("refuse_if_shiro_running"):
            busy = self.watched_llama_ports()
            if busy:
                return {"ok": False, "error": "A llama-server is running on watched port(s) "
                        + ", ".join(map(str, busy)) + ". This profile needs the GPU to itself: stop it first."}
        ids = [w["id"] for w in wanted]
        nmax = max(len(ids), int(p.get("models_max") or 0))
        sig = self.profile_sig(text, nmax)
        t0 = time.time()
        with self.lock:
            phase, pid = self.phase, self.pid
        act = self.active_profile()
        reuse = bool(phase == "running" and act and act.get("sig") == sig and self.router_alive())
        if not reuse:
            r = self.stop()
            if not r["ok"]:
                return r
            preset = os.path.join(self.logs, "profile-" + re.sub(r"[^A-Za-z0-9_.-]", "_", name) + ".ini")
            with open(preset, "w", encoding="utf-8") as f:
                f.write(text)
            r = self.start(preset=preset, models_max=nmax)
            if not r["ok"]:
                return r
            self.set_active({"name": name, "sig": sig, "pid": r["pid"], "preset": preset,
                             "cmd": self.router_cmd, "nmax": nmax})
        else:
            if act.get("name") != name:
                self.set_active(dict(act, name=name))
            cur = self.router_models() or {}
            others = [i for i, m in cur.items() if i not in ids
                      and (m.get("status") or {}).get("value") in ("loaded", "loading")]
            for i in others:
                self.unload(i)
            end = time.time() + 40
            while others and time.time() < end:
                cur = self.router_models() or {}
                others = [i for i in others if (cur.get(i, {}).get("status") or {}).get("value") != "unloaded"]
                time.sleep(0.3)
            if others:
                return {"ok": False, "error": "Could not unload: " + ", ".join(others)}
        timeout = float(p.get("load_timeout_s") or 300)
        at_load = {}
        for mid in ids:
            fail = self.load_and_wait(mid, timeout)
            if fail:
                return {"ok": False, "error": fail, "log": tail(self.server_log, 15)}
            at_load[mid] = self.model_dedicated(mid)
        check = self.readiness(name, at_load)
        record = self.run_record(name, p, check, not reuse, time.time() - t0)
        out = {"ok": check["ready"], "restarted": not reuse, "record": record,
               "record_file": record.get("file")}
        if not check["ready"]:
            out["error"] = "Profile loaded but is not ready: " + " ".join(check["problems"])
        return out

    def load_and_wait(self, mid, timeout):
        """Load one model and wait. Returns an error text, or None when loaded."""
        self.local_failed.discard(mid)
        st, obj = http_json("POST", self.base + "/models/load", {"model": mid}, timeout=20)
        if st != 200 and "already running" not in err_text(obj, ""):
            return f"{mid}: " + err_text(obj, f"llama-server answered {st}" if st else "llama-server did not answer")
        start = time.time()
        closed_since = None
        while True:
            m = (self.router_models() or {}).get(mid)
            status = (m or {}).get("status") or {}
            v = status.get("value")
            if v == "loaded":
                return None
            if status.get("failed") or mid in self.local_failed:
                return f"{mid} failed to load (exit code {status.get('exit_code', '?')}). It may not fit in memory."
            if v == "loading":
                args = status.get("args") or []
                try:
                    port = int(args[args.index("--port") + 1])
                except (ValueError, IndexError):
                    port = 0
                if port and port_open(self.cfg["host"], port, 0.2):
                    closed_since = None
                else:
                    closed_since = closed_since or time.time()
                    if time.time() - closed_since > 4:
                        http("POST", self.base + "/models/unload", {"model": mid}, timeout=5)
                        return f"{mid} stopped while loading. It may not fit in memory."
            elif time.time() - start > 5:
                with self.lock:
                    if self.phase != "running":
                        return "The server stopped while loading " + mid + "."
                if v == "unloaded" and time.time() - start > 10:
                    return f"{mid} was unloaded again right after loading started."
            if time.time() - start > timeout:
                return f"{mid} did not finish loading within {int(timeout)} seconds."
            time.sleep(0.3)

    def model_dedicated(self, mid):
        """MiB of card memory the model's process holds right now, or None."""
        status = ((self.router_models() or {}).get(mid) or {}).get("status") or {}
        args = status.get("args") or []
        try:
            pid = listeners().get(int(args[args.index("--port") + 1]))
        except (ValueError, IndexError):
            return None
        mem = self.gpu_process_memory().get(pid)
        return round(mem[0]) if mem else None

    def watched_llama_ports(self):
        up = [p for p in self.cfg["watch_ports"] if port_open(self.cfg["host"], p, 0.2)]
        if not up:
            return []
        lst, procs = listeners(), processes()
        return [p for p in up if is_llama(lst.get(p), procs)]

    def gpu_process_memory(self):
        """{pid: [dedicated MiB, shared MiB]} from Windows GPU counters; {} if unavailable."""
        out = {}
        try:
            r = subprocess.run(["typeperf", r"\GPU Process Memory(*)\Dedicated Usage",
                                r"\GPU Process Memory(*)\Shared Usage", "-sc", "1"],
                               capture_output=True, text=True, timeout=15, creationflags=NO_WINDOW)
            rows = [ln for ln in r.stdout.splitlines() if ln.startswith('"')]
            if len(rows) < 2:
                return out
            head = [h.strip('"') for h in rows[0].split('","')]
            vals = [v.strip('"') for v in rows[1].split('","')]
            for h, v in zip(head[1:], vals[1:]):
                m = re.search(r"pid_(\d+)_", h)
                if not m:
                    continue
                try:
                    mib = float(v) / 1048576
                except ValueError:
                    continue
                slot = out.setdefault(int(m.group(1)), [0.0, 0.0])
                slot[0 if h.endswith("Dedicated Usage") else 1] += mib
        except Exception:
            pass
        return out

    def readiness(self, name=None, at_load=None):
        """Read-only check that a profile is loaded as asked. Changes nothing."""
        problems, warnings, rows = [], [], []
        act = self.active_profile()
        name = name or (act or {}).get("name")
        res = {"profile": name, "ready": False, "problems": problems, "warnings": warnings,
               "models": rows, "time": time.strftime("%Y-%m-%d %H:%M:%S")}
        if not name:
            problems.append("No profile is set up.")
            return res
        profiles, err = self.load_profiles()
        p = profiles.get(name)
        if err or not isinstance(p, dict):
            problems.append(err or f"There is no profile named '{name}'.")
            return res
        try:
            wanted = self.profile_models(p)
        except ValueError as e:
            problems.append(str(e))
            return res
        with self.lock:
            phase, pid = self.phase, self.pid
        lst = listeners()
        res["server"] = {"url": self.base, "pid": pid, "phase": phase,
                         "pid_is_listener": bool(pid) and lst.get(self.cfg["router_port"]) == pid}
        if phase != "running" or not self.router_alive():
            problems.append("The server is not running.")
            return res
        if not res["server"]["pid_is_listener"]:
            problems.append("The recorded server pid does not own the server port.")
        if not act or act.get("name") != name:
            problems.append(f"Profile '{name}' is not the one set up. Press Set up.")
        cur = self.router_models() or {}
        st, v1 = http_json("GET", self.base + "/v1/models", timeout=3)
        listed = [m.get("id") for m in (v1 or {}).get("data", [])] if st == 200 else []
        mem = self.gpu_process_memory()
        for w in wanted:
            status = (cur.get(w["id"]) or {}).get("status") or {}
            args = status.get("args") or []
            try:
                port = int(args[args.index("--port") + 1])
            except (ValueError, IndexError):
                port = 0
            row = {"id": w["id"], "role": w["role"], "path": w["path"],
                   "size_bytes": os.path.getsize(w["path"]), "status": status.get("value", "unknown"),
                   "ctx_asked": w["ctx"], "ctx": None, "slots_asked": w["slots"], "slots": None,
                   "pid": None, "vram_dedicated_mib": None, "vram_shared_mib": None,
                   "listed_in_v1_models": w["id"] in listed, "args": args}
            rows.append(row)
            if row["status"] != "loaded":
                problems.append(f"{w['id']} is not loaded ({row['status']}).")
                continue
            if not row["listed_in_v1_models"]:
                problems.append(f"{w['id']} is not listed by /v1/models.")
            q = "?model=" + urllib.parse.quote(w["id"], safe="") + "&autoload=false"
            st, slots = http_json("GET", self.base + "/slots" + q, timeout=3)
            if st == 200 and isinstance(slots, list) and slots:
                row["slots"], row["ctx"] = len(slots), slots[0].get("n_ctx")
                if w["ctx"] and (row["ctx"] or 0) < w["ctx"]:
                    problems.append(f"{w['id']} has context {row['ctx']}, less than the {w['ctx']} asked for.")
                if w["slots"] and row["slots"] != w["slots"]:
                    problems.append(f"{w['id']} has {row['slots']} slots, not the {w['slots']} asked for.")
            else:
                problems.append(f"Could not read the slots of {w['id']}.")
            row["pid"] = lst.get(port)
            if row["pid"] in mem:
                row["vram_dedicated_mib"] = round(mem[row["pid"]][0])
                row["vram_shared_mib"] = round(mem[row["pid"]][1])
                before = (at_load or {}).get(w["id"])
                row["vram_dedicated_at_load_mib"] = before
                if before and before - row["vram_dedicated_mib"] > 300:
                    warnings.append(f"{w['id']}: {before - row['vram_dedicated_mib']} MiB was pushed off the card "
                                    "when the next model loaded. The card is over-full; calls can be slower "
                                    "when the models take turns.")
                if row["vram_shared_mib"] > 300:
                    warnings.append(f"{w['id']} is using {row['vram_shared_mib']} MiB of shared system memory: "
                                    "it did not fully fit on the card and will run slowly.")
        extra = [i for i, m in cur.items() if i not in [w["id"] for w in wanted]
                 and (m.get("status") or {}).get("value") in ("loaded", "loading")]
        if extra:
            warnings.append("Also loaded, not part of this profile: " + ", ".join(extra))
        busy = self.watched_llama_ports()
        if busy:
            warnings.append("Another llama-server is sharing the GPU on port(s) " + ", ".join(map(str, busy)) + ".")
        self.gpu_at = 0.0
        g = (self.read_gpu() or [None])[0]
        if g and g.get("total_mib"):
            res["gpu"] = {"name": g["name"], "total_mib": g["total_mib"], "used_mib": g["used_mib"],
                          "free_mib": g["total_mib"] - g["used_mib"]}
            if res["gpu"]["free_mib"] < 300:
                warnings.append(f"Only {int(res['gpu']['free_mib'])} MiB of VRAM is free.")
        res["ready"] = not problems
        self.last_check = {k: res[k] for k in ("profile", "ready", "problems", "warnings", "time")}
        self.last_check["models"] = [{k: r[k] for k in r if k not in ("args", "path")} for r in rows]
        self.last_check["gpu"] = res.get("gpu")
        return res

    def run_record(self, name, p, check, restarted, seconds):
        st, props = http_json("GET", self.base + "/props", timeout=3)
        rec = {"time": time.strftime("%Y-%m-%dT%H:%M:%S"), "profile": name,
               "description": p.get("description", ""), "ready": check["ready"],
               "problems": check["problems"], "warnings": check["warnings"],
               "server": dict(check.get("server") or {}, exe=self.cfg["server_exe"],
                              build=(props or {}).get("build_info") if st == 200 else None,
                              command=self.router_cmd, restarted=restarted),
               "setup_seconds": round(seconds, 1), "models": check["models"], "gpu": check.get("gpu")}
        try:
            os.makedirs(self.runs_dir, exist_ok=True)
            fn = os.path.join(self.runs_dir, time.strftime("%Y%m%d-%H%M%S-")
                              + re.sub(r"[^A-Za-z0-9_.-]", "_", name) + ".json")
            rec["file"] = fn
            for path in (fn, os.path.join(self.logs, "last_profile_apply.json")):
                with open(path, "w", encoding="utf-8") as f:
                    json.dump(rec, f, indent=2)
        except Exception as e:
            log(f"could not write run record: {e}")
        return rec

    # ---- per-call stats

    def load_calls(self):
        for line in tail(self.calls_path, 200, 262144):
            try:
                self.calls.append(json.loads(line))
            except Exception:
                pass

    def record_calls(self, models, now):
        """A finished call shows as a jump in the model's token counters."""
        live = set()
        for e in models:
            if e["status"] != "loaded":
                continue
            key = (e["id"], e.get("port"))
            live.add(key)
            raw = (e.get("stats") or {}).get("raw")
            if not raw:
                continue
            prev = self.counters.get(key)
            if prev is None or any(a < b for a, b in zip(raw, prev)):
                self.counters[key] = raw
                continue
            if raw[2] > prev[2]:
                d = [a - b for a, b in zip(raw, prev)]
                call = {"time": time.strftime("%Y-%m-%dT%H:%M:%S"), "ts": round(now, 1), "model": e["id"],
                        "profile": (self.active_profile() or {}).get("name"),
                        "prompt_tokens": int(d[0]), "prompt_s": round(d[1], 3),
                        "out_tokens": int(d[2]), "gen_s": round(d[3], 3),
                        "total_s": round(d[1] + d[3], 3),
                        "gen_tps": round(d[2] / d[3], 1) if d[3] > 0 else None}
                done = self.done_cache.pop(e["id"], None)
                if done and now - done[0] <= 3.0:
                    call["cached_tokens"] = int(done[1])
                self.counters[key] = raw
                self.calls = (self.calls + [call])[-200:]
                try:
                    with open(self.calls_path, "a", encoding="utf-8") as f:
                        f.write(json.dumps(call) + "\n")
                except Exception:
                    pass
        for key in [k for k in self.counters if k not in live]:
            del self.counters[key]

    # ---- polling

    def read_gpu(self):
        now = time.time()
        if now - self.gpu_at < 2.0:
            return self.gpu
        self.gpu_at = now
        try:
            r = subprocess.run(
                ["nvidia-smi", "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu",
                 "--format=csv,noheader,nounits"],
                capture_output=True, text=True, timeout=6, creationflags=NO_WINDOW)
            gpus = []
            for line in r.stdout.strip().splitlines():
                p = [x.strip() for x in line.split(",")]
                if len(p) >= 5:
                    def num(v):
                        try:
                            return float(v)
                        except ValueError:
                            return None
                    gpus.append({"name": p[0], "used_mib": num(p[1]), "total_mib": num(p[2]),
                                 "util": num(p[3]), "temp": num(p[4])})
            self.gpu = gpus or None
        except Exception:
            self.gpu = None
        return self.gpu

    def slot_view(self, base_key, slots, now):
        out, live, fresh = [], 0.0, False
        for s in slots if isinstance(slots, list) else []:
            nt = s.get("next_token")
            if isinstance(nt, list):
                nt = nt[0] if nt else {}
            nt = nt or {}
            decoded = nt.get("n_decoded") or 0
            busy = bool(s.get("is_processing"))
            n_ctx = s.get("n_ctx") or 0
            prompt = s.get("n_prompt_tokens") or 0
            used = min(n_ctx, max(prompt, (s.get("n_prompt_tokens_processed") or 0)
                                  + (s.get("n_prompt_tokens_cache") or 0) + decoded)) if n_ctx else 0
            tps = 0.0
            key = (base_key, s.get("id"), s.get("id_task"))
            prev = self.prev_decoded.get(key)
            if busy and prev and now > prev[0] and decoded >= prev[1]:
                tps = (decoded - prev[1]) / (now - prev[0])
            if busy:
                fresh = fresh or prev is None
                self.prev_decoded[key] = (now, decoded)
            else:
                self.prev_decoded.pop(key, None)
            live += tps
            shown = busy or s.get("id_task") is not None
            par = s.get("params") if isinstance(s.get("params"), dict) else {}
            out.append({"id": s.get("id"), "busy": busy, "task": s.get("id_task"),
                        "n_ctx": n_ctx, "ctx_used": used if shown else 0,
                        "decoded": decoded if busy else 0,
                        "remaining": nt.get("n_remain") if busy else None,
                        "tps": round(tps, 1),
                        "phase": ("writing" if decoded > 0 else "reading") if busy else "idle",
                        "cached": min(used, s.get("n_prompt_tokens_cache") or 0) if shown else 0,
                        "params": {k: par[k] for k in SLOT_PARAMS if k in par} if busy else None})
        return out, round(live, 1), fresh

    @staticmethod
    def parse_metrics(text):
        m = {}
        for line in text.splitlines():
            if line.startswith("llamacpp:"):
                k, _, v = line.partition(" ")
                try:
                    m[k[9:]] = float(v)
                except ValueError:
                    pass
        return m

    def stats_for(self, base, model, now, key):
        q = ""
        if model is not None:
            q = "?model=" + urllib.parse.quote(model, safe="") + "&autoload=false"
        def slots_now():
            st, obj = http_json("GET", base + "/slots" + q, None, 1.5)
            return st, obj, time.time()   # stamp when the reading arrived
        f1 = self.pool.submit(slots_now)
        f2 = self.pool.submit(http, "GET", base + "/metrics" + q, None, 1.5)
        st1, slots, t1 = f1.result()
        st2, mtext = f2.result()
        view, live, fresh = self.slot_view(key, slots if st1 == 200 else [], t1)
        if fresh:
            # First sight of a generation: take a second reading right away so the
            # speed is measured now instead of showing 0 until the next poll.
            time.sleep(0.3)
            st3, again, t3 = slots_now()
            if st3 == 200:
                view, live, _ = self.slot_view(key, again, t3)
        met = self.parse_metrics(mtext) if st2 == 200 else {}
        return {"slots": view, "slots_ok": st1 == 200, "tps_live": live,
                "busy": sum(1 for s in view if s["busy"]),
                "tps_avg": round(met.get("predicted_tokens_seconds", 0.0), 1),
                "prompt_tps_avg": round(met.get("prompt_tokens_seconds", 0.0), 1),
                "tokens_out": int(met.get("tokens_predicted_total", 0)),
                "tokens_in": int(met.get("prompt_tokens_total", 0)),
                "deferred": int(met.get("requests_deferred", 0)),
                "ctx_peak": int(met.get("n_tokens_max", 0)),
                "busy_per_decode": round(met.get("n_busy_slots_per_decode", 0.0), 2),
                "drafted": int(met.get("spec_decode_num_draft_tokens_total", 0)),
                "draft_accepted": int(met.get("spec_decode_num_accepted_tokens_total", 0)),
                "raw": [met.get("prompt_tokens_total", 0.0), met.get("prompt_seconds_total", 0.0),
                        met.get("tokens_predicted_total", 0.0),
                        met.get("tokens_predicted_seconds_total", 0.0)] if st2 == 200 else None}

    def model_entry(self, m):
        st = m.get("status") or {}
        args = st.get("args") or []

        def arg(flag):
            return args[args.index(flag) + 1] if flag in args and args.index(flag) + 1 < len(args) else None
        path = arg("--model")
        if not path:
            return None
        size = None
        try:
            size = os.path.getsize(path)
        except Exception:
            pass
        value = st.get("value", "unknown")
        if st.get("failed"):
            value = "failed"
        ctx = arg("--ctx-size")
        iport = arg("--port")
        conf_ctx, conf_slots = split_ctx(ctx, arg("--parallel"))
        return {"id": m.get("id"), "path": path, "size": size, "status": value,
                "exit_code": st.get("exit_code"), "missing": size is None,
                "ctx": conf_ctx, "slots_conf": conf_slots,
                "vision": bool(arg("--mmproj")), "stats": None,
                "memory": memory_summary(m.get("memory")),
                "port": int(iport) if iport and iport.isdigit() and iport != "0" else None}

    def reap_dead_loaders(self, raw, models, now):
        """This llama.cpp build can leave a model on 'loading' forever after its
        process died during load. A loading model whose own port stays closed for
        3 seconds has no process behind it: clear it with an unload and report
        it as failed."""
        by_id = {e["id"]: e for e in models}
        still = {}
        for m in raw:
            e = by_id.get(m.get("id"))
            if not e:
                continue
            if e["status"] != "loading":
                if e["status"] == "unloaded" and e["id"] in self.local_failed:
                    e["status"] = "failed"
                continue
            args = (m.get("status") or {}).get("args") or []
            try:
                port = int(args[args.index("--port") + 1])
            except (ValueError, IndexError):
                continue
            if port and port_open(self.cfg["host"], port, 0.2):
                continue
            key = (e["id"], port)
            first = self.dead_since.get(key, now)
            still[key] = first
            if now - first >= 3.0:
                http("POST", self.base + "/models/unload", {"model": e["id"]}, timeout=5)
                self.local_failed.add(e["id"])
                e["status"] = "failed"
                still.pop(key, None)
                log(f"model {e['id']} died while loading; cleared")
        self.dead_since = still

    def watch_port(self, port, now, lst, procs):
        host = self.cfg["host"]
        name = self.cfg.get("watch_names", {}).get(str(port), "")
        entry = {"port": port, "name": name, "up": False, "llama": False, "model": None,
                 "pid": None, "stats": None, "note": ""}
        if not port_open(host, port):
            return entry
        entry["up"] = True
        pid = lst.get(port)
        entry["pid"] = pid
        entry["llama"] = is_llama(pid, procs)
        base = f"http://{host}:{port}"
        if not entry["llama"]:
            entry["note"] = "in use by " + procs.get(pid, (0, "another program"))[1]
            return entry
        st, props = http_json("GET", base + "/props", timeout=1.5)
        if st == 200 and isinstance(props, dict):
            mp = props.get("model_path") or ""
            entry["model"] = os.path.basename(mp) or props.get("model_alias")
        elif st == 503:
            entry["note"] = "loading model"
        elif st == 0:
            entry["note"] = "not answering"
        entry["stats"] = self.stats_for(base, None, now, f"watch{port}")
        return entry

    def track(self, models, now):
        """Keep the last 15 minutes of speed, queue and slot activity per loaded
        model, time how long requests queue, and note how much of a finished
        call's prompt came from the cache."""
        live = set()
        for e in models:
            st = e.get("stats")
            if e["status"] != "loaded" or not st:
                continue
            mid = e["id"]
            live.add(mid)
            slots = st.get("slots") or []
            hist = self.history.setdefault(mid, deque())
            hist.append([round(now, 1), st.get("tps_live") or 0, st.get("deferred") or 0,
                         [{"reading": 1, "writing": 2}.get(s.get("phase"), 0) for s in slots]])
            while hist and now - hist[0][0] > HISTORY_SECONDS:
                hist.popleft()
            if st.get("deferred"):
                self.wait_since.setdefault(mid, now)
            elif mid in self.wait_since:
                self.waits.append((now, mid, round(now - self.wait_since.pop(mid), 1)))
            recent = [w[2] for w in self.waits if w[1] == mid and now - w[0] <= 300]
            st["waits"] = {"count": len(recent), "longest": max(recent) if recent else 0,
                           "now": round(now - self.wait_since[mid], 1) if mid in self.wait_since else None}
            if st.get("slots_ok"):
                cur = {s["task"]: s.get("cached") or 0 for s in slots if s.get("busy")}
                prev = self.slot_cache.get(mid, {})
                gone = [t for t in prev if t not in cur]
                if gone:
                    self.done_cache[mid] = (now, sum(prev[t] for t in gone))
                self.slot_cache[mid] = cur
        for d in (self.history, self.wait_since, self.slot_cache, self.done_cache):
            for mid in [k for k in d if k not in live]:
                del d[mid]

    def history_view(self):
        out = {}
        with self.poll_lock:
            for mid, hist in self.history.items():
                rows = list(hist)
                width = max((len(r[3]) for r in rows), default=0)
                out[mid] = {"t": [r[0] for r in rows], "tps": [r[1] for r in rows], "queued": [r[2] for r in rows],
                            "slots": [[r[3][i] if i < len(r[3]) else 0 for r in rows] for i in range(width)]}
        return {"ok": True, "now": time.time(), "seconds": HISTORY_SECONDS, "models": out}

    def poll_once(self):
        with self.poll_lock:
            return self._poll_once()

    def _poll_once(self):
        now = time.time()
        procs = processes()
        with self.lock:
            phase, pid = self.phase, self.pid
        alive = self.router_alive() if phase in ("running", "stopped", "crashed") else False
        lst = None
        if phase in ("stopped", "crashed") and alive:
            lst = listeners()
            owner = lst.get(self.cfg["router_port"])
            if is_llama(owner, procs):
                with self.lock:
                    if self.phase in ("stopped", "crashed"):
                        self.phase, self.pid, self.message = "running", owner, ""
                        self.started_at = None
                        phase, pid = "running", owner
                self.write_pid(owner)
                log(f"adopted llama-server pid {owner}")
        elif phase == "running" and not is_llama(pid, procs):
            msg = "llama-server stopped unexpectedly."
            with self.lock:
                if self.phase == "running" and self.pid == pid:
                    kids = list(self.children)
                    self.phase, self.message = "crashed", msg
                    self.pid, self.proc, self.children, self.unloading = None, None, [], {}
                    self.started_at = None
                    phase = "crashed"
                else:
                    kids = []
            for k in kids:
                if is_llama(k, procs):
                    kill_pid(k, tree=False)
            self.clear_pid()
            log(msg)
        if phase == "running" and is_llama(pid, procs):
            kids = llama_children(pid, procs)
            with self.lock:
                if self.pid == pid:
                    self.children = kids

        models, models_ok = [], False
        if phase == "running" and alive:
            st, obj = http_json("GET", self.base + "/models", timeout=2.0)
            if st == 200 and isinstance(obj, dict):
                models_ok = True
                for m in obj.get("data", []):
                    e = self.model_entry(m)
                    if e:
                        models.append(e)
                self.reap_dead_loaders(obj.get("data", []), models, now)
                futs = {e["id"]: self.pool.submit(self.stats_for, self.base, e["id"], now, "router:" + e["id"])
                        for e in models if e["status"] == "loaded"}
                for e in models:
                    if e["id"] in futs:
                        try:
                            e["stats"] = futs[e["id"]].result(timeout=6)
                        except Exception:
                            e["stats"] = None
                self.track(models, now)
                self.record_calls(models, now)
                with self.lock:
                    for e in models:
                        dl = self.unloading.get(e["id"])
                        if dl is None:
                            continue
                        if e["status"] in ("loaded", "loading") and now < dl:
                            e["status"] = "unloading"
                        else:
                            self.unloading.pop(e["id"], None)
        if not models_ok:
            # Not running: list what models.ini would offer.
            cp = self.ini_sections()
            if cp is not None:
                for s in cp.sections():
                    if s in ("__top__", "*") or not cp.has_option(s, "model"):
                        continue
                    path = cp.get(s, "model")
                    size = os.path.getsize(path) if os.path.isfile(path) else None
                    cctx, cslots = self.ini_settings(cp, s)
                    models.append({"id": s, "path": path, "size": size, "status": "unloaded",
                                   "exit_code": None, "missing": size is None, "ctx": cctx,
                                   "slots_conf": cslots,
                                   "vision": cp.has_option(s, "mmproj"), "stats": None})
        models.sort(key=lambda e: e["id"].lower())

        ports = self.cfg["watch_ports"]
        if lst is None and any(port_open(self.cfg["host"], p, 0.15) for p in ports):
            lst = listeners()
        futs = [self.pool.submit(self.watch_port, p, now, lst or {}, procs) for p in ports]
        watched = []
        for p, f in zip(ports, futs):
            try:
                watched.append(f.result(timeout=8))
            except Exception:
                watched.append({"port": p, "name": "", "up": False, "llama": False, "model": None,
                                "pid": None, "stats": None, "note": "probe failed"})

        with self.lock:
            snap = {
                "ok": True, "ready": True, "time": now,
                "server": {"phase": self.phase, "pid": self.pid, "port": self.cfg["router_port"],
                           "responsive": alive if self.phase == "running" else None,
                           "uptime": int(now - self.started_at) if self.started_at and self.phase == "running" else None,
                           "message": self.message, "models_max": self.cfg["models_max"],
                           "exe": self.cfg["server_exe"], "url": self.base,
                           "children": len(self.children)},
                "models": models, "gpu": self.read_gpu(), "watched": watched,
                "log": tail(self.server_log, 120),
                "profile": {"names": self.profile_names(), "active": (self.active_profile() or {}).get("name"),
                            "applying": self.applying, "check": self.last_check},
                "calls": self.calls[-15:],
                "defaults": self.default_settings(),
                "events": list(self.events)[-30:],
            }
            self.snapshot = snap
        return snap

    def poll_loop(self):
        while True:
            t = time.time()
            try:
                self.poll_once()
            except Exception as e:
                log(f"poll error: {e!r}")
            time.sleep(max(0.2, 1.0 - (time.time() - t)))


APP = None


# --------------------------------------------------------------- web server

class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "llama-dashboard"

    def log_message(self, *a):
        pass

    def send_body(self, code, body, ctype):
        if isinstance(body, str):
            body = body.encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def send_json(self, obj, code=200):
        self.send_body(code, json.dumps(obj), "application/json")

    def host_ok(self):
        port = APP.cfg["dashboard_port"]
        return self.headers.get("Host", "") in (f"127.0.0.1:{port}", f"localhost:{port}")

    def do_GET(self):
        if not self.host_ok():
            return self.send_json({"ok": False, "error": "bad host"}, 403)
        path = self.path.split("?", 1)[0]
        if path in ("/", "/index.html"):
            try:
                with open(os.path.join(HERE, "index.html"), "rb") as f:
                    return self.send_body(200, f.read(), "text/html; charset=utf-8")
            except Exception:
                return self.send_body(500, "index.html is missing", "text/plain")
        if path == "/api/state":
            return self.send_json(APP.snapshot)
        if path == "/api/profiles":
            data, err = APP.load_profiles()
            return self.send_json({"ok": not err, "error": err, "profiles": data,
                                   "active": (APP.active_profile() or {}).get("name")})
        if path == "/api/profile/ready":
            q = urllib.parse.parse_qs(self.path.partition("?")[2])
            return self.send_json(APP.readiness((q.get("name") or [None])[0]))
        if path == "/api/calls":
            q = urllib.parse.parse_qs(self.path.partition("?")[2])
            try:
                n = max(1, min(5000, int((q.get("n") or ["200"])[0])))
            except ValueError:
                n = 200
            rows = []
            for line in tail(APP.calls_path, n, 4194304):
                try:
                    rows.append(json.loads(line))
                except Exception:
                    pass
            return self.send_json({"ok": True, "calls": rows})
        if path == "/api/history":
            return self.send_json(APP.history_view())
        if path == "/api/ping":
            return self.send_json({"ok": True, "app": "llama-dashboard"})
        self.send_json({"ok": False, "error": "not found"}, 404)

    def do_POST(self):
        port = APP.cfg["dashboard_port"]
        origin = self.headers.get("Origin")
        if (not self.host_ok() or self.headers.get("X-Llama-Dash") != "1"
                or (origin and origin not in (f"http://127.0.0.1:{port}", f"http://localhost:{port}"))):
            return self.send_json({"ok": False, "error": "forbidden"}, 403)
        try:
            n = int(self.headers.get("Content-Length") or 0)
            body = json.loads(self.rfile.read(n) or b"{}") if n else {}
            if not isinstance(body, dict):
                raise ValueError
        except Exception:
            return self.send_json({"ok": False, "error": "bad request body"}, 400)
        path = self.path.split("?", 1)[0]
        try:
            if path == "/api/server/start":
                r = APP.start()
            elif path == "/api/server/stop":
                r = APP.stop()
            elif path in ("/api/models/load", "/api/models/unload"):
                model = body.get("model")
                if not isinstance(model, str) or not model:
                    return self.send_json({"ok": False, "error": "model is required"}, 400)
                r = APP.load(model) if path.endswith("/load") else APP.unload(model)
            elif path == "/api/models/unload-all":
                r = APP.unload_all()
            elif path == "/api/models/settings":
                model, ctx, slots = body.get("model"), body.get("ctx"), body.get("slots")
                if not isinstance(model, str) or not model:
                    return self.send_json({"ok": False, "error": "model is required"}, 400)
                if slots in ("auto", 0):
                    slots = None
                r = APP.save_settings(model, ctx, slots, body.get("reload", True) is not False)
            elif path == "/api/models/rescan":
                r = APP.rescan_action()
            elif path == "/api/profile/apply":
                name = body.get("name")
                if not isinstance(name, str) or not name:
                    return self.send_json({"ok": False, "error": "name is required"}, 400)
                r = APP.apply_profile(name)
            elif path in ("/api/profile/add", "/api/profile/rename", "/api/profile/delete"):
                name = body.get("name")
                if not isinstance(name, str) or not name:
                    return self.send_json({"ok": False, "error": "name is required"}, 400)
                if path.endswith("/delete"):
                    r = APP.delete_profile(name)
                elif path.endswith("/rename"):
                    to = body.get("to")
                    if not isinstance(to, str):
                        return self.send_json({"ok": False, "error": "to is required"}, 400)
                    r = APP.rename_profile(name, to)
                else:
                    source, desc = body.get("from"), body.get("description", "")
                    if not (source is None or isinstance(source, str)) or not isinstance(desc, str):
                        return self.send_json({"ok": False, "error": "bad from or description"}, 400)
                    r = APP.add_profile(name, source, desc)
            elif path == "/api/watched/stop":
                p = body.get("port")
                if not isinstance(p, int):
                    return self.send_json({"ok": False, "error": "port is required"}, 400)
                r = APP.stop_watched(p)
            else:
                return self.send_json({"ok": False, "error": "not found"}, 404)
        except Exception as e:
            log(f"action {path} failed: {e!r}")
            r = {"ok": False, "error": f"Internal error: {e}"}
        try:
            APP.poll_once()
        except Exception:
            pass
        self.send_json(r)


class Server(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = False


def main():
    global APP
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", default=HERE, help="folder holding config.json, models.ini and logs")
    ap.add_argument("--open", action="store_true", help="open the dashboard in the browser")
    a = ap.parse_args()
    APP = App(os.path.abspath(a.dir))
    APP.load_config()
    port = APP.cfg["dashboard_port"]
    url = f"http://127.0.0.1:{port}/"
    try:
        srv = Server(("127.0.0.1", port), Handler)
    except OSError:
        st, obj = http_json("GET", url + "api/ping", timeout=2)
        if st == 200 and obj and obj.get("app") == "llama-dashboard":
            print("The dashboard is already running at " + url)
            if a.open:
                webbrowser.open(url)
            return 0
        print(f"Port {port} is in use by another program. Change dashboard_port in config.json.")
        return 2
    try:
        APP.ensure_preset()
    except Exception as e:
        log(f"could not create models.ini: {e}")
    APP.ensure_profiles()
    APP.adopt_on_boot()
    APP.load_active()
    APP.load_calls()
    try:
        APP.poll_once()
    except Exception as e:
        log(f"first poll failed: {e!r}")
    threading.Thread(target=APP.poll_loop, daemon=True).start()
    log(f"dashboard at {url} (data dir {APP.dir})")
    if a.open:
        webbrowser.open(url)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
