"""A small Python stand-in for fake-llama-server, for the lanes' selftests only. It follows docs/FAKE_LLAMA.md, and
nothing here is graded. Planted bugs (STANDIN_BUG) make it break one rule each, to prove a lane notices."""
import configparser
import hashlib
import json
import os
import select
import socket
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

BUGS = set(x for x in os.environ.get("STANDIN_BUG", "").split(",") if x)
DEFAULTS = {"build": "b9524", "load_ms": 200, "prompt_tps": 5000, "gen_tps": 200, "fail_load": [], "hang_load": [], "die_load": [],
            "no_output": [], "slow_start_ms": 0, "slots_block": None, "crash_after_calls": 0, "draft_accept": 0}


def conf():
    c = dict(DEFAULTS)
    for k, d in DEFAULTS.items():
        v = os.environ.get("FAKE_LLAMA_" + k.upper())
        if v is not None:
            c[k] = v.split(",") if isinstance(d, list) else v if k == "build" else v in ("1", "true") if d is None else float(v)
    try:
        with open(os.environ.get("FAKE_LLAMA_CONFIG", "")) as fh:
            c.update(json.load(fh))
    except (OSError, ValueError):
        pass
    if c["slots_block"] is None:
        c["slots_block"] = c["build"] == "b9524"
    return c


def log(s):
    sys.stdout.write(s + "\n")
    sys.stdout.flush()


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def send(self, code, obj, task=None, ctype="application/json", extra=None):
        b = obj if isinstance(obj, bytes) else json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(b)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        if task is not None:
            self.send_header("X-Fake-Task", str(task))
        self.end_headers()
        self.wfile.write(b)

    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        self.raw = self.rfile.read(n) if n else b""
        try:
            return json.loads(self.raw or b"{}")
        except ValueError:
            return {}

    def q(self):
        u = urllib.parse.urlsplit(self.path)
        return u.path, {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}

    def gone(self):
        r, _, _ = select.select([self.connection], [], [], 0)
        try:
            return bool(r) and self.connection.recv(1, socket.MSG_PEEK) == b""
        except OSError:
            return True


def err(code, msg, **kw):
    return {"error": dict({"code": code, "message": msg, "type": "invalid_request_error"}, **kw)}


