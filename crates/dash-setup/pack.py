"""Puts the folder together that people download: python pack.py OUT PROGRAM SETUP. Run it from the repository's root."""
import json
import os
import pathlib
import shutil
import sys
import tomllib


def main(out, program, setup):
    out = pathlib.Path(out)
    shutil.rmtree(out, ignore_errors=True)
    files = {
        "llama-dash.exe": program,
        "llama-dash-setup.exe": setup,
        "llama-dash.ico": "crates/dash-setup/assets/llama-dash.ico",
        "docs/API.md": "docs/API.md",
    }
    files |= {f: f for f in ("start_llama_dash.bat", "check_on_pc.py", "LICENSE")}
    for folder, kind in (("docs/guide", "*.md"), ("projects", "*.toml")):
        files |= {p.as_posix(): p for p in sorted(pathlib.Path(folder).glob(kind))}
    for name, source in files.items():
        (out / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(source, out / name)
    env = os.environ.get
    version = tomllib.loads(pathlib.Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
    build = {"version": version, "run": int(env("GITHUB_RUN_NUMBER", 0)), "commit": env("GITHUB_SHA", ""),
             "branch": env("GITHUB_REF_NAME", ""), "repository": env("GITHUB_REPOSITORY", ""), "files": sorted(files)}
    (out / "build.json").write_text(json.dumps(build, indent=2))
    print(f"{out}: build {build['run']}, {len(files)} files")


if __name__ == "__main__":
    main(*sys.argv[1:])
