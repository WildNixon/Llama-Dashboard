# G1 artifacts: Foundations

## What is under test

The program `llama-dash` as a client on this machine sees it: over HTTP, through its files and its processes. The behaviour is written in `docs/API.md`, the shapes in `crates/dash-types/src/lib.rs`, the stand-in for llama-server in `docs/FAKE_LLAMA.md`. This file pins which part of them the lane proves.

## The command

    cargo build --release --workspace

leaves `target/release/llama-dash` and `target/release/fake-llama-server`. The lane starts them itself: a fresh data folder inside `GYM_RUN_DIR` with its own `config.json` (`server_exe` the fake server, free ports), `models.ini` naming small files, and whatever projects it needs. It stops what it started.

## What must hold

- BASE-01: `cargo test --workspace` passes here, with no graphics card and no Windows.
- BASE-02: the fake server does what `docs/FAKE_LLAMA.md` says for both builds; its log and the real log samples in `crates/dash-engine/tests/logs/` give the same line shapes.
- BASE-03: `cargo build --release --target x86_64-pc-windows-gnu -p dash-server` makes a `.exe`, and `.github/workflows/ci.yml` builds and tests on Windows and Linux. Whether GitHub runs it green is read from GitHub, not claimed here.

## A unit

One behaviour named above, driven once with inputs the grader chose. The grader decides the inputs; the builder does not see them before the counted run.

## Amendment 1, 2026-12-24 (no counted data exists)

The counted run is made where the Rust target `x86_64-pc-windows-gnu` and `x86_64-w64-mingw32-gcc` are installed (question 3). The full build is `bash crates/dash-ui/build.sh`, then `cargo build --release --workspace`, then `cargo build --release --manifest-path crates/dash-lab/Cargo.toml` (question 4).
