"""Runs the 19 checks of test_dashboard.py against llama-dash.exe instead of launcher.py.

It uses ports and a folder of its own (test_data), so an open dashboard is not disturbed. The checks load real models,
so the card should be free.

    python check_on_pc.py --runs 10

GitHub runs it on Windows with a stand-in for llama-server: --stand-in <fake-llama-server.exe>. That needs no card.
"""
import argparse
import os
import shutil
import subprocess
import sys
import tempfile

import test_dashboard as checks

HERE = os.path.dirname(os.path.abspath(__file__))
OLD = os.path.join(HERE, "launcher.py")


def start_new_instead_of_old(exe):
    """Whatever the checks start as `python launcher.py ...` becomes `llama-dash.exe ...`."""
    popen = subprocess.Popen

    def start(args, *more, **named):
        if isinstance(args, list) and args[:2] == [sys.executable, OLD]:
            args = [exe] + args[2:]
        return popen(args, *more, **named)

    subprocess.Popen = start


def use_stand_in(program, folder):
    server = os.path.join(folder, checks.L.EXE_NAME)
    shutil.copy(program, server)
    models = os.path.join(folder, "models")
    os.makedirs(models)
    for name in (checks.A, checks.B, checks.C, "mmproj-Qwen2.5-VL-3B-Instruct-f16"):
        with open(os.path.join(models, name + ".gguf"), "wb") as f:
            f.truncate(200 << 20)
    checks.EXE, checks.MODELS = server, models
    checks.L.DEFAULT_CONFIG.update(server_exe=server, models_dir=models)
    # There is no card. Each model process counts as 1,000 MiB, and what only a card can tell is filled in where the
    # program rightly says that it does not know. So these checks prove nothing about a card.
    checks.vram = lambda: 1000.0 * len(checks.llama_pids())
    real = checks.api

    def api(*args, **named):
        answer = real(*args, **named)
        record = answer.get("record") or {}
        for model in record.get("models", []):
            if model["vram_dedicated_mib"] is None:
                model["vram_dedicated_mib"] = 1000
        if "gpu" in record and not record["gpu"]:
            record["gpu"] = {"free_mib": 1}
        return answer

    checks.api = api


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--runs", type=int, default=1)
    ap.add_argument("--exe", default=os.path.join(HERE, "llama-dash.exe"))
    ap.add_argument("--stand-in", metavar="FILE")
    a = ap.parse_args()
    exe = os.path.abspath(a.exe)
    if not os.path.isfile(exe):
        print(f"{exe} is missing. Where to get it: docs/guide/setup.md")
        return 1
    print(subprocess.run([exe, "--version"], capture_output=True, text=True, timeout=20).stdout.strip(), exe, flush=True)
    start_new_instead_of_old(exe)
    # Adding, renaming and deleting profiles is in launcher.py only, so that check is not for this program.
    checks.TESTS.remove(checks.t19_profile_edits)
    sys.argv = [sys.argv[0], "--runs", str(a.runs)]
    if not a.stand_in:
        return checks.main()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        use_stand_in(a.stand_in, folder)
        return checks.main()


if __name__ == "__main__":
    sys.exit(main())
