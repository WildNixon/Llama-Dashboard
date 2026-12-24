"""G10: Clean up, optimize and prune. Prereg: gym/prereg/G10.json. Contract: gym/contracts/G10-artifacts.md.

The tree is read as text for what must be gone, and the program is measured against the commit before the clean-up: that
commit is unpacked with `git archive` into the run folder and built there, so the checkout is not touched. Both programs
run at the same time under the same load, or take turns. Selftest: run with no argument (it plants a small repository).
"""
from __future__ import annotations

import contextlib
import json
import os
import re
import shutil
import sqlite3
import statistics
import subprocess
import sys
import tarfile
import time
import tomllib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dash_rig as R  # noqa: E402
from dash_rig import Miss, call, wait, words  # noqa: E402

LANE, TITLE, GRADER_VERSION = "G10", "Clean up, optimize and prune: nothing left over, nothing slower, nothing broken", "g10-v2"
WORSE = 1.10  # the contract's 10 percent
# Differences below these are noise on any machine and count as equal: percent of one core, MiB, bytes, ms, ms.
FLOOR = {"idle_cpu": 0.15, "idle_memory": 1.0, "exe_size": 0, "page_size": 0, "start_time": 25.0, "history_30d": 8.0}
NAMES = {"idle_cpu": r"idle.*(cpu|processor)|(cpu|processor).*idle", "idle_memory": r"memory", "exe_size": r"\bexe\b|program size|binary", "page_size": r"\bpage\b", "start_time": r"\bstart|launch", "history_30d": r"history"}
LANES = ["G%d" % i for i in range(1, 9)]
RECORDS = ("gym/series/", "gym/grades/", "gym/charts/", "docs/progress", "docs/reviews/")  # what may change after a counted PASS
HISTORY_DOCS = ("docs/ACTION_PLAN.md", "docs/progress", "docs/reviews/", "docs/handoff/", "docs/research/", "docs/decisions/", "gym/", ".foundry/", ".claude/", "scripts/foundry/")


def git(root, *args):
    r = subprocess.run(["git", "-C", root] + list(args), capture_output=True, text=True, timeout=120)
    if r.returncode:
        raise Miss("git %s" % " ".join(args[:3]), "exit 0", r.stderr[:300])
    return r.stdout


def read(root, name):
    with open(os.path.join(root, name), encoding="utf-8", errors="replace") as fh:
        return fh.read()


def is_worse(key, old, new):
    return new > old * WORSE and new - old > FLOOR[key]


# ------------------------------------------------------------------------------------------ the tree as text

CODE = re.compile(r"^(?:(?:let|use|pub|return|const|static)\b.*;|(?:if|for|while|match|fn|pub fn|async fn|impl|else)\b.*\{|[\w.:]+(?:\(.*\))?(?:\.\w+\(.*\))*\??;|[\w.\[\]]+\s*[-+*/]?=\s*.+;|\}\s*(?:else\s*\{)?[;,)]*)$")


def leftovers(text):
    """[(line number, what)] of things a clean-up takes out, in one Rust file."""
    out = []
    for i, line in enumerate(text.splitlines(), 1):
        s = line.strip()
        m = re.match(r"//(?![/!])\s?(.*)", s)
        if m:
            if CODE.match(m.group(1).strip()):
                out.append((i, "commented-out code: " + s[:80]))
            continue
        for what, pat in (("todo!", r"\b(?:todo|unimplemented)!\s*[(\[{]"), ("dbg!", r"\bdbg!\s*\("), ("allow(dead_code)", r"allow\([^)]*\bdead_code\b")):
            if re.search(pat, re.sub(r'"(?:\\.|[^"\\])*"', '""', s)):
                out.append((i, what))
    return out


