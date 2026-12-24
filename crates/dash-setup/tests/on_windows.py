"""Setup on a real Windows, as a user meets it: python on_windows.py PACKAGE

It installs for the user who runs it, and removes everything again. It refuses where a dashboard is already installed.
"""
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
import winreg

KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\LlamaDashboard"
PORT = 8791
SETUP = "llama-dash-setup.exe"


def entry():
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, KEY) as key:
            return {n: winreg.QueryValueEx(key, n)[0] for n in
                    ("DisplayName", "DisplayVersion", "InstallLocation", "UninstallString", "DisplayIcon")}
    except FileNotFoundError:
        return None


def powershell(text):
    r = subprocess.run(["powershell", "-NoProfile", "-Command", text], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stderr
    return r.stdout.strip()


def shortcut(path):
    text = powershell(f"$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{path}');"
                      "@{t=$s.TargetPath;a=$s.Arguments;w=$s.WorkingDirectory;i=$s.IconLocation;m=$s.WindowStyle}|ConvertTo-Json")
    return json.loads(text)


def ping():
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{PORT}/api/ping", timeout=3) as r:
            return json.load(r).get("app") == "llama-dashboard"
    except OSError:
        return False


def wait(what, check, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        if check():
            return
        time.sleep(0.3)
    raise AssertionError(f"not within {seconds} s: {what}")


def pids():
    out = powershell("(Get-Process llama-dash -ErrorAction SilentlyContinue).Id -join ' '")
    return set(out.split())


def run(program, *args, ok=True, typed=""):
    r = subprocess.run([str(program), *map(str, args)], input=typed, capture_output=True, text=True, timeout=180)
    print(f"--- {' '.join(map(str, args))}: {r.returncode}\n{r.stdout}{r.stderr}", flush=True)
    assert (r.returncode == 0) == ok, "exit code"
    return r.stdout + r.stderr


def newer(package, to, run_number, mark):
    shutil.copytree(package, to)
    build = json.loads((to / "build.json").read_text())
    build["run"] = run_number
    (to / "build.json").write_text(json.dumps(build))
    for name in ("docs/API.md", "projects/novel-foundry.toml"):
        with open(to / name, "a") as f:
            f.write(f"\n# {mark}\n")
    return to


def main(package):
    assert entry() is None, "a dashboard is installed here; this test would remove it"
    package = pathlib.Path(package).resolve()
    first = json.loads((package / "build.json").read_text())["run"]
    known = "[Environment]::GetFolderPath('{}')"
    desktop = pathlib.Path(powershell(known.format("Desktop"))) / "Llama Dashboard.lnk"
    menu = pathlib.Path(powershell(known.format("Programs"))) / "Llama Dashboard"
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        t = pathlib.Path(t)
        dash = t / "my dashboard ü"
        dash.mkdir()
        mine = {"config.json": json.dumps({"dashboard_port": PORT, "router_port": 8792, "models_dir": str(t)}),
                "models.ini": "version = 1\n", "launcher.py": "# old\n"}
        for name, text in mine.items():
            (dash / name).write_text(text)

        print("1. Over the old dashboard")
        (t / "full").mkdir()
        (t / "full" / "holiday.txt").write_text("x")
        assert "other things" in run(package / SETUP, "install", "--dir", t / "full", "--yes", ok=False)
        run(package / SETUP, "install", "--dir", dash, "--yes", "--no-start")
        e = entry()
        assert e["DisplayName"] == "Llama Dashboard" and pathlib.Path(e["InstallLocation"]) == dash, e
        assert pathlib.Path(e["DisplayIcon"]).is_file(), e
        for link in (desktop, menu / "Llama Dashboard.lnk"):
            s = shortcut(link)
            assert pathlib.Path(s["t"]).samefile(dash / "llama-dash.exe") and s["a"] == "--app" and s["m"] == 7, s
            assert pathlib.Path(s["w"]).samefile(dash) and pathlib.Path(s["i"].rsplit(",", 1)[0]).is_file(), s
        assert (menu / "Update Llama Dashboard.lnk").is_file()

        print("2. The shortcut starts it, and a second time only opens the page")
        os.startfile(desktop)
        wait("the dashboard answers", ping)
        before = pids()
        assert len(before) == 1, before
        os.startfile(desktop)
        time.sleep(4)
        assert pids() == before, "a second dashboard"

        print("3. An update while it runs, from the Downloads folder")
        project = dash / "projects" / "novel-foundry.toml"
        project.write_text(project.read_text() + "\n# mine\n")
        new = newer(package, t / "new", first + 1, "second")
        downloads = pathlib.Path(powershell("(New-Object -ComObject Shell.Application).NameSpace('shell:Downloads').Self.Path"))
        downloads.mkdir(exist_ok=True)
        archive = downloads / "llama-dash (1).zip"
        shutil.make_archive(str(archive)[:-4], "zip", new)
        try:
            said = run(dash / SETUP, "update", "--yes")
        finally:
            archive.unlink()
        assert "Using" in said and "You have changed projects/novel-foundry.toml" in said
        wait("the dashboard answers again", ping)
        after = pids()
        assert len(after) == 1 and after != before, (before, after)
        assert "# second" in (dash / "docs/API.md").read_text()
        assert "# mine" in project.read_text() and "# second" not in project.read_text()

        print("4. Nothing newer")
        said = run(dash / SETUP, "update")
        assert "No newer" in said
        assert pids() == after

        print("5. Someone says no, and nobody is there to ask")
        run(package / SETUP, "install", "--dir", dash, typed="n\n", ok=False)
        run(package / SETUP, "install", "--dir", dash, typed="", ok=False)
        assert pids() == after and "# second" in (dash / "docs/API.md").read_text()

        run(package / SETUP, "install", "--dir", dash, "--yes")
        assert json.loads((dash / "setup/installed.json").read_text())["run"] == first
        run(new / SETUP, "install", "--dir", dash, "--yes")
        wait("the dashboard answers after both", ping)

        print("6. Back to the version before")
        said = subprocess.run([str(dash / SETUP)], input="2\ny\n\n", capture_output=True, text=True, timeout=180)
        print(said.stdout, said.stderr)
        assert said.returncode == 0 and "is installed in" in said.stdout, "the menu of the installed copy"
        wait("the dashboard answers after going back", ping)
        assert "# second" not in (dash / "docs/API.md").read_text()
        assert json.loads((dash / "setup/installed.json").read_text())["run"] == first

        print("   A dashboard on another port than config.json says counts as in use")
        config = (dash / "config.json").read_text(encoding="utf-8")
        (dash / "config.json").write_text(config.replace(str(PORT), str(PORT + 5)), encoding="utf-8")
        said = run(new / SETUP, "install", "--dir", dash, "--yes", ok=False)
        assert "may be in use" in said and ping()
        (dash / "config.json").write_text(config, encoding="utf-8")

        print("7. Uninstall, as Windows does it")
        command = entry()["UninstallString"]
        assert command == f'"{dash / SETUP}" uninstall --pause', command
        # Someone who reads for a while before pressing Enter at the end.
        p = subprocess.Popen(command, stdin=subprocess.PIPE, text=True)
        p.stdin.write("y\n")
        p.stdin.flush()
        time.sleep(6)
        p.stdin.write("\n")
        p.stdin.close()
        assert p.wait(30) == 0
        assert entry() is None and not desktop.exists() and not menu.exists() and not ping()
        wait("setup has deleted itself", lambda: not (dash / SETUP).exists(), 15)
        left = sorted(p.name for p in dash.iterdir())
        print("left:", left)
        assert not [n for n in left if n.startswith(("llama-dash", "setup", "docs", "check_on", "build", "start_llama", "LICENSE"))]
        assert all((dash / n).read_text() == text for n, text in mine.items() if n != "config.json")
        assert json.loads((dash / "config.json").read_text())["dashboard_port"] == PORT
        assert "# mine" in project.read_text() and (dash / "dash.db").is_file()
    print("RESULT: setup works")


if __name__ == "__main__":
    main(sys.argv[1])
