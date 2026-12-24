# G8 artifacts: Several engines, and the lab

## What is under test

The program `llama-dash` as a client on this machine sees it: over HTTP, through its files and its processes. The behaviour is written in `docs/API.md`, the shapes in `crates/dash-types/src/lib.rs`, the stand-in for llama-server in `docs/FAKE_LLAMA.md`. This file pins which part of them the lane proves.

## The command

    cargo build --release --workspace

leaves `target/release/llama-dash` and `target/release/fake-llama-server`. The lane starts them itself: a fresh data folder inside `GYM_RUN_DIR` with its own `config.json` (`server_exe` the fake server, free ports), `models.ini` naming small files, and whatever projects it needs. It stops what it started.

## What must hold

- ENG-01: two projects on two engines; taking the lease switches the program that runs, and `Server.engine` and `Call.engine` say which.
- ENG-02: the G3 counts hold on both builds. Where real llama-server builds and the small random model are at hand (`LLAMA_REAL_B9524`, `LLAMA_REAL_B13681`, `LLAMA_REAL_MODEL`), they hold on those too.
- LAB-01: `dash-lab check --model FILE --tokens 1,2,3 --reference REF.json` compares its top predictions with llama.cpp's and refuses to draw when they differ. REF.json is `{"top": [[token, logprob], ...]}`. `dash-lab run --model FILE --tokens ... --reference REF.json --out DIR` writes `lab.json` (`{"layers", "heads", "tokens", "attention": [layer][head][to][from], "entropy_bits": [layer][head][to], "lens": [layer][to][{"token","text","p"}]}`) and `lab.html`.

## A unit

One behaviour named above, driven once with inputs the grader chose. The grader decides the inputs; the builder does not see them before the counted run.

## Amendment 1, 2026-12-24 (no counted data exists)

llama.cpp on a processor rounds compressed models' working values to 8 bits, so its own answers move with small changes of settings. A reference for a compressed (quantized) model comes from a llama-server started with `-ctk f32 -ctv f32 -fa off`. An uncompressed model needs no flags. The tolerance is 0.05 in log-probability for both. `dash-lab reference --engine EXE --model FILE --tokens ... --out REF.json` starts such a server itself and stops it afterwards.

## Amendment 2, 2026-12-24 (no counted data exists)

`dash-lab` is built by `cargo build --release --manifest-path crates/dash-lab/Cargo.toml` (question 4).

## Amendment 3, 2026-12-24 (no counted data exists; a dry run showed the need)

DATA-01 on two engines is read as in G3's amendment of the same day: `tokens_known`.