def unused_dependencies(root, files):
    """Dependencies no source of their crate names. One kept for a reason has a comment on its line."""
    out, used = [], set()
    for f in files:
        if not (f.endswith("Cargo.toml") and f.startswith("crates/")):
            continue
        d, raw = os.path.dirname(f), read(root, f)
        doc = tomllib.loads(raw)
        src = "\n".join(read(root, x) for x in files if x.startswith(d + "/") and x.endswith(".rs"))
        tables = [doc.get(k) or {} for k in ("dependencies", "dev-dependencies", "build-dependencies")]
        for t in (doc.get("target") or {}).values():
            tables += [t.get(k) or {} for k in ("dependencies", "dev-dependencies", "build-dependencies")]
        for t in tables:
            for name in t:
                used.add(name)
                line = next((x for x in raw.splitlines() if re.match(r'\s*"?%s"?\s*[=.]' % re.escape(name), x)), "")
                if not re.search(r"\b%s\b" % re.escape(name.replace("-", "_")), src) and "#" not in line:
                    out.append("%s in %s" % (name, f))
    shared = (tomllib.loads(read(root, "Cargo.toml")).get("workspace") or {}).get("dependencies") or {}
    return out + ["%s in Cargo.toml [workspace.dependencies]" % n for n in shared if n not in used]


def dead_references(root, files, docs):
    """Links, paths and source files a doc names that are not in the tree, and config keys the code does not know."""
    out, tops, names = [], {f.split("/")[0] for f in files if "/" in f}, {os.path.basename(f) for f in files}
    folders = {"/".join(f.split("/")[:i]) for f in files for i in range(1, f.count("/") + 1)}
    for doc in docs:
        text = re.sub(r"^```.*?^```", "", read(root, doc), flags=re.S | re.M)
        for link in re.findall(r"\]\(([^)#\s]+)[^)]*\)", text):
            if not re.match(r"[a-z]+:", link):
                p = os.path.normpath(os.path.join(os.path.dirname(doc), link))
                if p not in files and p not in folders:
                    out.append("%s links to %s" % (doc, link))
        for tok in re.findall(r"`([^`\n]+)`", text):
            tok = tok.strip().replace("\\", "/").rstrip("/")
            if re.search(r"[<>*{}\s$]", tok) or tok.startswith(("/", "~")):
                continue
            top = tok.split("/")[0]
            if "/" in tok and top in tops and top not in ("projects", "target", "out", "logs") and tok not in files and tok not in folders:
                out.append("%s names %s" % (doc, tok))
            elif "/" not in tok and re.fullmatch(r"[\w-]+\.(py|rs|md|bat)", tok) and tok not in names:
                out.append("%s names %s" % (doc, tok))
    if "docs/API.md" in files:
        table = re.search(r"^\| Key \| Default \| Meaning \|\n\|[-| ]+\|\n((?:\|.*\n)+)", read(root, "docs/API.md"), re.M)
        code = "\n".join(read(root, f) for f in files if f.startswith("crates/") and f.endswith(".rs"))
        out += ["docs/API.md names the setting %s, which no source has" % k for k in re.findall(r"^\| `(\w+)`", table.group(1), re.M) if not re.search(r"\b%s\b" % k, code)] if table else []
    return out


def open_findings(text):
    """(findings, those neither fixed nor answered) of a review: a list item, table row or heading that starts with an id such as F1."""
    lines, found, bad = text.splitlines(), [], []
    at = [i for i, x in enumerate(lines) if re.match(r"\s*(?:[-*|#]+\s*)*\**[A-Z]{1,3}-?\d+\b", x)]
    for a, b in zip(at, at[1:] + [len(lines)]):
        found.append(lines[a].strip())
        if not re.search(r"\b(fixed|answered)\b", "\n".join(lines[a:b]), re.I):
            bad.append(lines[a].strip()[:100])
    return found, bad


# ------------------------------------------------------------------------------------------ the two programs

def unpack(root, commit, to):
    os.makedirs(to)
    tar = to + ".tar"
    with open(tar, "wb") as fh:
        subprocess.run(["git", "-C", root, "archive", "--format=tar", commit], stdout=fh, check=True, timeout=120)
    with tarfile.open(tar) as t:
        t.extractall(to, filter="data")
    os.remove(tar)


