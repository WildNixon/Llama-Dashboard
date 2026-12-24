# G2 artifacts: Same as today, in Rust

## What is under test

The program `llama-dash` as a client on this machine sees it: over HTTP, through its files and its processes. The behaviour is written in `docs/API.md`, the shapes in `crates/dash-types/src/lib.rs`, the stand-in for llama-server in `docs/FAKE_LLAMA.md`. This file pins which part of them the lane proves.

## The command

    cargo build --release --workspace

leaves `target/release/llama-dash` and `target/release/fake-llama-server`. The lane starts them itself: a fresh data folder inside `GYM_RUN_DIR` with its own `config.json` (`server_exe` the fake server, free ports), `models.ini` naming small files, and whatever projects it needs. It stops what it started.

## What must hold

- PORT-01, PORT-02: every old path in `docs/API.md` behaves as `launcher.py` does, apart from the five differences listed there. The checks in `test_dashboard.py` are the reference list; those that need no real model or card must hold here.
- PORT-03: with a model in `hang_load`, `POST /api/server/stop` during `profile/apply` answers within 5 s, and nothing is left running.
- PORT-04: ending `llama-dash`, also with SIGKILL, leaves the server and its models running; the next `llama-dash` adopts them.

## A unit

One behaviour named above, driven once with inputs the grader chose. The grader decides the inputs; the builder does not see them before the counted run.