class Server(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 128


# ------------------------------------------------------------------ one model

def arg(argv, *names, default=None):
    for n in names:
        if n in argv:
            return argv[argv.index(n) + 1]
    return default


def single(argv):
    path, port = arg(argv, "-m", "--model"), int(arg(argv, "--port"))
    mid = arg(argv, "--alias", default=os.path.basename(path)[:-5])
    total, par = int(arg(argv, "-c", "--ctx-size", default=4096)), int(arg(argv, "--parallel", "-np", default=0))
    n_ctx = total // par if par > 0 else total
    slots = [{"id": i, "content": [], "busy": False, "task": None, "prompt": 0, "done": 0, "decoded": 0, "want": 0, "used": 0, "at": 0, "cached": 0, "params": {}} for i in range(par if par > 0 else 4)]
    cv, met, tasks, waiting = threading.Condition(), {"pt": 0, "ps": 0.0, "ot": 0, "os": 0.0, "peak": 0}, [0], [0]
    c = conf()
    parent = os.getppid()
    if arg(argv, "--child"):
        def orphan():
            while os.getppid() == parent:
                time.sleep(0.2)
            os._exit(0)
        threading.Thread(target=orphan, daemon=True).start()
    if mid in c["fail_load"] or not os.path.isfile(path):
        time.sleep(0.1)
        log("llama_model_load: error loading model: " + path)
        sys.exit(1)
    if mid in c["die_load"]:
        time.sleep(0.1)
        os._exit(0)
    ready = [False]

    def note(task, status, prompt, reused, out, t0):
        share = conf()["draft_accept"]
        row = {"draft": out if share else 0, "draft_accepted": int(out * share) if share else 0, "model": mid, "task": task, "status": status, "prompt": prompt, "reused": reused, "out": out, "started": t0, "ended": time.time()}
        with open(os.environ["FAKE_LLAMA_LEDGER"], "a") as fh:
            fh.write(json.dumps(row) + "\n")

    class Child(H):
        def do_GET(self):
            p, _ = self.q()
            if not ready[0]:
                return self.send(503, err(503, "Loading model"))
            if p == "/health":
                return self.send(200, {"status": "ok"})
            if p == "/props":
                return self.send(200, {"model_path": path, "model_alias": mid, "total_slots": len(slots), "build_info": c["build"], "default_generation_settings": {"n_ctx": n_ctx}})
            if p in ("/v1/models", "/models"):
                return self.send(200, {"data": [{"id": mid}]})
            if p == "/metrics":
                rate = (lambda a, b: met[a] / met[b] if met[b] else 0)
                return self.send(200, "\n".join("llamacpp:%s %s" % kv for kv in (
                    ("prompt_tokens_total", met["pt"]), ("prompt_seconds_total", met["ps"]), ("tokens_predicted_total", met["ot"]), ("tokens_predicted_seconds_total", met["os"]),
                    ("predicted_tokens_seconds", rate("ot", "os")), ("prompt_tokens_seconds", rate("pt", "ps")), ("requests_deferred", waiting[0]), ("n_tokens_max", met["peak"]), ("n_busy_slots_per_decode", 1.0))).encode(), ctype="text/plain")
            if p == "/slots":
                while conf()["slots_block"] and any(s["busy"] and s["done"] < s["prompt"] for s in slots):
                    time.sleep(0.05)
                return self.send(200, [{"id": s["id"], "id_task": s["task"] if s["task"] is not None else -1, "n_ctx": n_ctx, "is_processing": s["busy"], "n_prompt_tokens": s["prompt"],
                                        "n_prompt_tokens_processed": s["done"], "n_prompt_tokens_cache": s["cached"], "params": s["params"],
                                        "next_token": [{"n_decoded": s["decoded"], "n_remain": s["want"] - s["decoded"]}]} for s in slots])
            self.send(404, err(404, "File Not Found"))

        def do_POST(self):
            b, (p, _) = self.body(), self.q()
            if p not in ("/completion", "/v1/completions", "/v1/chat/completions"):
                return self.send(404, err(404, "File Not Found"))
            chat, oai = "chat" in p, p.startswith("/v1")
            text = " ".join(str(m.get("content")) for m in b.get("messages", [])) if chat else str(b.get("prompt", ""))
            toks = text.split()
            want = b.get("n_predict") if b.get("n_predict") is not None else b.get("max_tokens") if b.get("max_tokens") is not None else 16
            c = conf()
            t0 = time.time()
            with cv:
                task, tasks[0] = tasks[0], tasks[0] + 1
            if len(toks) >= n_ctx + ("ctx_off_by_one" in BUGS):
                msg = "request (%d tokens) exceeds the available context size (%d tokens), try increasing it" % (len(toks), n_ctx)
                log("srv    send_error: task id = %d, error: %s" % (task, msg))
                note(task, "rejected", 0, 0, 0, t0)
                return self.send(400, err(400, msg, n_prompt_tokens=len(toks), n_ctx=n_ctx), task)

            def common(s):
                k = 0
                for x, y in zip(s["content"], toks):
                    if x != y:
                        break
                    k += 1
                return k
            with cv:
                while True:
                    idle = [s for s in slots if not s["busy"]]
                    if idle:
                        break
                    waiting[0] += 1
                    cv.wait()
                    waiting[0] -= 1
                s = max(idle, key=lambda s: (common(s), -s["at"]))
                reused = max(0, min(common(s), len(toks) - 1)) if b.get("cache_prompt", True) else 0
                if "no_reuse" in BUGS:
                    reused = 0
                new = len(toks) - reused
                s.update(busy=True, task=task, prompt=len(toks), done=reused, decoded=0, want=want, content=list(toks), cached=reused, params={"temperature": b.get("temperature", 0.8), "top_k": b.get("top_k", 40), "top_p": b.get("top_p", 0.95), "min_p": 0.05, "repeat_penalty": 1.0, "n_predict": want})
            if mid in c["no_output"]:
                with cv:
                    s["busy"] = False
                    cv.notify_all()
                log("srv    send_error: task id = %d, error: no output" % task)
                note(task, "error", new, reused, 0, t0)
                return self.send(500, err(500, "no output"), task)
            log("slot launch_slot_: id  %d | task %d | processing task, is_child = 0" % (s["id"], task))
            ts, cancelled = time.time(), False
            end = ts + new / c["prompt_tps"]
            while time.time() < end and not cancelled:
                time.sleep(min(0.05, max(0, end - time.time())))
                s["done"] = min(len(toks) - 1, reused + int(new * (1 - max(0, end - time.time()) / (new / c["prompt_tps"]))))
                cancelled = self.gone()
            s["done"] = len(toks)
            tp = time.time() - ts
            seed = hashlib.sha256(" ".join(toks).encode()).digest()
            out, truncated, tg = [], 0, time.time()
            stream = bool(b.get("stream"))
            probs = []

            def shape(content, stop, final=False):
                usage = {"prompt_tokens": len(toks), "completion_tokens": len(out), "total_tokens": len(toks) + len(out)}
                if not oai:
                    d = {"content": content, "stop": stop, "id_slot": s["id"], "model": mid}
                    if final:
                        d.update(tokens_predicted=len(out), tokens_evaluated=len(toks), timings={"prompt_n": new, "prompt_ms": tp * 1e3, "predicted_n": len(out), "cache_n": reused}, truncated=bool(truncated))
                    if final and probs:
                        d["completion_probabilities"] = probs
                    return d
                key = ("delta" if stream else "message") if chat else None
                ch = {"index": 0, "finish_reason": "length" if stop else None}
                ch.update({key: dict({"content": content}, **({} if stream else {"role": "assistant"}))} if chat else {"text": content})
                return dict({"id": "chatcmpl-%d" % task, "created": int(time.time()), "model": mid, "object": "chat.completion", "choices": [ch]}, **({"usage": usage} if final else {}))

            def chunk(b):
                self.wfile.write(b"%x\r\n%s\r\n" % (len(b), b))
                self.wfile.flush()
            if stream and not cancelled:
                self.send_response(200)
                for k, v in (("Content-Type", "text/event-stream"), ("Transfer-Encoding", "chunked"), ("X-Fake-Task", str(task))):
                    self.send_header(k, v)
                self.end_headers()
            while len(out) < want and not cancelled:
                if len(toks) + len(out) >= n_ctx:
                    truncated = 1
                    break
                i = len(out)
                w = "w%02x%s" % (seed[i % 32], "abcdefghij"[i % 10])
                out.append(w)
                s["decoded"], met["os"] = len(out), met["os"] + 1 / c["gen_tps"]
                if b.get("n_probs"):
                    n = int(b["n_probs"])
                    ps = [0.5 / (j + 1) / 2 for j in range(n)]
                    alts = [{"id": j, "token": (w if j == 0 else "alt%d" % j), "prob": pr, "logprob": __import__("math").log(pr)} for j, pr in enumerate(ps)]
                    probs.append(dict(alts[0], top_logprobs=alts, top_probs=alts))
                due = tg + len(out) / conf()["gen_tps"]
                while time.time() < due:
                    time.sleep(max(0, min(0.05, due - time.time())))
                try:
                    if stream:
                        chunk(b"data: " + json.dumps(shape(w + " ", False)).encode() + b"\n\n")
                    cancelled = len(out) < want and self.gone()
                except OSError:
                    cancelled = True
            gt = max(time.time() - tg, 1e-4)
            if new:
                log("slot print_timing: id  %d | task %d | " % (s["id"], task))
                log("prompt eval time = %10.2f ms / %5d tokens (%8.2f ms per token, %8.2f tokens per second)" % (tp * 1e3, new, tp * 1e3 / new, new / max(tp, 1e-6)))
                log("       eval time = %10.2f ms / %5d tokens (%8.2f ms per token, %8.2f tokens per second)" % (gt * 1e3, len(out), gt * 1e3 / max(len(out), 1), len(out) / gt))
                log("      total time = %10.2f ms / %5d tokens" % ((tp + gt) * 1e3, new + len(out)))
            log("slot      release: id  %d | task %d | stop processing: n_tokens = %d, truncated = %d" % (s["id"], task, reused + new + len(out) - 1, truncated))
            note(task, "cancelled" if cancelled else "truncated" if truncated else "ok", new, reused, len(out), t0)
            with cv:
                met["pt"], met["ps"], met["ot"], met["peak"] = met["pt"] + new, met["ps"] + tp, met["ot"] + len(out), max(met["peak"], len(toks) + len(out) - 1)
                s.update(busy=False, content=toks + out[:-1], used=len(toks) + len(out), at=time.time())
                cv.notify_all()
            try:
                if stream and not cancelled:
                    chunk(b"data: " + json.dumps(shape("", True, True)).encode() + b"\n\n")
                    if oai:
                        chunk(b"data: [DONE]\n\n")
                    self.wfile.write(b"0\r\n\r\n")
                elif not stream and not cancelled:
                    self.send(200, shape(" ".join(out), True, True), task)
                if cancelled:
                    self.close_connection = True
            except OSError:
                pass
    srv = Server(("127.0.0.1", port), Child)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    if mid in c["hang_load"]:
        threading.Event().wait()
    time.sleep(c["load_ms"] / 1e3)
    ready[0] = True
    log("main: server is listening on http://127.0.0.1:%d" % port)
    threading.Event().wait()


# ------------------------------------------------------------------ the router

def router(argv):
    preset, nmax, port = arg(argv, "--models-preset"), int(arg(argv, "--models-max", default=4)), int(arg(argv, "--port"))
    if not os.environ.get("FAKE_LLAMA_LEDGER"):
        import tempfile
        fd, os.environ["FAKE_LLAMA_LEDGER"] = tempfile.mkstemp()
        os.close(fd)
    lock, kids, opener = threading.RLock(), {}, urllib.request.build_opener(urllib.request.ProxyHandler({}))
    finished = [0]
    t_start = time.time()

    def sections():
        cp = configparser.ConfigParser(interpolation=None, strict=False)
        cp.optionxform = str
        with open(preset) as fh:
            cp.read_string("[__top__]\n" + fh.read())
        star = dict(cp.items("*")) if cp.has_section("*") else {}
        return {s: dict(star, **dict(cp.items(s))) for s in cp.sections() if s not in ("__top__", "*") and cp.has_option(s, "model")}

    def args_of(mid, o, port):
        a = [argv[0], "--model", o["model"], "--alias", mid, "--port", str(port), "--ctx-size", str(o.get("c") or o.get("ctx-size") or 4096)]
        n = o.get("parallel") or o.get("np")
        a += ["--parallel", str(n)] if n else []
        return a + (["--mmproj", o["mmproj"]] if o.get("mmproj") else [])
    secs = [sections()]

    def view(mid):
        k = kids.get(mid)
        st = {"value": "unloaded", "args": args_of(mid, secs[0].get(mid) or k["opts"], k["port"] if k else 0)}
        if k:
            rc = k["proc"].poll()
            if k["value"] == "loading" and rc is None:
                try:
                    if opener.open("http://127.0.0.1:%d/health" % k["port"], timeout=0.5).status == 200:
                        k["value"] = "loaded"
                except OSError:
                    pass
            if rc is not None and not k.get("ended"):
                if mid in conf()["die_load"] and k["value"] == "loading":
                    pass
                else:
                    k["ended"], k["value"], k["code"] = True, "unloaded", rc
            st["value"] = k["value"]
            if k.get("code") and not k.get("asked"):
                st.update(failed=True, exit_code=k["code"])
        return {"id": mid, "status": st}

    def drop(mid):
        k = kids.get(mid)
        if k:
            k["asked"] = True
            k["proc"].kill()
            k["proc"].wait()
            k["value"], k["ended"] = "unloaded", True

    class Router(H):
        def do_GET(self):
            p, q = self.q()
            if time.time() - t_start < conf()["slow_start_ms"] / 1e3:
                return self.send(503, err(503, "starting"))
            if p == "/health":
                return self.send(200, {"status": "ok"})
            if p == "/props":
                return self.send(200, {"role": "router", "build_info": conf()["build"]})
            if p in ("/models", "/v1/models"):
                with lock:
                    if q.get("reload"):
                        old, secs[0] = secs[0], sections()
                        for mid, k in kids.items():
                            if k["value"] in ("loaded", "loading") and old.get(mid) != secs[0].get(mid):
                                drop(mid)
                    return self.send(200, {"object": "list", "data": [view(m) for m in secs[0]]})
            if p == "/fake/ledger":
                try:
                    with open(os.environ["FAKE_LLAMA_LEDGER"]) as fh:
                        return self.send(200, [json.loads(x) for x in fh])
                except OSError:
                    return self.send(200, [])
            if q.get("model"):
                return self.forward(q["model"])
            self.send(404, err(404, "File Not Found"))

        def do_POST(self):
            b, (p, _) = self.body(), self.q()
            mid = b.get("model")
            if p == "/models/load":
                with lock:
                    if mid not in secs[0]:
                        return self.send(404, err(404, "model not found"))
                    k = kids.get(mid)
                    if k and view(mid)["status"]["value"] in ("loaded", "loading"):
                        return self.send(400, err(400, "model is already running"))
                    up = sorted((x for x in kids if kids[x]["value"] in ("loaded", "loading")), key=lambda x: kids[x]["at"])
                    while len(up) >= nmax:
                        drop(up.pop(0))
                    with socket.socket() as s:
                        s.bind(("127.0.0.1", 0))
                        cport = s.getsockname()[1]
                    a = args_of(mid, secs[0][mid], cport)
                    env = dict(os.environ)
                    kids[mid] = {"proc": subprocess.Popen(a + ["--child", "1"], env=env, stdin=subprocess.DEVNULL), "port": cport, "value": "loading", "at": time.time(), "opts": secs[0][mid]}
                return self.send(200, {"success": True})
            if p == "/models/unload":
                with lock:
                    if mid not in secs[0]:
                        return self.send(404, err(404, "model not found"))
                    if not kids.get(mid) or view(mid)["status"]["value"] == "unloaded":
                        return self.send(400, err(400, "model is not running"))
                    drop(mid)
                return self.send(200, {"success": True})
            if mid:
                return self.forward(mid)
            self.send(400, err(400, "model is required"))

        def forward(self, mid):
            with lock:
                known = mid in secs[0]
                k = kids.get(mid)
                up = known and k and view(mid)["status"]["value"] == "loaded"
            if not up:
                return self.send(400 if known else 404, err(400, "model is not loaded" if known else "model not found"))
            k["at"] = time.time()
            import http.client
            c = http.client.HTTPConnection("127.0.0.1", k["port"], timeout=600)
            try:
                c.request(self.command, self.path, getattr(self, "raw", None), {"Content-Type": "application/json"})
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
                self.send_response(r.status)
                for h, v in r.getheaders():
                    if h.lower() not in ("server", "date"):
                        self.send_header(h, v)
                self.end_headers()
                chunked = r.getheader("Transfer-Encoding")
                while True:
                    b = r.read1(65536)
                    if not b:
                        break
                    self.wfile.write(b"%x\r\n%s\r\n" % (len(b), b) if chunked else b)
                    self.wfile.flush()
                if chunked:
                    self.wfile.write(b"0\r\n\r\n")
            except (OSError, IndexError, http.client.HTTPException):
                self.close_connection = True
            finally:
                if c.sock:
                    try:
                        c.sock.shutdown(socket.SHUT_RDWR)
                    except OSError:
                        pass
                c.close()
                if self.command == "POST":
                    finished[0] += 1
                    n = conf()["crash_after_calls"]
                    if n and finished[0] >= n:
                        threading.Timer(0.1, lambda: os._exit(1)).start()
    log("srv    router: listening on http://127.0.0.1:%d" % port)
    Server((arg(argv, "--host", default="127.0.0.1"), port), Router).serve_forever()


def fit(argv):
    path, c = arg(argv, "-m", "--model"), int(arg(argv, "-c", "--ctx-size", default=4096))
    print("CUDA0 %d %d 100" % (os.path.getsize(path) // 1048576, c // 32))


def main(argv):
    if os.path.basename(argv[0]).startswith("llama-fit-params") or argv[1:3] == ["-fitp", "on"]:
        return fit(argv)
    return router(argv) if "--models-preset" in argv else single(argv)