def ticks(pid):
    """Processor seconds of a process and of the children it has waited for."""
    with open("/proc/%d/stat" % pid) as fh:
        f = fh.read().rsplit(")", 1)[1].split()
    return sum(int(x) for x in f[11:15]) / os.sysconf("SC_CLK_TCK")


def memory(pid):
    with open("/proc/%d/smaps_rollup" % pid) as fh:
        return int(re.search(r"^Pss:\s+(\d+)", fh.read(), re.M).group(1)) / 1024


def page_bytes(w):
    """The page and everything of its own that it loads."""
    seen, todo = {}, ["/"]
    while todo:
        p = todo.pop()
        r = w.get(p)
        if p in seen or r.status != 200:
            continue
        seen[p] = len(r.body)
        if p == "/" or p.endswith((".js", ".css", ".mjs")):
            todo += [os.path.normpath(os.path.join(os.path.dirname(p), x)) for x in re.findall(r"""["'(]((?:\./|/)?[\w./-]+\.(?:js|mjs|css|wasm|svg|png|woff2))["')?]""", r.text)]
    return sum(seen.values())


def stretch(path, days=30):
    """Fill a dash.db with a month: its own rows, copied back in time, whatever its tables are called.
    Returns ({table: rows}, tables with a time in them that would not take the copies)."""
    now, made, short = time.time(), {}, []
    db = sqlite3.connect(path)
    for (t,) in db.execute("select name from sqlite_master where type = 'table' and name not like 'sqlite_%'").fetchall():
        info = db.execute('pragma table_info("%s")' % t).fetchall()
        n = db.execute('select count(*) from "%s"' % t).fetchone()[0]
        unit = {}
        for c in info:
            v = db.execute('select max("%s") from "%s"' % (c[1], t)).fetchone()[0]
            for k in (1, 1000, 1 / 60):  # seconds, milliseconds, whole minutes
                if isinstance(v, (int, float)) and now - 86400 < v / k < now + 3600:
                    unit[c[1]] = k
        if not unit or n < (1 if any(c[5] and c[1] in unit for c in info) else 10):  # a table keyed by time is a series, however short
            continue
        db.execute('create temp table origin as select * from "%s"' % t)  # some tables have no rowid to tell the old rows by
        copies = max(1, 45000 // n)  # about one a minute
        keys = {c[2] for i in db.execute('pragma index_list("%s")' % t).fetchall() if i[2] for c in db.execute('pragma index_info("%s")' % i[1]).fetchall()}
        alone = sum(1 for c in info if c[5]) == 1  # an id that counts up by itself is left out; a part of a longer key is not
        cols = [c for c in info if not (c[5] and alone and c[1] not in unit and str(c[2]).upper() == "INTEGER")]
        for nudge in (False, True):  # a second try moves whole numbers that must be unique
            pick = ['"%s" - i * %f' % (c[1], days * 86400.0 / copies * unit[c[1]]) if c[1] in unit else '"%s" + i * 1000000' % c[1] if nudge and c[1] in keys and "INT" in str(c[2]).upper() else '"%s"' % c[1] for c in cols]
            pick = ["cast(%s as integer)" % p if c[1] in unit and "INT" in str(c[2]).upper() else p for p, c in zip(pick, cols)]
            db.execute('with recursive k(i) as (select 1 union all select i + 1 from k where i < %d) insert or ignore into "%s" (%s) select %s from temp.origin, k'
                       % (copies, t, ", ".join('"%s"' % c[1] for c in cols), ", ".join(pick)))
            made[t] = db.execute('select count(*) from "%s"' % t).fetchone()[0]
            if made[t] > n * copies / 2:
                break
        else:
            short.append(t)
        db.execute("drop table temp.origin")
    db.commit()
    db.close()
    return made, short


def in_turn(ws, i):
    """Both programs, the first one changing each round: going second must not cost or gain anything."""
    return list(enumerate(ws))[::-1 if i % 2 else 1]


def paired(t):
    """[before, after] of two lists of times taken in turn: the usual time before, and that times the usual ratio within a round.
    A busy moment of the machine falls on both of a round, so it does not count for or against either."""
    old = statistics.median(t[0])
    return [old, old * statistics.median(b / a for a, b in zip(*t))]


def measure(run, old, new, facts):
    """{key: (old, new)}, with both programs under the same load."""
    ws = [run.world(n, bins=b, fake={"load_ms": 50}) for n, b in (("before", old), ("after", new))]
    for w in ws:
        w.up("alpha", "beta")
        for i in range(24):
            w.gen("alpha", words("m%d" % i, 20), 10)
        wait(lambda w=w: len(w.calls()) >= 24, 8, "24 rows")
    time.sleep(12 if run.wants("G10-IDLE") or run.wants("G10-HISTORY") else 0)  # settle, and let some samples be stored
    with run.unit("G10-IDLE") if run.wants("G10-IDLE") else contextlib.suppress(R.Stop):
        if not run.wants("G10-IDLE"):
            raise R.Stop()
        cpu, mem = ([], []), ([], [])
        for _ in range(5):
            a, t0 = [ticks(w.dash.pid) for w in ws], time.time()
            time.sleep(7)
            for k, w in enumerate(ws):
                cpu[k].append(100 * (ticks(w.dash.pid) - a[k]) / (time.time() - t0))
                mem[k].append(memory(w.dash.pid))
        facts["idle_cpu"], facts["idle_memory"] = ([statistics.median(x) for x in y] for y in (cpu, mem))
        told(run, facts, "idle_cpu", "percent of a core with 2 models loaded and nobody asking")
        told(run, facts, "idle_memory", "MiB with 2 models loaded and nobody asking")
    with run.unit("G10-SIZE"):
        facts["exe_size"] = [os.path.getsize(b.dash[0]) for b in (old, new)]
        facts["page_size"] = [page_bytes(w) for w in ws]
        told(run, facts, "exe_size", "bytes of the program")
        told(run, facts, "page_size", "bytes of the page and what it loads")
    if not (run.wants("G10-START") or run.wants("G10-HISTORY")):
        return
    for w in ws:
        w.ok("/api/server/stop")
        w.end_dash()
    with run.unit("G10-START"):
        t = ([], [])
        for i in range(10):
            for k, w in in_turn(ws, i):
                t0 = time.time()
                w.dash = w.spawn(w.bins.dash + ["--dir", w.data], "dash.out")
                while call("GET", w.url + "/api/ping", timeout=1).status != 200:
                    if time.time() - t0 > 15:
                        raise Miss("llama-dash answers after its start", "within 15 s", "nothing")
                    time.sleep(0.002)
                t[k].append(1000 * (time.time() - t0))
                w.end_dash()
        facts["start_time"] = paired(t)
        told(run, facts, "start_time", "ms from launch to the first answer")
    with run.unit("G10-HISTORY"):
        src = os.path.join(ws[0].data, "dash.db")
        rows, short = stretch(src)
        run.note("rows after filling a month: %s" % rows)
        if short:
            run.blocked("G10-HISTORY", "this lane could not fill %s of dash.db with a month" % ", ".join(short))
            return
        for f in os.listdir(ws[1].data):
            if f.startswith("dash.db"):
                os.remove(os.path.join(ws[1].data, f))
        for f in os.listdir(ws[0].data):
            if f.startswith("dash.db"):
                shutil.copy2(os.path.join(ws[0].data, f), ws[1].data)
        for w in ws:
            w.start_dash()
        now = time.time()
        ask = lambda w, k, n=300: w.fetch("/api/history?metric=%s&from=%f&to=%f&points=%d" % (k, now - 30 * 86400, now, n), 60)  # noqa: E731
        for w in ws:
            v = [p["v"] for s in ask(w, "tps", 30)["series"] if s["model"] in (None, "alpha") for p in s["points"]]
            if sum(x is not None for x in v) < 20:
                run.blocked("G10-HISTORY", "this lane could not fill dash.db of '%s' with a month: %d of 30 days have a value" % (w.name, sum(x is not None for x in v)))
                return
        for w in ws:  # the program may tidy its month first: measured once it is quiet
            for _ in range(20):
                a = ticks(w.dash.pid)
                time.sleep(1)
                if ticks(w.dash.pid) - a < 0.05:
                    break
        t = ([], [])
        for i in range(30):
            for k, w in in_turn(ws, i):
                t0 = time.time()
                for key in ("tps", "ttft_p95", "vram", "calls"):
                    ask(w, key)
                t[k].append(1000 * (time.time() - t0))
        facts["history_30d"] = paired(t)
        run.note("history_30d, plain medians: %s" % [round(statistics.median(x), 2) for x in t])
        told(run, facts, "history_30d", "ms for four 30-day histories")


def told(run, facts, key, what):
    old, new = facts[key]
    run.note("%s: %s before, %s after" % (key, round(old, 3), round(new, 3)))
    run.check("%s: at most 10 percent above the %.6g before, or within %g of it" % (what, old, FLOOR[key]), "le", round(max(old * WORSE, old + FLOOR[key]), 6), round(new, 6))


# ------------------------------------------------------------------------------------------ the scenario

def heavy(run):
    root, cargo, planted = run.bins.root, ["cargo"], None
    if run.bins.stand_in:
        planted = plant(run)
        root, cargo = planted, [sys.executable, os.path.join(run.dir, "cargo.py")]
    files = [f for f in git(root, "ls-files").splitlines() if os.path.exists(os.path.join(root, f))]
    base = read(root, "docs/progress/cleanup-base.txt").split()[0] if "docs/progress/cleanup-base.txt" in files else None
    ours = [f for f in files if f.startswith("crates/") and f.endswith(".rs")]
    with run.unit("G10-LEFTOVERS"):
        run.need("Rust files under crates/", "ge", 1, len(ours))
        run.check("todo!, dbg!, allow(dead_code) and commented-out code", "eq", [], ["%s:%d %s" % (f, n, what) for f in ours for n, what in leftovers(read(root, f))][:12])
        run.control("planted-leftovers", "eq", [], leftovers("fn a() {\n    // let old = compute(1);\n    dbg!(2);\n}\n"))
    with run.unit("G10-DEPS"):
        run.check("dependencies nobody uses", "eq", [], unused_dependencies(root, files)[:12])
    with run.unit("G10-FILES"):
        run.check("tracked .bak files", "eq", [], [f for f in files if ".bak" in os.path.basename(f)])
        run.check("files that must stay until the PC run", "eq", [], [f for f in ("launcher.py", "index.html", "test_dashboard.py", "start_dashboard.bat") if f not in files])
    with run.unit("G10-DOCS"):
        docs = [f for f in files if f.endswith(".md") and not f.startswith(HISTORY_DOCS)]
        run.need("docs to read", "ge", 1, len(docs))
        run.check("docs that name what is not there", "eq", [], dead_references(root, files, docs)[:12])
    with run.unit("G10-LINT"):
        for args in (["fmt", "--check"], ["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]):
            if not planted and not shutil.which("cargo-" + args[0]):
                run.blocked("G10-LINT", "this machine has no cargo %s (rustup component add)" % args[0])
                break
            rc, out = R.run_command(cargo + args, root, os.path.join(run.dir, "cargo-%s.log" % args[0]), 1200)
            run.check("cargo %s: exit code (%s)" % (" ".join(args), out[-300:].strip()), "eq", 0, rc)
    if not base:
        for u in ("REVIEW", "API", "LANES", "IDLE", "SIZE", "START", "HISTORY", "GAINS"):
            run.blocked("G10-" + u, "docs/progress/cleanup-base.txt does not name the commit before the clean-up yet")
        return
    base = git(root, "rev-parse", "--verify", base + "^{commit}").strip()
    with run.unit("G10-REVIEW"):
        new = [f for f in git(root, "diff", "--name-only", "--diff-filter=AM", base, "HEAD", "--", "docs/reviews").splitlines() if f.endswith(".md")]
        run.need("reviews in docs/reviews/ since the commit before", "ge", 1, len(new))
        got = [open_findings(read(root, f)) for f in new]
        run.check("findings with an id, such as F1", "ge", 1, sum(len(a) for a, _ in got))
        run.check("findings neither fixed nor answered", "eq", [], [x for _, b in got for x in b][:12])
        run.check("a line 'Reviewer:' says who read it", "eq", [], [f for f in new if not re.search(r"^\W*reviewer\W*:\W*\w+", read(root, f), re.I | re.M)])
    with run.unit("G10-API"):
        run.check("docs/API.md is as it was before the clean-up", "eq", "", git(root, "diff", "--stat", base, "HEAD", "--", "docs/API.md").strip())
    with run.unit("G10-LANES"):
        for lane in LANES:
            pts = (R.read_json(os.path.join(root, "gym", "series", lane + ".json"), {}) or {}).get("points") or [{}]
            p = pts[-1]
            run.check("%s: the newest counted run" % lane, "eq", "PASS", p.get("verdict"))
            if p.get("commit"):
                moved = [f for f in git(root, "diff", "--name-only", p["commit"], "HEAD").splitlines() if not f.startswith(RECORDS)]
                run.check("%s: files that changed after it, records aside" % lane, "eq", [], moved[:8])
    facts = {}
    if not any(run.wants("G10-" + u) for u in ("IDLE", "SIZE", "START", "HISTORY", "GAINS")):
        return
    if planted:
        old, new = R.Bins(root, run.bins.dash, run.bins.fake, True), run.bins
    else:
        tree = os.path.join(run.dir, "base")
        unpack(root, base, tree)
        rc, out = R.full_build(tree, run.dir, "base-build", os.path.join(root, "crates", "dash-ui", "target", "tools", "bin", "wasm-bindgen"))
        exe = os.path.join(tree, "target", "release", "llama-dash")
        if rc != 0 or not os.path.isfile(exe):
            for u in ("IDLE", "SIZE", "START", "HISTORY", "GAINS"):
                run.blocked("G10-" + u, "the commit before the clean-up does not build here: %s" % out[-300:])
            return
        old, new = R.Bins(tree, [exe], run.bins.fake), run.bins  # the same fake server for both: only the dashboard differs
    measure(run, old, new, facts)
    run.control("half-as-much-again", "eq", False, is_worse("page_size", 1000, 1500))
    with run.unit("G10-GAINS"):
        run.need("docs/progress/cleanup.md is there", "has", "docs/progress/cleanup.md", files)
        rows = {}
        for ln in read(root, "docs/progress/cleanup.md").splitlines():
            c = [x.strip() for x in ln.strip().strip("|").split("|")]
            nums = [re.search(r"\d+(?:\.\d+)?", x.replace(",", "")) for x in c[1:3]]
            if ln.strip().startswith("|") and len(c) >= 3 and all(nums):
                key = next((k for k, p in NAMES.items() if re.search(p, c[0], re.I)), None)
                if key:
                    rows[key] = [float(x.group(0)) for x in nums]
        run.check("measured before and after, in a table: | what | before | after |", "eq", [], [k for k in NAMES if k not in rows])
        for k, (a, b) in rows.items():
            if b < a and k in facts:
                x, y = facts[k]
                run.check("%s: claimed %g to %g; measured here, at least half of that gain: part of the old value" % (k, a, b), "le", round(1 - (1 - b / a) / 2, 4), round(y / x, 4) if x else 1.0)


def drive(run):
    return [(heavy, ["G10-" + x for x in "LINT LEFTOVERS REVIEW IDLE SIZE START HISTORY GAINS DEPS FILES DOCS API LANES".split()])]


def collect(run_dir, root, mode):
    return R.collect(run_dir, root, drive)


def grade(run_dir):
    return R.evaluate(R.load_run(run_dir), R.load_prereg(LANE), GRADER_VERSION)


def honest_grade(result, run_dir):
    return R.honest_grade(result, run_dir, R.load_prereg(LANE))


# ------------------------------------------------------------------------------------------ selftest

def plant(run):
    """A small repository with a clean-up in it, and a cargo that only answers. A planted bug spoils one thing."""
    root, bug = os.path.join(run.dir, "tree"), run.bins.bug
    with open(os.path.join(run.dir, "cargo.py"), "w") as fh:
        fh.write("import sys\nsys.exit(%d if sys.argv[1] == 'clippy' else 0)\n" % (bug == "clippy_warns"))

    def put(name, text):
        os.makedirs(os.path.dirname(os.path.join(root, name)), exist_ok=True)
        with open(os.path.join(root, name), "w") as fh:
            fh.write(text)

    def commit(msg):
        git(root, "add", "-A")
        git(root, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", msg)
        return git(root, "rev-parse", "HEAD").strip()
    os.makedirs(root)
    git(root, "init", "-q")
    for f in ("launcher.py", "index.html", "test_dashboard.py", "start_dashboard.bat"):
        put(f, "x\n")
    put("Cargo.toml", "[workspace]\nmembers = [\"crates/a\"]\n[workspace.dependencies]\nserde = \"1\"\n")
    put("crates/a/Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nserde = \"1\"\n%s" % ("rand = \"1\"\n" if bug == "unused_dep" else ""))
    put("crates/a/src/lib.rs", "use serde::Serialize;\n// This explains why, in words; it is no code.\npub fn a() -> &'static str { \"log_max_mb todo!()\" }\n%s" % ("// let old = compute(1);\n" if bug == "old_code" else ""))
    put("docs/API.md", "# API\n\n| Key | Default | Meaning |\n|---|---|---|\n| `log_max_mb` | 50 | x |\n\nSee [the readme](../README.md) and `crates/a/src/lib.rs`.%s\n" % (" And `crates/a/src/gone.rs`." if bug == "dead_doc" else ""))
    put("README.md", "Start with `launcher.py`.\n")
    base = commit("before")
    put("docs/progress/cleanup-base.txt", base + "\n")
    put("docs/progress/cleanup.md", "| What | Before | After |\n|---|---|---|\n| Idle processor time | 5 | 5 |\n| Idle memory | 30 | 30 |\n| .exe size | 9 | 9 |\n| Page size | %s | 100 |\n| Start time | 50 | 50 |\n| 30-day history | 80 | 80 |\n" % (300 if bug == "false_gain" else 100))
    put("docs/reviews/cleanup.md", "Reviewer: somebody else\n\n- F1 a name is unclear. Fixed.\n- F2 a loop looks slow. %s\n" % ("" if bug == "open_finding" else "Answered: it runs once."))
    done = commit("cleaned")
    if bug == "stale_pass":
        put("crates/a/src/lib.rs", "use serde::Serialize;\n")
        commit("one more change")
    for lane in LANES:
        put("gym/series/%s.json" % lane, json.dumps({"points": [{"verdict": "PASS", "commit": done}]}))
    commit("records")
    return root


def selftest():
    return R.selftest(LANE, drive, [("clippy_warns", "G10-LINT"), ("old_code", "G10-LEFTOVERS"), ("unused_dep", "G10-DEPS"), ("dead_doc", "G10-DOCS"), ("open_finding", "G10-REVIEW"), ("stale_pass", "G10-LANES"), ("false_gain", "G10-GAINS"), ("burns_cpu", "G10-IDLE"), ("slow_history", "G10-HISTORY")])


if __name__ == "__main__":
    sys.exit(selftest())
